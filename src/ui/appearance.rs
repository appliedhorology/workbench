use gtk::{cairo::Context, glib::Propagation, prelude::*};
use std::{
    f64::consts::{FRAC_PI_2, TAU},
    fs,
    io::Write,
    path::Path,
};

type Rgba = (f64, f64, f64, f64);

#[derive(Clone, Copy)]
pub(super) enum Surface {
    Sidebar,
    Panel,
    Selection,
    Action,
}

pub(super) fn is_dark(widget: &impl IsA<gtk::Widget>) -> bool {
    // Text colors change for unfocused windows and disabled widgets. Use the
    // theme's window background, which stays stable through those states.
    if let Some(color) = widget.style_context().lookup_color("theme_bg_color") {
        return 0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue() < 0.5;
    }
    widget
        .settings()
        .is_some_and(|settings| settings.is_gtk_application_prefer_dark_theme())
}

fn path(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    let r = radius.min(width / 2.0).min(height / 2.0);
    cr.new_sub_path();
    cr.arc(x + width - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + width - r, y + height - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + height - r, r, FRAC_PI_2, 2.0 * FRAC_PI_2);
    cr.arc(x + r, y + r, r, 2.0 * FRAC_PI_2, 3.0 * FRAC_PI_2);
    cr.close_path();
}

fn source(cr: &Context, color: Rgba) {
    let (r, g, b, a) = color;
    cr.set_source_rgba(r, g, b, a);
}

pub(super) fn saved_light_mode(path: &Path) -> Option<bool> {
    match fs::read_to_string(path).ok()?.trim() {
        "light" => Some(true),
        "dark" => Some(false),
        _ => None,
    }
}

pub(super) fn save_light_mode(path: &Path, light: bool) -> crate::Result<()> {
    let directory = path
        .parent()
        .expect("Theme preference has a parent directory");
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(if light { b"light\n" } else { b"dark\n" })?;
    file.persist(path)?;
    Ok(())
}

pub(super) fn apply_light_mode(settings: &gtk::Settings, light: bool) {
    settings.set_gtk_theme_name(Some("Adwaita"));
    settings.set_gtk_application_prefer_dark_theme(!light);
}

pub(super) fn backdrop(root: &gtk::Box) {
    root.connect_draw(|widget, cr| {
        let fill = if is_dark(widget) {
            (0.090, 0.090, 0.094, 1.0)
        } else {
            (0.957, 0.957, 0.953, 1.0)
        };
        source(cr, fill);
        let _ = cr.paint();
        Propagation::Proceed
    });
}

pub(super) fn surface(widget: &impl IsA<gtk::Widget>, kind: Surface) {
    widget.connect_draw(move |widget, cr| {
        let width = f64::from(widget.allocated_width());
        let height = f64::from(widget.allocated_height());
        if width < 3.0 || height < 3.0 {
            return Propagation::Proceed;
        }
        let dark = is_dark(widget);
        let line = if dark {
            (1.0, 1.0, 1.0, 0.10)
        } else {
            (0.0, 0.0, 0.0, 0.11)
        };
        match kind {
            // Flush sidebar: a faint tone and one divider on its right edge.
            Surface::Sidebar => {
                source(
                    cr,
                    if dark {
                        (1.0, 1.0, 1.0, 0.028)
                    } else {
                        (0.0, 0.0, 0.0, 0.028)
                    },
                );
                cr.rectangle(0.0, 0.0, width, height);
                let _ = cr.fill();
                source(cr, line);
                cr.set_line_width(1.0);
                cr.move_to(width - 0.5, 0.0);
                cr.line_to(width - 0.5, height);
                let _ = cr.stroke();
            }
            // Panels have no box. They are ruled top and bottom, like a ledger.
            Surface::Panel => {
                source(cr, line);
                cr.set_line_width(1.0);
                cr.move_to(0.0, 0.5);
                cr.line_to(width, 0.5);
                cr.move_to(0.0, height - 0.5);
                cr.line_to(width, height - 0.5);
                let _ = cr.stroke();
            }
            Surface::Selection => {
                path(cr, 0.5, 0.5, width - 1.0, height - 1.0, 6.0);
                source(
                    cr,
                    if dark {
                        (1.0, 1.0, 1.0, 0.09)
                    } else {
                        (0.0, 0.0, 0.0, 0.07)
                    },
                );
                let _ = cr.fill();
            }
            Surface::Action => {
                path(cr, 0.5, 0.5, width - 1.0, height - 1.0, 6.0);
                source(
                    cr,
                    if dark {
                        (0.95, 0.95, 0.94, 1.0)
                    } else {
                        (0.10, 0.10, 0.11, 1.0)
                    },
                );
                let _ = cr.fill();
            }
        }
        Propagation::Proceed
    });
}

