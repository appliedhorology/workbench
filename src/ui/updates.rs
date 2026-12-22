use super::*;
use crate::update;
use std::{sync::mpsc, time::Duration};

impl Workbench {
    /// Asks GitHub in the background whether a newer release exists.
    pub(super) fn check_for_updates(self: &Rc<Self>) {
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(update::latest());
        });
        let ui = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(300), move || {
            match receive.try_recv() {
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                Ok(release) => {
                    if let (Some(ui), Some(release)) = (ui.upgrade(), release) {
                        ui.offer_update(release);
                    }
                    glib::ControlFlow::Break
                }
            }
        });
    }

    fn offer_update(self: &Rc<Self>, release: update::Release) {
        for child in self.banner.children() {
            self.banner.remove(&child);
        }
        let installs = cfg!(windows) && release.installer.is_some();
        let text = label("A new version of Workbench is available.");
        text.set_halign(Align::Start);
        self.banner.pack_start(&text, true, true, 0);
        let later = self.text_button("Not now", |ui| ui.banner.hide());
        self.banner.pack_end(&later, false, false, 0);
        let action = gtk::Button::with_label(if installs { "Update now" } else { "Download" });
        appearance::primary(&action);
        let ui = Rc::downgrade(self);
        action.connect_clicked(move |button| {
            if let Some(ui) = ui.upgrade() {
                ui.apply_update(&release, button);
            }
        });
        self.banner.pack_end(&action, false, false, 0);
        for child in self.banner.children() {
            child.show_all();
        }
        self.banner.show();
    }

    fn apply_update(self: &Rc<Self>, release: &update::Release, button: &gtk::Button) {
        let Some(url) = release.installer.clone().filter(|_| cfg!(windows)) else {
            self.open_downloads(&release.page);
            return;
        };
        button.set_sensitive(false);
        button.set_label("Downloading…");
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(update::download(&url).map_err(|error| error.to_string()));
        });
        let ui = Rc::downgrade(self);
        let button = button.clone();
        let page = release.page.clone();
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let result = match receive.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => Err("The download stopped.".to_string()),
                Ok(result) => result,
            };
            let Some(ui) = ui.upgrade() else {
                return glib::ControlFlow::Break;
            };
            match result.and_then(|path| {
                std::process::Command::new(path)
                    .spawn()
                    .map_err(|error| error.to_string())
            }) {
                // The installer takes over; Workbench closes so it can replace the files.
                Ok(_) => ui.window().close(),
                Err(error) => {
                    button.set_label("Update now");
                    button.set_sensitive(true);
                    ui.error(&format!(
                        "The update could not be installed: {error}\n\nYou can download it yourself from {page}"
                    ));
                }
            }
            glib::ControlFlow::Break
        });
    }

    fn open_downloads(&self, page: &str) {
        if let Err(error) = gio::AppInfo::launch_default_for_uri(page, gio::AppLaunchContext::NONE)
        {
            self.error(&format!(
                "Could not open the download page: {error}\n\nGo to {page}"
            ));
        }
    }
}
