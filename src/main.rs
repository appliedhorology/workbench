#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod models;
mod recovery;
mod store;
mod ui;
mod update;

use gtk::{gio, prelude::*};
use rusqlite::Connection;
use std::path::PathBuf;

const APP_ID: &str = "com.appliedhorology.WorkbenchBuilds";
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() {
    let app = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::FLAGS_NONE);
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else if let Err(error) = start(app) {
            let dialog = gtk::MessageDialog::new(
                None::<&gtk::Window>,
                gtk::DialogFlags::MODAL,
                gtk::MessageType::Error,
                gtk::ButtonsType::Close,
                &format!("Workbench could not start.\n\n{error}"),
            );
            ui::chrome(&dialog);
            dialog.run();
            dialog.close();
            app.quit();
        }
    });
    app.run();
}

fn start(app: &gtk::Application) -> Result<()> {
    let directory = gtk::glib::user_data_dir()
        .join("applied-horology")
        .join("workbench-builds");
    std::fs::create_dir_all(&directory)?;
    let mut db = store::open(&directory.join("builds.sqlite3"))?;
    store::purge_expired_trash(&mut db)?;
    let state = store::load(&db)?;
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Workbench")
        .default_width(1130)
        .default_height(760)
        .build();
    window.set_size_request(820, 550);
    if let Ok(icon) = gtk::gdk_pixbuf::Pixbuf::from_read(std::io::Cursor::new(include_bytes!(
        "../assets/workbench.svg"
    ))) {
        gtk::Window::set_default_icon(&icon);
    }
    let theme_path = gtk::glib::user_config_dir()
        .join("applied-horology")
        .join("workbench")
        .join("theme");
    ui::mount(&window, directory, db, state, theme_path, true);
    window.show_all();
    Ok(())
}

fn backup(
    db: &Connection,
    directory: &std::path::Path,
    window: &gtk::ApplicationWindow,
) -> Result<bool> {
    let Some(path) = pick(
        window,
        "Export Workbench backup",
        gtk::FileChooserAction::Save,
        "Save backup",
        Some("workbench-backup.sqlite3"),
    )?
    else {
        return Ok(false);
    };
    let path = backup_path(path)?;
    if path.starts_with(directory.canonicalize()?) {
        return Err("Choose a backup location outside the Workbench data folder.".into());
    }
    recovery::export(db, &path)?;
    Ok(true)
}

fn restore(
    db: &mut Connection,
    directory: &std::path::Path,
    window: &gtk::ApplicationWindow,
    confirm: &dyn Fn() -> bool,
) -> Result<Option<PathBuf>> {
    let Some(path) = pick(
        window,
        "Choose a Workbench backup",
        gtk::FileChooserAction::Open,
        "Verify backup",
        None,
    )?
    else {
        return Ok(None);
    };
    let verified = recovery::VerifiedBackup::open(&path, directory)?;
    if !confirm() {
        return Ok(None);
    }
    Ok(Some(verified.restore(db, directory)?))
}

/// Linux uses GTK's own file picker so it matches the app instead of the
/// desktop's. Windows keeps the native one.
fn pick(
    window: &gtk::ApplicationWindow,
    title: &str,
    action: gtk::FileChooserAction,
    accept: &str,
    name: Option<&str>,
) -> Result<Option<PathBuf>> {
    #[cfg(target_os = "linux")]
    let (accepted, path) = {
        let chooser = gtk::FileChooserDialog::with_buttons(
            Some(title),
            Some(window),
            action,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                (accept, gtk::ResponseType::Accept),
            ],
        );
        ui::chrome(&chooser);
        if let Some(name) = name {
            chooser.set_current_name(name);
        }
        chooser.set_do_overwrite_confirmation(true);
        let accepted = chooser.run() == gtk::ResponseType::Accept;
        let path = chooser.filename();
        chooser.hide();
        chooser.close();
        (accepted, path)
    };
    #[cfg(not(target_os = "linux"))]
    let (accepted, path) = {
        let chooser = gtk::FileChooserNative::new(
            Some(title),
            Some(window),
            action,
            Some(accept),
            Some("Cancel"),
        );
        if let Some(name) = name {
            chooser.set_current_name(name);
        }
        chooser.set_do_overwrite_confirmation(true);
        let accepted = chooser.run() == gtk::ResponseType::Accept;
        (accepted, chooser.filename())
    };
    if !accepted {
        return Ok(None);
    }
    Ok(Some(path.ok_or("Choose a local backup file.")?))
}

fn backup_path(path: PathBuf) -> Result<PathBuf> {
    if path.exists() {
        return Ok(path.canonicalize()?);
    }
    let parent = path
        .parent()
        .ok_or("Choose a backup folder.")?
        .canonicalize()?;
    Ok(parent.join(path.file_name().ok_or("Enter a backup filename.")?))
}