pub(super) fn primary(button: &gtk::Button) {
    button.set_relief(gtk::ReliefStyle::None);
    surface(button, Surface::Action);
    // Light button with dark text on a dark theme, and the reverse on a light one.
    let applied = std::cell::Cell::new(None::<bool>);
    button.connect_draw(move |widget, _| {
        let dark = is_dark(widget);
        if applied.get() != Some(dark) {
            applied.set(Some(dark));
            if let Some(label) = widget
                .downcast_ref::<gtk::Button>()
                .and_then(|button| button.child())
                .and_downcast::<gtk::Label>()
            {
                let attributes = gtk::pango::AttrList::new();
                attributes.insert(gtk::pango::AttrInt::new_weight(
                    gtk::pango::Weight::Semibold,
                ));
                let ink = if dark { 4500 } else { 65535 };
                attributes.insert(gtk::pango::AttrColor::new_foreground(ink, ink, ink));
                label.set_attributes(Some(&attributes));
            }
        }
        Propagation::Proceed
    });
}

pub(super) fn dial() -> gtk::DrawingArea {
    let dial = gtk::DrawingArea::new();
    dial.set_size_request(36, 36);
    dial.set_valign(gtk::Align::Center);
    dial.connect_draw(|widget, cr| {
        let x = f64::from(widget.allocated_width()) / 2.0;
        let y = f64::from(widget.allocated_height()) / 2.0;
        let ink = if is_dark(widget) {
            (0.88, 0.88, 0.89, 0.92)
        } else {
            (0.14, 0.14, 0.15, 0.92)
        };
        source(cr, ink);
        cr.set_line_width(1.4);
        cr.arc(x, y, 15.0, 0.0, TAU);
        let _ = cr.stroke();
        for index in 0..4 {
            let angle = f64::from(index) * TAU / 4.0 - FRAC_PI_2;
            cr.move_to(x + 10.5 * angle.cos(), y + 10.5 * angle.sin());
            cr.line_to(x + 12.5 * angle.cos(), y + 12.5 * angle.sin());
        }
        let _ = cr.stroke();
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_line_width(1.5);
        cr.move_to(x, y - 7.0);
        cr.line_to(x, y);
        cr.line_to(x + 5.5, y + 3.0);
        let _ = cr.stroke();
        Propagation::Proceed
    });
    dial
}

pub(super) fn install_styles() {
    let provider = gtk::CssProvider::new();
    // Every widget is restyled here, with colors derived from the text color so
    // one set of rules works in both themes. Nothing keeps the stock look.
    let css = "
        @define-color theme_selected_bg_color #8c8a87;
        @define-color theme_selected_fg_color #ffffff;
        @define-color selected_bg_color #8c8a87;
        @define-color selected_fg_color #ffffff;
        * { outline-style: none; }
        window.background, dialog.background { border-radius: 10px; }
        headerbar { background: none; box-shadow: none; border: none; border-radius: 0; min-height: 40px; padding: 0 6px; }
        headerbar .title { font-weight: 600; font-size: 13px; }
        headerbar button.titlebutton { min-width: 28px; min-height: 28px; padding: 0; border-radius: 6px; background: none; border-color: transparent; box-shadow: none; }
        headerbar button.titlebutton:hover { background-color: alpha(currentColor, 0.10); }
        entry, spinbutton { min-height: 0; padding: 6px 10px; border-radius: 6px; border: 1px solid alpha(currentColor, 0.14); background-image: none; background-color: alpha(currentColor, 0.05); box-shadow: none; }
        entry:focus, spinbutton:focus { border-color: alpha(currentColor, 0.45); box-shadow: none; }
        entry selection { background-color: alpha(currentColor, 0.28); color: inherit; }
        button { min-height: 0; padding: 7px 14px; border-radius: 6px; border: 1px solid alpha(currentColor, 0.14); background-image: none; background-color: alpha(currentColor, 0.06); box-shadow: none; text-shadow: none; }
        button:hover { background-color: alpha(currentColor, 0.11); }
        button:active { background-color: alpha(currentColor, 0.16); }
        button.flat, button.titlebutton { border-color: transparent; background-color: transparent; }
        button.flat:hover { background-color: alpha(currentColor, 0.09); }
        check, radio { min-width: 16px; min-height: 16px; border-radius: 4px; border: 1px solid alpha(currentColor, 0.35); background-image: none; background-color: transparent; box-shadow: none; }
        check:checked { background-color: #8c8a87; border-color: #8c8a87; color: #ffffff; }
        scrollbar { background: none; border: none; }
        scrollbar slider { min-width: 8px; min-height: 8px; border-radius: 4px; border: none; background-color: alpha(currentColor, 0.38); }
        scrollbar.vertical { margin: 2px 2px 2px 0; }
        scrollbar slider:hover { background-color: alpha(currentColor, 0.45); }
        popover.background { border-radius: 10px; }
        popover button { min-height: 0; padding: 7px 12px; border-radius: 6px; }
        popover separator { margin: 4px 2px; }
        separator { background-color: alpha(currentColor, 0.10); }
        treeview.view { background: none; }
        treeview.view:selected { background-color: alpha(currentColor, 0.12); color: inherit; }
        placessidebar row:selected { background-color: alpha(currentColor, 0.10); color: inherit; }
        expander arrow { min-width: 16px; min-height: 16px; }
        filechooser, filechooser scrolledwindow, filechooser treeview.view, filechooser placessidebar, filechooser placessidebar.sidebar, filechooser stack, filechooser box { background-color: transparent; background-image: none; }
        filechooser treeview.view header button { border-radius: 0; border-width: 0 0 1px 0; background-color: transparent; font-weight: 600; }
        filechooser treeview.view image { -gtk-icon-style: symbolic; }
        filechooser placessidebar row { border-radius: 6px; margin: 1px 6px; }
        filechooser placessidebar image { -gtk-icon-style: symbolic; }
        .path-bar button { border-radius: 6px; margin-right: 2px; }
        .path-bar button.slider-button { padding: 7px 8px; }
    ";
    if let Err(error) = provider.load_from_data(css.as_bytes()) {
        eprintln!("Workbench styles: {error}");
        return;
    }
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
    }
}

