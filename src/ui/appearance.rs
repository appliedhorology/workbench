use gtk::{
    cairo::{Context, LinearGradient},
    glib::Propagation,
    prelude::*,
};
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
            (0.10, 0.10, 0.11, 1.0)
        } else {
            (0.961, 0.956, 0.950, 1.0)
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
        let (radius, tint, top, bottom) = match (kind, dark) {
            (Surface::Sidebar, true) => (17.0, (0.95, 0.88, 0.86), 0.13, 0.025),
            (Surface::Panel, true) => (13.0, (0.96, 0.93, 0.92), 0.14, 0.045),
            (Surface::Selection, true) => (8.0, (0.91, 0.49, 0.40), 0.26, 0.14),
            (Surface::Action, true) => (8.0, (0.88, 0.43, 0.33), 0.52, 0.34),
            (Surface::Sidebar, false) => (17.0, (1.0, 0.996, 0.992), 0.86, 0.24),
            (Surface::Panel, false) => (13.0, (1.0, 0.998, 0.996), 0.95, 0.38),
            (Surface::Selection, false) => (8.0, (0.68, 0.32, 0.18), 0.15, 0.08),
            (Surface::Action, false) => (8.0, (0.84, 0.40, 0.22), 0.52, 0.36),
        };
        let (r, g, b) = tint;
        let fill = LinearGradient::new(0.0, 0.0, width * 0.12, height * 0.8);
        fill.add_color_stop_rgba(0.0, r, g, b, top);
        fill.add_color_stop_rgba(1.0, r, g, b, bottom);
        let edge = LinearGradient::new(0.0, 0.0, 0.0, height);
        if dark {
            edge.add_color_stop_rgba(0.0, 1.0, 0.87, 0.83, 0.35);
            edge.add_color_stop_rgba(1.0, 0.92, 0.90, 0.91, 0.13);
        } else {
            edge.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.94);
            edge.add_color_stop_rgba(1.0, 0.36, 0.30, 0.27, 0.22);
        }
        path(cr, 0.5, 0.5, width - 1.0, height - 1.0, radius);
        if cr.set_source(&fill).is_ok() {
            let _ = cr.fill_preserve();
        }
        if cr.set_source(&edge).is_ok() {
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
        Propagation::Proceed
    });
}

pub(super) fn primary(button: &gtk::Button) {
    button.set_relief(gtk::ReliefStyle::None);
    surface(button, Surface::Action);
    if let Some(label) = button.child().and_downcast::<gtk::Label>() {
        let attributes = gtk::pango::AttrList::new();
        attributes.insert(gtk::pango::AttrInt::new_weight(
            gtk::pango::Weight::Semibold,
        ));
        label.set_attributes(Some(&attributes));
    }
}

pub(super) fn dial() -> gtk::DrawingArea {
    let dial = gtk::DrawingArea::new();
    dial.set_size_request(36, 36);
    dial.set_valign(gtk::Align::Center);
    dial.connect_draw(|widget, cr| {
        let x = f64::from(widget.allocated_width()) / 2.0;
        let y = f64::from(widget.allocated_height()) / 2.0;
        let dark = is_dark(widget);
        let metal = if dark {
            (0.93, 0.62, 0.54, 0.94)
        } else {
            (0.61, 0.23, 0.16, 0.94)
        };
        cr.arc(x, y, 15.0, 0.0, TAU);
        source(cr, (metal.0, metal.1, metal.2, 0.12));
        let _ = cr.fill_preserve();
        source(cr, metal);
        cr.set_line_width(1.1);
        let _ = cr.stroke();
        for index in 0..12 {
            let angle = f64::from(index) * TAU / 12.0 - FRAC_PI_2;
            let start = if index % 3 == 0 { 10.0 } else { 11.1 };
            cr.move_to(x + start * angle.cos(), y + start * angle.sin());
            cr.line_to(x + 12.2 * angle.cos(), y + 12.2 * angle.sin());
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
