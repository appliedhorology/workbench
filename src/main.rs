#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod models;
mod recovery;
mod store;
mod ui;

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
    ui::mount(&window, directory, db, state, theme_path);
    window.show_all();
    Ok(())
}

fn backup(
    db: &Connection,
    directory: &std::path::Path,
    window: &gtk::ApplicationWindow,
) -> Result<bool> {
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
        return Ok(false);
    }
    let path = chooser.filename().ok_or("Choose a local backup file.")?;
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
) -> Result<Option<PathBuf>> {
    let chooser = gtk::FileChooserNative::new(
        Some("Choose a Workbench backup"),
        Some(window),
        gtk::FileChooserAction::Open,
        Some("Verify backup"),
        Some("Cancel"),
    );
    if chooser.run() != gtk::ResponseType::Accept {
        return Ok(None);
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
    dialog.hide();
    dialog.close();
    if response != gtk::ResponseType::Accept {
        return Ok(None);
    }
    Ok(Some(verified.restore(db, directory)?))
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