fn paint_backdrop(widget: &gtk::Widget, cr: &Context) {
    let fill = if is_dark(widget) {
        (0.090, 0.090, 0.094, 1.0)
    } else {
        (0.957, 0.957, 0.953, 1.0)
    };
    source(cr, fill);
    let _ = cr.paint();
}

/// Red text for a destructive menu item that stays readable on both themes.
pub(super) fn destructive_text(button: &gtk::Button) {
    let applied = std::cell::Cell::new(None::<bool>);
    button.connect_draw(move |widget, _| {
        let dark = is_dark(widget);
        if applied.get() != Some(dark) {
            applied.set(Some(dark));
            if let Some(label) = widget
                .downcast_ref::<gtk::Button>()
                .and_then(|button| button.child())
                .and_downcast::<gtk::Label>()
            {
                let attributes = gtk::pango::AttrList::new();
                let (r, g, b) = if dark {
                    (65535, 31000, 27500)
                } else {
                    (45000, 8000, 6000)
                };
                attributes.insert(gtk::pango::AttrColor::new_foreground(r, g, b));
                label.set_attributes(Some(&attributes));
            }
        }
        Propagation::Proceed
    });
}

/// The app draws its own title bar and window background, so every window and
/// dialog looks the same on every desktop instead of taking the window
/// manager's frame. Linux only; Windows keeps its native frame.
pub(super) fn chrome(window: &impl IsA<gtk::Window>, main: bool) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let bar = gtk::HeaderBar::new();
    bar.set_show_close_button(true);
    let title = window
        .title()
        .map(|t| t.to_string())
        .filter(|t| !t.is_empty());
    bar.set_title(Some(title.as_deref().unwrap_or("Workbench")));
    bar.set_decoration_layout(Some(if main {
        ":minimize,maximize,close"
    } else {
        ":close"
    }));
    bar.connect_draw(move |widget, cr| {
        paint_backdrop(widget.upcast_ref(), cr);
        let dark = is_dark(widget);
        let height = f64::from(widget.allocated_height());
        source(
            cr,
            if dark {
                (1.0, 1.0, 1.0, 0.09)
            } else {
                (0.0, 0.0, 0.0, 0.10)
            },
        );
        cr.set_line_width(1.0);
        cr.move_to(0.0, height - 0.5);
        cr.line_to(f64::from(widget.allocated_width()), height - 0.5);
        let _ = cr.stroke();
        Propagation::Proceed
    });
    bar.show();
    window.set_titlebar(Some(&bar));
    // Paint the whole dialog body (content and button row) in the app's colors.
    if let Some(body) = window.upcast_ref::<gtk::Window>().child() {
        body.connect_draw(|widget, cr| {
            paint_backdrop(widget, cr);
            Propagation::Proceed
        });
    }
}

/// Dim everything behind an open sheet.
pub(super) fn scrim(widget: &gtk::EventBox) {
    widget.connect_draw(|widget, cr| {
        source(
            cr,
            if is_dark(widget) {
                (0.0, 0.0, 0.0, 0.55)
            } else {
                (0.0, 0.0, 0.0, 0.28)
            },
        );
        let _ = cr.paint();
        Propagation::Proceed
    });
}

/// The sheet itself: a raised, flat panel with one hairline edge.
pub(super) fn sheet(widget: &gtk::Box) {
    widget.connect_draw(|widget, cr| {
        let dark = is_dark(widget);
        let width = f64::from(widget.allocated_width());
        let height = f64::from(widget.allocated_height());
        path(cr, 0.5, 0.5, width - 1.0, height - 1.0, 12.0);
        source(
            cr,
            if dark {
                (0.125, 0.125, 0.13, 1.0)
            } else {
                (1.0, 1.0, 1.0, 1.0)
            },
        );
        let _ = cr.fill_preserve();
        source(
            cr,
            if dark {
                (1.0, 1.0, 1.0, 0.13)
            } else {
                (0.0, 0.0, 0.0, 0.14)
            },
        );
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        Propagation::Proceed
    });
}
