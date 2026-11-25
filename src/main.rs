mod recovery;
mod store;

use base64::{Engine, engine::general_purpose::STANDARD};
use gtk::{gio, prelude::*};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix};

const APP_ID: &str = "com.appliedhorology.WorkbenchBuilds";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Request {
    request_id: u64,
    command: store::Command,
}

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
    let db = RefCell::new(store::open(&directory.join("builds.sqlite3"))?);
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Applied Horology Workbench")
        .default_width(1130)
        .default_height(760)
        .build();
    window.set_size_request(820, 550);
    if let Ok(icon) = gtk::gdk_pixbuf::Pixbuf::from_read(std::io::Cursor::new(include_bytes!(
        "../ui/workbench.svg"
    ))) {
        window.set_icon(Some(&icon));
    }
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.add(&container);

    let font_css = include_str!("../ui/fonts/figtree.css")
        .replace(
            "FIGTREE_LATIN_EXT",
            &STANDARD.encode(include_bytes!("../ui/fonts/figtree-latin-ext.woff2")),
        )
        .replace(
            "FIGTREE_LATIN",
            &STANDARD.encode(include_bytes!("../ui/fonts/figtree-latin.woff2")),
        );
    let html = [
        include_str!("../ui/index.html"),
        "<style>",
        &font_css,
        include_str!("../ui/style.css"),
        "</style>",
        "<script>",
        include_str!("../ui/app.js"),
        "</script></body></html>",
    ]
    .concat();
    let view = Rc::new(RefCell::new(None::<WebView>));
    let weak_view = Rc::downgrade(&view);
    let weak_window = window.downgrade();
    let webview = WebViewBuilder::new()
        .with_html(html)
        .with_navigation_handler(|target| target == "about:blank")
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |message| {
            let Ok(request) = serde_json::from_str::<Request>(message.body()) else {
                eprintln!("Workbench received an invalid window request.");
                return;
            };
            let output = (|| -> Result<Value> {
                let mut db = db
                    .try_borrow_mut()
                    .map_err(|_| "Finish the open action first.")?;
                match request.command {
                    store::Command::OpenLink { link } => {
                        let url = store::listing_url(&link)?;
                        gio::AppInfo::launch_default_for_uri(
                            url.as_str(),
                            None::<&gio::AppLaunchContext>,
                        )?;
                        Ok(Value::Null)
                    }
                    store::Command::Backup => backup(
                        &db,
                        &directory,
                        &weak_window.upgrade().ok_or("Window is closed.")?,
                    ),
                    store::Command::Restore => restore(
                        &mut db,
                        &directory,
                        &weak_window.upgrade().ok_or("Window is closed.")?,
                    ),
                    command => store::execute(&mut db, command),
                }
            })();
            if let Some(view) = weak_view.upgrade()
                && let Some(view) = view.borrow().as_ref()
            {
                let response = match output {
                    Ok(value) => json!({ "value": value }),
                    Err(error) => json!({ "error": error.to_string() }),
                };
                if let Err(error) = view.evaluate_script(&format!(
                    "window.receive({},{});",
                    request.request_id, response
                )) {
                    eprintln!("Workbench could not reply to the window: {error}");
                }
            }
        })
        .build_gtk(&container)?;
    view.replace(Some(webview));
    window.connect_destroy(move |_| {
        view.borrow_mut().take();
    });
    window.show_all();
    Ok(())
}

fn backup(
    db: &Connection,
    directory: &std::path::Path,
    window: &gtk::ApplicationWindow,
) -> Result<Value> {
    let chooser = gtk::FileChooserNative::new(
        Some("Export Workbench backup"),
        Some(window),
        gtk::FileChooserAction::Save,
        Some("Save backup"),
        Some("Cancel"),
    );
    chooser.set_current_name("workbench-backup.sqlite3");
    chooser.set_do_overwrite_confirmation(true);
    if chooser.run() != gtk::ResponseType::Accept {
        return Ok(json!(false));
    }
    let path = chooser.filename().ok_or("Choose a local backup file.")?;
    let path = backup_path(path)?;
    if path.starts_with(directory.canonicalize()?) {
        return Err("Choose a backup location outside the Workbench data folder.".into());
    }
    recovery::export(db, &path)?;
    Ok(json!(true))
}

fn restore(
    db: &mut Connection,
    directory: &std::path::Path,
    window: &gtk::ApplicationWindow,
) -> Result<Value> {
    let chooser = gtk::FileChooserNative::new(
        Some("Choose a Workbench backup"),
        Some(window),
        gtk::FileChooserAction::Open,
        Some("Verify backup"),
        Some("Cancel"),
    );
    if chooser.run() != gtk::ResponseType::Accept {
        return Ok(Value::Null);
    }
    let path = chooser.filename().ok_or("Choose a local backup file.")?;
    let verified = recovery::VerifiedBackup::open(&path, directory)?;
    let dialog = gtk::MessageDialog::new(
        Some(window),
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        "Restore this verified backup?",
    );
    gtk::prelude::MessageDialogExt::set_secondary_text(
        &dialog,
        Some(
            "This will replace your current Workbench records. Workbench will save a recovery copy first.",
        ),
    );
    dialog.add_button("Cancel", gtk::ResponseType::Cancel);
    dialog.add_button("Restore backup", gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Cancel);
    let response = dialog.run();
    dialog.close();
    if response != gtk::ResponseType::Accept {
        return Ok(Value::Null);
    }
    Ok(json!(
        verified.restore(db, directory)?.display().to_string()
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_id_is_separate_from_record_id() {
        let request: Request = serde_json::from_value(json!({
            "request_id": 2, "command": { "action": "save_build", "id": null, "name": "Field Watch" }
        })).unwrap();
        assert_eq!(request.request_id, 2);
        assert!(matches!(
            request.command,
            store::Command::SaveBuild { id: None, .. }
        ));
    }
}
