mod appearance;
mod forms;
mod receipts;
mod updates;

use crate::{
    Result, backup,
    models::{Build, INVENTORY_GROUP_ID, Part, ReceiptShare, Snapshot, TrashKind, cost, money},
    restore,
    store::{self, Command, PartInput},
    update,
};
use gtk::{Align, Orientation, PolicyType, ResponseType, gio, glib, pango, prelude::*};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Inventory,
    Receipts,
    Trash,
    Build(i64),
}

struct Workbench {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    overlay: gtk::Overlay,
    shell: gtk::Box,
    directory: PathBuf,
    db: RefCell<Connection>,
    snapshot: RefCell<Snapshot>,
    page: Cell<Page>,
    navigation: gtk::Box,
    builds: gtk::Box,
    build_search: gtk::SearchEntry,
    content: gtk::Box,
    viewport: gtk::ScrolledWindow,
    status: gtk::Label,
    banner: gtk::Box,
}

pub fn chrome(window: &impl IsA<gtk::Window>) {
    appearance::chrome(window, false);
}

pub fn mount(
    window: &gtk::ApplicationWindow,
    directory: PathBuf,
    db: Connection,
    snapshot: Snapshot,
    theme_path: PathBuf,
    online: bool,
) {
    appearance::install_styles();
    appearance::chrome(window, true);
    let root = horizontal(0);
    appearance::backdrop(&root);
    let sidebar_surface = vertical(0);
    appearance::surface(&sidebar_surface, appearance::Surface::Sidebar);
    let sidebar = vertical(10);
    sidebar.set_width_request(185);
    margins(&sidebar, 12);
    sidebar_surface.pack_start(&sidebar, true, true, 0);
    let brand = horizontal(9);
    brand.set_margin_top(4);
    brand.set_margin_bottom(9);
    brand.pack_start(&appearance::dial(), false, false, 0);
    let brand_text = vertical(1);
    brand_text.add(&heading("Workbench", 18));
    brand.pack_start(&brand_text, true, true, 0);
    sidebar.add(&brand);
    let navigation = vertical(3);
    let builds = vertical(3);
    let build_search = gtk::SearchEntry::new();
    build_search.set_widget_name("sidebar-build-search");
    build_search.set_placeholder_text(Some("Find a build…"));
    build_search.set_width_chars(12);
    let build_list = scroll(&builds);
    build_list.set_min_content_height(48);
    let utilities = vertical(3);

    let right = vertical(0);
    let content = vertical(16);
    margins(&content, 24);
    let viewport = scroll(&content);
    let status = muted("");
    status.set_margin_start(24);
    status.set_margin_end(24);
    status.set_margin_bottom(8);
    let banner = horizontal(12);
    banner.set_margin_start(24);
    banner.set_margin_end(24);
    banner.set_margin_top(10);
    banner.set_no_show_all(true);
    appearance::surface(&banner, appearance::Surface::Panel);
    right.pack_start(&banner, false, false, 0);
    right.pack_start(&viewport, true, true, 0);
    right.pack_end(&status, false, false, 0);

    let overlay = gtk::Overlay::new();
    let ui = Rc::new(Workbench {
        window: window.downgrade(),
        overlay: overlay.clone(),
        shell: root.clone(),
        directory,
        db: RefCell::new(db),
        snapshot: RefCell::new(snapshot),
        page: Cell::new(Page::Home),
        navigation,
        builds,
        build_search,
        content,
        viewport,
        status,
        banner,
    });
    sidebar.add(&ui.primary("New build", |ui| ui.build_editor(None, false)));
    sidebar.add(&ui.navigation);
    sidebar.add(&caption("Builds"));
    sidebar.add(&ui.build_search);
    let weak_ui = Rc::downgrade(&ui);
    ui.build_search.connect_changed(move |_| {
        if let Some(ui) = weak_ui.upgrade() {
            ui.render_build_list(&ui.snapshot.borrow(), ui.page.get());
        }
    });
    sidebar.pack_start(&build_list, true, true, 0);
    let export = ui.text_button("Export backup", |ui| ui.export_backup());
    align_button_label(&export);
    utilities.add(&export);
    let restore = ui.text_button("Restore backup", |ui| ui.restore_backup());
    align_button_label(&restore);
    utilities.add(&restore);
    let theme = gtk::CheckButton::with_label("Light mode");
    theme.set_margin_top(6);
    theme.set_margin_start(8);
    utilities.add(&theme);
    let updates = gtk::CheckButton::with_label("Check for updates");
    updates.set_margin_start(8);
    utilities.add(&updates);
    sidebar.pack_end(&utilities, false, false, 0);

    root.pack_start(&sidebar_surface, false, false, 0);
    root.pack_start(&right, true, true, 0);
    overlay.add(&root);
    window.add(&overlay);
    let settings = window.settings().expect("Workbench has a GTK screen");
    let theme_path_for_updates = theme_path.with_file_name("updates");
    let saved_theme = appearance::saved_light_mode(&theme_path);
    if let Some(light) = saved_theme {
        appearance::apply_light_mode(&settings, light);
    }
    theme.set_active(saved_theme.unwrap_or_else(|| !appearance::is_dark(&root)));
    let status = ui.status.clone();
    let root = root.downgrade();
    theme.connect_toggled(move |theme| {
        let light = theme.is_active();
        appearance::apply_light_mode(&settings, light);
        if let Some(root) = root.upgrade() {
            root.queue_draw();
        }
        match appearance::save_light_mode(&theme_path, light) {
            Ok(()) => status.set_text(""),
            Err(error) => status.set_text(&format!("Could not save your theme: {error}")),
        }
    });
    let updates_path = theme_path_for_updates.clone();
    updates.set_active(update::enabled(&updates_path));
    let status = ui.status.clone();
    let weak_ui = Rc::downgrade(&ui);
    updates.connect_toggled(move |toggle| {
        let on = toggle.is_active();
        match update::save_enabled(&updates_path, on) {
            Ok(()) => status.set_text(""),
            Err(error) => status.set_text(&format!("Could not save this setting: {error}")),
        }
        if let Some(ui) = weak_ui.upgrade() {
            if on && online {
                ui.check_for_updates();
            } else {
                ui.banner.hide();
            }
        }
    });
    ui.render();
    if online && update::enabled(&theme_path_for_updates) {
        ui.check_for_updates();
    }
    let weak_ui = Rc::downgrade(&ui);
    glib::timeout_add_seconds_local(60, move || {
        let Some(ui) = weak_ui.upgrade() else {
            return glib::ControlFlow::Break;
        };
        ui.expire_trash();
        glib::ControlFlow::Continue
    });
    window.connect_destroy(move |_| {
        let _ = &ui;
    });
}

impl Workbench {
    fn window(&self) -> gtk::ApplicationWindow {
        self.window.upgrade().expect("Workbench window is open")
    }

    fn button(self: &Rc<Self>, title: &str, action: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let button = gtk::Button::with_label(title);
        let ui = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(ui) = ui.upgrade() {
                action(&ui);
            }
        });
        button
    }

    fn primary(self: &Rc<Self>, title: &str, action: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let button = self.button(title, action);
        appearance::primary(&button);
        button
    }

    fn text_button(
        self: &Rc<Self>,
        title: &str,
        action: impl Fn(&Rc<Self>) + 'static,
    ) -> gtk::Button {
        let button = self.button(title, action);
        button.set_relief(gtk::ReliefStyle::None);
        button
    }

    fn execute(&self, command: Command) -> Result<Value> {
        store::execute(&mut self.db.borrow_mut(), command)
    }

    fn expire_trash(self: &Rc<Self>) {
        let result = store::purge_expired_trash(&mut self.db.borrow_mut());
        match result {
            Ok(0) => {}
            Ok(_) => match store::load(&self.db.borrow()) {
                Ok(snapshot) => {
                    *self.snapshot.borrow_mut() = snapshot;
                    if matches!(self.page.get(), Page::Trash | Page::Receipts) {
                        self.render();
                    }
                }
                Err(error) => self
                    .status
                    .set_text(&format!("Could not refresh Trash: {error}")),
            },
            Err(error) => self
                .status
                .set_text(&format!("Could not empty expired Trash: {error}")),
        }
    }

    fn update(self: &Rc<Self>, page: Page, message: &str) {
        let snapshot = store::load(&self.db.borrow());
        match snapshot {
            Ok(snapshot) => {
                *self.snapshot.borrow_mut() = snapshot;
                if self.page.get() != page {
                    self.navigate(page);
                } else {
                    self.render();
                }
                self.status.set_text(message);
            }
            Err(error) => self.error(&error.to_string()),
        }
    }

    fn navigate(self: &Rc<Self>, page: Page) {
        self.page.set(page);
        self.viewport.vadjustment().set_value(0.0);
        self.status.set_text("");
        self.render();
    }

    fn render(self: &Rc<Self>) {
        clear(&self.navigation);
        clear(&self.content);
        let state = self.snapshot.borrow();
        let mut page = self.page.get();
        if let Page::Build(id) = page
            && !state
                .builds
                .iter()
                .any(|build| build.id == id && build.deleted_at.is_none())
        {
            page = Page::Home;
            self.page.set(page);
        }
        for (target, title) in [
            (Page::Home, "Home"),
            (Page::Inventory, "Inventory"),
            (Page::Receipts, "Receipts"),
            (Page::Trash, "Trash"),
        ] {
            self.navigation.add(&self.nav_button(title, target, page));
        }
        self.render_build_list(&state, page);
        match page {
            Page::Home => self.home_page(&state),
            Page::Inventory => self.inventory_page(&state),
            Page::Receipts => self.receipts_page(&state),
            Page::Trash => self.trash_page(&state),
            Page::Build(id) => {
                if let Some(build) = state.builds.iter().find(|b| b.id == id) {
                    self.build_page(&state, build);
                }
            }
        }
        self.navigation.show_all();
        self.content.show_all();
    }

    fn render_build_list(self: &Rc<Self>, state: &Snapshot, page: Page) {
        clear(&self.builds);
        let query = self.build_search.text().trim().to_lowercase();
        for build in state.builds.iter().filter(|build| {
            build.deleted_at.is_none() && build.name.to_lowercase().contains(&query)
        }) {
            self.builds
                .add(&self.nav_button(&build.name, Page::Build(build.id), page));
        }
        if !query.is_empty() && self.builds.children().is_empty() {
            self.builds.add(&muted("No matching builds"));
        }
        self.builds.show_all();
    }

    fn nav_button(self: &Rc<Self>, title: &str, target: Page, active: Page) -> gtk::Button {
        let button = self.text_button(title, move |ui| ui.navigate(target));
        if let Some(label) = button.child().and_downcast::<gtk::Label>() {
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_max_width_chars(22);
        }
        if active == target {
            appearance::surface(&button, appearance::Surface::Selection);
        }
        button
    }

    fn page_header(&self, title: &str) -> gtk::Box {
        let row = horizontal(10);
        let title = heading(title, 30);
        title.set_line_wrap(true);
        row.pack_start(&title, true, true, 0);
        self.content.add(&row);
        row
    }

    fn home_page(self: &Rc<Self>, state: &Snapshot) {
        self.page_header("Home");
        let rows: Vec<_> = state
            .builds
            .iter()
            .filter(|build| build.deleted_at.is_none())
            .map(|build| {
                let parts = build_parts(state, build.id);
                let shares = build_shares(state, build.id);
                (
                    build.id,
                    build.name.clone(),
                    parts.iter().filter(|part| part.selected).count(),
                    cost(Some(build), &parts, &shares).total,
                )
            })
            .collect();
        let total: i128 = rows.iter().filter_map(|row| row.3).sum();
        let missing = rows.iter().filter(|row| row.3.is_none()).count();
        let overview = vertical(9);
        overview.add(&muted("Recorded spend"));
        overview.add(&heading(
            &money((missing < rows.len()).then_some(total)),
            28,
        ));
        overview.add(&separator());
        overview.add(&metric("Total builds", &rows.len().to_string()));
        overview.add(&metric("Builds without costs", &missing.to_string()));

        let sheet = vertical(8);
        let toolbar = horizontal(8);
        toolbar.pack_start(&heading("Builds", 18), true, true, 0);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Find a build…"));
        if !rows.is_empty() {
            toolbar.pack_end(&search, false, false, 0);
        }
        sheet.add(&toolbar);
        let list = vertical(0);
        sheet.add(&list);
        self.fill_build_list(&list, &rows, "");
        let ui = Rc::downgrade(self);
        search.connect_changed(move |entry| {
            if let Some(ui) = ui.upgrade() {
                ui.fill_build_list(&list, &rows, &entry.text());
            }
        });
        self.content
            .add(&columns(&sheet, "Overview", &overview, None));
    }

    fn fill_build_list(
        self: &Rc<Self>,
        parent: &gtk::Box,
        rows: &[(i64, String, usize, Option<i128>)],
        query: &str,
    ) {
        clear(parent);
        let table = Table::new(&[("Name", false), ("Parts", true), ("Recorded cost", true)]);
        let query = query.trim().to_lowercase();
        for (id, name, count, total) in rows
            .iter()
            .filter(|row| row.1.to_lowercase().contains(&query))
        {
            let id = *id;
            let name = self.text_button(name, move |ui| ui.navigate(Page::Build(id)));
            align_button_label(&name);
            table.row(vec![
                name.upcast(),
                right_label(&count.to_string()).upcast(),
                right_label(&money(*total)).upcast(),
            ]);
        }
        parent.add(&table.finish(if rows.is_empty() {
            "Create a build to start tracking its costs."
        } else {
            "No matching builds."
        }));
        parent.show_all();
    }

    fn inventory_page(self: &Rc<Self>, state: &Snapshot) {
        let header = self.page_header("Inventory");
        let parts: Vec<_> = state
            .parts
            .iter()
            .filter(|part| part.build_id.is_none())
            .cloned()
            .collect();
        if parts.iter().any(|part| part.receipt_id.is_none()) {
            header.pack_end(
                &self.primary("Record receipt", |ui| ui.receipt_editor(None)),
                false,
                false,
                0,
            );
        }
        let title = horizontal(8);
        title.pack_start(&heading("Unassigned parts", 18), true, true, 0);
        let shares = build_shares(state, INVENTORY_GROUP_ID);
        if let Some(total) = cost(None, &parts, &shares).total {
            title.add(&muted(&format!("Recorded spend {}", money(Some(total)))));
        }
        self.content.add(&title);
        self.content.add(&self.parts_worksheet(
            None,
            &parts,
            state.builds.iter().any(|b| b.deleted_at.is_none()),
        ));
    }

    fn build_page(self: &Rc<Self>, state: &Snapshot, build: &Build) {
        let title = self.page_header(&build.name);
        let actions = gtk::MenuButton::new();
        actions.set_label("Build actions");
        let menu = gtk::Popover::new(Some(&actions));
        let choices = vertical(1);
        margins(&choices, 5);
        for (name, duplicate) in [("Rename", false), ("Duplicate as plan", true)] {
            let build = build.clone();
            let weak_menu = menu.downgrade();
            let item = self.text_button(name, move |ui| {
                if let Some(menu) = weak_menu.upgrade() {
                    menu.popdown();
                }
                ui.build_editor(Some(&build), duplicate);
            });
            align_button_label(&item);
            choices.add(&item);
        }
        choices.add(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let id = build.id;
        let name = build.name.clone();
        let weak_menu = menu.downgrade();
        let delete = self.text_button("Delete build", move |ui| {
            if let Some(menu) = weak_menu.upgrade() {
                menu.popdown();
            }
            if ui.confirm(
                "Delete build?",
                &format!("{name} will move to Trash and be permanently deleted after 7 days."),
                "Delete build",
            ) {
                ui.commit(
                    Command::DeleteBuild { id },
                    Page::Home,
                    "Build moved to Trash",
                );
            }
        });
        appearance::destructive_text(&delete);
        align_button_label(&delete);
        choices.add(&delete);
        choices.show_all();
        menu.set_can_focus(false);
        menu.add(&choices);
        actions.set_popover(Some(&menu));
        title.pack_end(&actions, false, false, 0);

        let parts = build_parts(state, id);
        let sheet = vertical(8);
        let headline = vertical(4);
        headline.add(&heading("Parts", 18));
        let estimates: Vec<_> = parts
            .iter()
            .filter(|p| p.selected)
            .filter_map(|p| p.estimate)
            .collect();
        if !estimates.is_empty() {
            let total: i128 = estimates.iter().copied().map(i128::from).sum();
            let unpriced = parts
                .iter()
                .filter(|p| p.selected && p.estimate.is_none() && p.paid.is_none())
                .count();
            let note = if unpriced == 0 {
                String::new()
            } else {
                format!(" · {unpriced} unpriced")
            };
            headline.add(&muted(&format!(
                "Estimated parts {}{note}",
                money(Some(total))
            )));
        }
        sheet.add(&headline);
        sheet.add(&self.parts_worksheet(Some(id), &parts, false));

        let totals = cost(Some(build), &parts, &build_shares(state, id));
        let summary = vertical(8);
        summary.add(&heading(&money(totals.total), 28));
        if let Some(itemized) = totals.itemized {
            for (label, amount) in [
                ("Parts", totals.parts),
                ("Shipping", totals.shipping),
                ("Tax", totals.tax),
                ("Part adjustments", totals.adjustments),
                ("Receipt discounts", -totals.discounts),
            ] {
                if label == "Parts" || amount != 0 {
                    summary.add(&metric(label, &money(Some(amount))));
                }
            }
            if build.total_paid.is_some() {
                summary.add(&separator());
                summary.add(&metric("Itemized subtotal", &money(Some(itemized))));
            }
        }
        let build = build.clone();
        let edit = self.text_button("Edit costs", move |ui| ui.cost_editor(&build));
        self.content
            .add(&columns(&sheet, "Build cost", &summary, Some(&edit)));
    }

    fn parts_worksheet(
        self: &Rc<Self>,
        build_id: Option<i64>,
        parts: &[Part],
        can_assign: bool,
    ) -> gtk::Box {
        let sheet = vertical(10);
        let entry = horizontal(8);
        let name = gtk::Entry::new();
        name.set_placeholder_text(Some("Part name"));
        name.set_max_length(140);
        name.set_widget_name("quick-part-name");
        let paid = gtk::Entry::new();
        paid.set_placeholder_text(Some("Paid (USD)"));
        paid.set_width_chars(12);
        paid.set_widget_name("quick-part-paid");
        let name_weak = name.downgrade();
        let paid_weak = paid.downgrade();
        let add = self.primary("Add part", move |ui| {
            let Some(name) = name_weak.upgrade() else {
                return;
            };
            let Some(paid) = paid_weak.upgrade() else {
                return;
            };
            let part = PartInput {
                id: None,
                build_id,
                name: name.text().to_string(),
                paid: paid.text().to_string(),
                variant: String::new(),
                link: String::new(),
                slot: String::new(),
                quantity: 1,
                estimate: String::new(),
                shipping_paid: String::new(),
                tax_paid: String::new(),
                price_adjustment: String::new(),
                selected: true,
            };
            ui.commit(Command::SavePart { part }, ui.page.get(), "Part added");
            if let Some(entry) = ui.quick_part_fields().first() {
                entry.grab_focus();
            }
        });
        for field in [&name, &paid] {
            let add = add.downgrade();
            field.connect_activate(move |_| {
                if let Some(add) = add.upgrade() {
                    add.clicked();
                }
            });
        }
        entry.pack_start(&name, true, true, 0);
        entry.add(&paid);
        entry.add(&add);
        entry.add(&self.text_button("Add with details", move |ui| ui.part_editor(build_id, None)));
        sheet.add(&entry);

        let table = Table::new(&[
            ("Part", false),
            ("Estimate", true),
            ("Total paid", true),
            ("", true),
        ]);
        for part in parts {
            let identity = vertical(2);
            let name = label(&part.name);
            name.set_line_wrap(true);
            identity.add(&name);
            let details = part.details();
            if !details.is_empty() {
                identity.add(&muted(&details));
            }
            if !part.link.is_empty() {
                let links = horizontal(3);
                let link = part.link.clone();
                links.add(&self.text_button("Open listing", move |ui| ui.open_listing(&link)));
                let part = part.clone();
                links.add(&self.text_button("Price history", move |ui| ui.price_history(&part)));
                identity.add(&links);
            }
            let actions = horizontal(3);
            let selected_part = part.clone();
            if let Some(receipt_id) = part.receipt_id {
                actions
                    .add(&self.text_button("Receipt", move |ui| ui.edit_receipt_by_id(receipt_id)));
                actions
                    .add(&self.text_button("Charges", move |ui| ui.charges_editor(&selected_part)));
            } else {
                actions.add(&self.text_button("Edit", move |ui| {
                    ui.part_editor(build_id, Some(&selected_part))
                }));
            }
            if can_assign {
                let part = part.clone();
                actions
                    .add(&self.text_button("Assign to build", move |ui| ui.assign_editor(&part)));
            }
            table.row(vec![
                identity.upcast(),
                right_label(&money(part.estimate)).upcast(),
                right_label(&money(part.total())).upcast(),
                actions.upcast(),
            ]);
        }
        let empty = if build_id.is_none() {
            "Add parts you bought separately or are saving for a future build."
        } else {
            "No parts added."
        };
        sheet.add(&table.finish(empty));
        sheet
    }

    fn quick_part_fields(&self) -> Vec<gtk::Entry> {
        fn find(container: &gtk::Container, entries: &mut Vec<gtk::Entry>) {
            for child in container.children() {
                if let Some(entry) = child.downcast_ref::<gtk::Entry>()
                    && matches!(
                        entry.widget_name().as_str(),
                        "quick-part-name" | "quick-part-paid"
                    )
                {
                    entries.push(entry.clone());
                }
                if let Some(container) = child.downcast_ref::<gtk::Container>() {
                    find(container, entries);
                }
            }
        }
        let mut entries = Vec::new();
        find(self.content.upcast_ref(), &mut entries);
        entries
    }

    fn receipts_page(self: &Rc<Self>, state: &Snapshot) {
        let heading = self.page_header("Receipts");
        if state.parts.iter().any(|part| {
            part.selected
                && part.receipt_id.is_none()
                && (part.build_id.is_none()
                    || state
                        .builds
                        .iter()
                        .any(|build| Some(build.id) == part.build_id && build.deleted_at.is_none()))
        }) {
            heading.pack_end(
                &self.primary("Record receipt", |ui| ui.receipt_editor(None)),
                false,
                false,
                0,
            );
        }
        let table = Table::new(&[
            ("Receipt", false),
            ("Assigned to", false),
            ("Recorded", false),
            ("Total", true),
        ]);
        for receipt in &state.receipts {
            let id = receipt.id;
            let names = state
                .shares
                .iter()
                .filter(|share| share.receipt_id == id)
                .filter_map(|share| {
                    if share.build_id == INVENTORY_GROUP_ID {
                        Some("Inventory")
                    } else {
                        state
                            .builds
                            .iter()
                            .find(|build| build.id == share.build_id)
                            .map(|build| build.name.as_str())
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let reference =
                self.text_button(&receipt.reference, move |ui| ui.edit_receipt_by_id(id));
            align_button_label(&reference);
            let names = label(&names);
            names.set_line_wrap(true);
            table.row(vec![
                reference.upcast(),
                names.upcast(),
                label(&date(&receipt.date)).upcast(),
                right_label(&money(Some(receipt.charged))).upcast(),
            ]);
        }
        self.content
            .add(&table.finish("Add a part in Inventory or on a build to record a receipt."));
    }

    fn trash_page(self: &Rc<Self>, state: &Snapshot) {
        self.page_header("Trash");
        self.content
            .add(&muted("Items are permanently deleted after 7 days."));
        let table = Table::new(&[
            ("Name", false),
            ("Type", false),
            ("Auto-deletes", false),
            ("", true),
        ]);
        for item in &state.trash {
            let expires = glib::DateTime::from_unix_local(item.auto_delete_at)
                .and_then(|date| date.format("%b %-d, %Y · %-I:%M %p"))
                .map(|date| date.to_string())
                .unwrap_or_else(|_| "—".to_owned());
            let id = item.id;
            let kind = item.kind;
            let (type_name, delete_title) = match kind {
                TrashKind::Build => ("Build", "Permanently delete build?"),
                TrashKind::Part => ("Part", "Permanently delete part?"),
                TrashKind::Receipt => ("Receipt", "Permanently delete receipt?"),
            };
            let restore = self.text_button("Restore", move |ui| {
                let command = match kind {
                    TrashKind::Build => Command::RestoreBuild { id },
                    TrashKind::Part => Command::RestorePart { id },
                    TrashKind::Receipt => Command::RestoreReceipt { id },
                };
                ui.commit(command, Page::Trash, &format!("{type_name} restored"));
            });
            let name = item.name.clone();
            let delete = self.text_button("×", move |ui| {
                if ui.confirm(
                    delete_title,
                    &format!("{name} will be permanently removed from Trash."),
                    "Delete now",
                ) {
                    let command = match kind {
                        TrashKind::Build => Command::PurgeBuild { id },
                        TrashKind::Part => Command::PurgePart { id },
                        TrashKind::Receipt => Command::PurgeReceipt { id },
                    };
                    ui.commit(
                        command,
                        Page::Trash,
                        &format!("{type_name} permanently deleted"),
                    );
                }
            });
            delete.set_tooltip_text(Some("Delete now"));
            if let Some(accessible) = delete.accessible() {
                use gtk::atk::prelude::AtkObjectExt;
                accessible.set_name("Delete now");
            }
            let actions = horizontal(4);
            actions.set_halign(Align::End);
            actions.add(&restore);
            actions.add(&delete);
            table.row(vec![
                label(&item.name).upcast(),
                label(type_name).upcast(),
                label(&expires).upcast(),
                actions.upcast(),
            ]);
        }
        self.content.add(&table.finish("Trash is empty."));
    }

    fn edit_receipt_by_id(self: &Rc<Self>, id: i64) {
        let receipt = self
            .snapshot
            .borrow()
            .receipts
            .iter()
            .find(|receipt| receipt.id == id)
            .cloned();
        if let Some(receipt) = receipt.as_ref() {
            self.receipt_editor(Some(receipt));
        }
    }

    fn open_listing(&self, link: &str) {
        let result = store::listing_url(link).and_then(|url| {
            gio::AppInfo::launch_default_for_uri(url.as_str(), None::<&gio::AppLaunchContext>)?;
            Ok(())
        });
        if let Err(error) = result {
            self.error(&error.to_string());
        }
    }

    fn commit(self: &Rc<Self>, command: Command, page: Page, message: &str) {
        match self.execute(command) {
            Ok(_) => self.update(page, message),
            Err(error) => self.error(&error.to_string()),
        }
    }

    fn export_backup(&self) {
        match backup(&self.db.borrow(), &self.directory, &self.window()) {
            Ok(true) => self.status.set_text("Backup exported"),
            Ok(false) => {}
            Err(error) => self.error(&error.to_string()),
        }
    }

    fn restore_backup(self: &Rc<Self>) {
        let confirm = || {
            self.confirm(
                "Restore this verified backup?",
                "This will replace your current Workbench records. Workbench will save a recovery copy first.",
                "Restore backup",
            )
        };
        let result = restore(
            &mut self.db.borrow_mut(),
            &self.directory,
            &self.window(),
            &confirm,
        );
        match result {
            Ok(Some(path)) => {
                self.update(Page::Home, "Backup restored");
                self.message(
                    gtk::MessageType::Info,
                    &format!(
                        "Backup restored. Your recovery copy is at\n{}",
                        path.display()
                    ),
                );
            }
            Ok(None) => {}
            Err(error) => self.error(&error.to_string()),
        }
    }

    fn message(&self, kind: gtk::MessageType, message: &str) {
        let title = if kind == gtk::MessageType::Error {
            "Something went wrong"
        } else {
            "Workbench"
        };
        let sheet = forms::Sheet::new(self, title, 420);
        let text = label(message);
        text.set_line_wrap(true);
        text.set_selectable(true);
        sheet.body.add(&text);
        let close = sheet.button("Close", ResponseType::Close, 1);
        sheet.open_on(Some(&close));
        sheet.wait();
        sheet.close();
    }

    fn error(&self, message: &str) {
        self.message(gtk::MessageType::Error, message);
    }

    fn confirm(&self, title: &str, detail: &str, action: &str) -> bool {
        let sheet = forms::Sheet::new(self, title, 440);
        let text = label(detail);
        text.set_line_wrap(true);
        sheet.body.add(&text);
        let cancel = sheet.button("Cancel", ResponseType::Cancel, 0);
        sheet.button(action, ResponseType::Accept, 2);
        sheet.open_on(Some(&cancel));
        let accepted = sheet.wait() == ResponseType::Accept;
        sheet.close();
        accepted
    }
}

fn build_parts(state: &Snapshot, id: i64) -> Vec<Part> {
    state
        .parts
        .iter()
        .filter(|part| part.build_id == Some(id))
        .cloned()
        .collect()
}

fn build_shares(state: &Snapshot, id: i64) -> Vec<ReceiptShare> {
    state
        .shares
        .iter()
        .filter(|share| share.build_id == id)
        .cloned()
        .collect()
}

// Stored times are UTC.
fn date(value: &str) -> String {
    glib::DateTime::from_iso8601(&format!("{}Z", value.replace(' ', "T")), None)
        .and_then(|time| time.to_local())
        .and_then(|time| time.format("%Y-%m-%d"))
        .map_or_else(|_| value.into(), |date| date.to_string())
}

fn columns(
    sheet: &gtk::Box,
    title: &str,
    overview: &gtk::Box,
    action: Option<&gtk::Button>,
) -> gtk::Box {
    let layout = horizontal(22);
    let side = vertical(10);
    side.set_width_request(235);
    let header = horizontal(4);
    header.pack_start(&heading(title, 18), true, true, 0);
    if let Some(button) = action {
        header.pack_end(button, false, false, 0);
    }
    side.add(&header);
    side.add(&frame(overview, 15));
    layout.pack_start(sheet, true, true, 0);
    layout.pack_end(&side, false, false, 0);
    layout
}

fn metric(name: &str, value: &str) -> gtk::Box {
    let row = horizontal(8);
    row.pack_start(&muted(name), true, true, 0);
    row.pack_end(&right_label(value), false, false, 0);
    row
}

fn vertical(spacing: i32) -> gtk::Box {
    gtk::Box::new(Orientation::Vertical, spacing)
}
fn horizontal(spacing: i32) -> gtk::Box {
    gtk::Box::new(Orientation::Horizontal, spacing)
}
fn separator() -> gtk::Separator {
    gtk::Separator::new(Orientation::Horizontal)
}

fn margins(widget: &impl IsA<gtk::Widget>, size: i32) {
    widget.set_margin_top(size);
    widget.set_margin_bottom(size);
    widget.set_margin_start(size);
    widget.set_margin_end(size);
}

fn clear(container: &impl IsA<gtk::Container>) {
    for child in container.children() {
        container.remove(&child);
    }
}

fn label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label
}

fn right_label(text: &str) -> gtk::Label {
    let label = label(text);
    label.set_xalign(1.0);
    label
}

fn muted(text: &str) -> gtk::Label {
    let label = label(text);
    label.style_context().add_class("dim-label");
    label
}

fn caption(text: &str) -> gtk::Label {
    let label = heading(text, 11);
    label.style_context().add_class("dim-label");
    label
}

fn heading(text: &str, points: i32) -> gtk::Label {
    let label = label(text);
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrSize::new(points * pango::SCALE));
    attrs.insert(pango::AttrInt::new_weight(pango::Weight::Semibold));
    label.set_attributes(Some(&attrs));
    label
}

fn align_button_label(button: &gtk::Button) {
    if let Some(label) = button.child().and_downcast::<gtk::Label>() {
        label.set_xalign(0.0);
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_max_width_chars(52);
    }
}

fn frame(child: &impl IsA<gtk::Widget>, padding: i32) -> gtk::Box {
    let frame = vertical(0);
    appearance::surface(&frame, appearance::Surface::Panel);
    let inner = vertical(0);
    margins(&inner, padding.max(3));
    inner.add(child);
    frame.add(&inner);
    frame
}

fn scroll(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let window = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    window.set_policy(PolicyType::Never, PolicyType::Automatic);
    window.add(child);
    window
}

struct Table {
    grid: gtk::Grid,
    columns: usize,
    rows: Cell<i32>,
}

impl Table {
    fn new(columns: &[(&str, bool)]) -> Self {
        let grid = gtk::Grid::new();
        grid.set_column_spacing(12);
        let table = Self {
            grid,
            columns: columns.len(),
            rows: Cell::new(0),
        };
        for (index, (name, right)) in columns.iter().enumerate() {
            let column = heading(name, 11);
            if *right {
                column.set_xalign(1.0);
            }
            table.cell(column.upcast(), index, 0);
        }
        table
    }

    fn cell(&self, widget: gtk::Widget, column: usize, row: i32) {
        widget.set_margin_top(6);
        widget.set_margin_bottom(6);
        if column == 0 {
            widget.set_hexpand(true);
            widget.set_margin_start(12);
        }
        if column == self.columns - 1 {
            widget.set_margin_end(12);
        }
        if widget.is::<gtk::Box>() && column == self.columns - 1 {
            widget.set_halign(Align::End);
        }
        self.grid.attach(&widget, column as i32, row, 1, 1);
    }

    fn row(&self, items: Vec<gtk::Widget>) {
        let index = self.rows.get();
        let line = separator();
        line.set_opacity(if index == 0 { 0.55 } else { 0.32 });
        self.grid
            .attach(&line, 0, index * 2 + 1, self.columns as i32, 1);
        for (column, widget) in items.into_iter().enumerate() {
            self.cell(widget, column, index * 2 + 2);
        }
        self.rows.set(index + 1);
    }

    fn finish(&self, message: &str) -> gtk::Box {
        if self.rows.get() == 0 {
            let note = muted(message);
            note.set_line_wrap(true);
            return frame(&note, 14);
        }
        frame(&self.grid, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::Widget;
    use gtk::glib::translate::IntoGlib;

    fn find<T: IsA<Widget> + Clone + 'static>(
        widget: &Widget,
        predicate: &impl Fn(&T) -> bool,
    ) -> Option<T> {
        if let Some(widget) = widget.downcast_ref::<T>()
            && predicate(widget)
        {
            return Some(widget.clone());
        }
        widget
            .downcast_ref::<gtk::Container>()?
            .children()
            .iter()
            .find_map(|child| find(child, predicate))
    }

    fn button(root: &Widget, name: &str) -> gtk::Button {
        find(root, &|button: &gtk::Button| {
            button.label().as_deref() == Some(name)
        })
        .unwrap()
    }

    /// The form or message currently open inside the window.
    fn sheet(window: &gtk::ApplicationWindow) -> Widget {
        window
            .child()
            .unwrap()
            .downcast::<gtk::Overlay>()
            .unwrap()
            .children()
            .into_iter()
            .rev()
            .find(|child| child.is::<gtk::EventBox>())
            .expect("Open sheet")
    }

    fn press(sheet: &Widget, response: ResponseType) {
        let name = format!("response:{}", response.into_glib());
        find(sheet, &|button: &gtk::Button| {
            button.widget_name().as_str() == name
        })
        .expect("Sheet button")
        .clicked();
    }

    fn respond(
        window: &gtk::ApplicationWindow,
        title: &'static str,
        fill: impl FnOnce(&Widget) + 'static,
    ) {
        respond_with(window, title, ResponseType::Accept, fill);
    }

    fn respond_with(
        window: &gtk::ApplicationWindow,
        title: &'static str,
        response: ResponseType,
        fill: impl FnOnce(&Widget) + 'static,
    ) {
        let window = window.clone();
        glib::idle_add_local_once(move || {
            let sheet = sheet(&window);
            assert!(
                find(&sheet, &|heading: &gtk::Label| heading.text() == title).is_some(),
                "Open {title}"
            );
            fill(&sheet);
            press(&sheet, response);
        });
    }

    fn set_entry(sheet: &Widget, placeholder: &str, value: &str) {
        find(sheet, &|entry: &gtk::Entry| {
            entry.placeholder_text().as_deref().unwrap_or_default() == placeholder
        })
        .unwrap()
        .set_text(value);
    }

    fn respond_to_confirmation(
        window: &gtk::ApplicationWindow,
        title: &'static str,
        response: ResponseType,
    ) {
        let window = window.clone();
        glib::idle_add_local_once(move || {
            let sheet = sheet(&window);
            assert!(
                find(&sheet, &|heading: &gtk::Label| heading.text() == title).is_some(),
                "Open {title}"
            );
            assert!(appearance::is_dark(&sheet));
            press(&sheet, response);
        });
    }

    #[test]
    #[ignore = "requires a graphical session"]
    fn native_widgets_save_builds_parts_and_receipts() {
        gtk::init().unwrap();
        let app = gtk::Application::new(None, gio::ApplicationFlags::NON_UNIQUE);
        app.register(gio::Cancellable::NONE).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("builds.sqlite3");
        let theme_path = directory.path().join("config/theme");
        let db = store::open(&path).unwrap();
        let window = gtk::ApplicationWindow::new(&app);
        window.set_default_size(1130, 760);
        mount(
            &window,
            directory.path().to_path_buf(),
            db,
            Snapshot::default(),
            theme_path.clone(),
            false,
        );
        window.show_all();
        let root = window.upcast_ref::<Widget>();
        let read = store::open(&path).unwrap();
        let theme = find(root, &|control: &gtk::CheckButton| {
            control.label().as_deref() == Some("Light mode")
        })
        .unwrap();
        theme.set_active(false);
        theme.set_active(true);
        assert_eq!(appearance::saved_light_mode(&theme_path), Some(true));
        assert!(!appearance::is_dark(root));
        assert!(
            !window
                .settings()
                .unwrap()
                .is_gtk_application_prefer_dark_theme()
        );
        theme.set_active(false);
        assert_eq!(appearance::saved_light_mode(&theme_path), Some(false));
        assert!(appearance::is_dark(root));
        assert!(
            window
                .settings()
                .unwrap()
                .is_gtk_application_prefer_dark_theme()
        );

        respond(&window, "New build", |dialog| {
            assert!(appearance::is_dark(dialog));
            set_entry(dialog, "", "Field watch");
        });
        button(root, "New build").clicked();
        let snapshot = store::load(&read).unwrap();
        let build_id = snapshot.builds[0].id;
        assert_eq!(snapshot.builds[0].name, "Field watch");

        for (name, value) in [("quick-part-name", "Case"), ("quick-part-paid", "45.25")] {
            find(root, &|entry: &gtk::Entry| entry.widget_name() == name)
                .unwrap()
                .set_text(value);
        }
        button(root, "Add part").clicked();
        assert_eq!(store::load(&read).unwrap().parts[0].paid, Some(4525));

        respond(&window, "Edit build costs", |dialog| {
            set_entry(dialog, "0.00", "3.15")
        });
        button(root, "Edit costs").clicked();
        assert_eq!(
            store::load(&read).unwrap().builds[0].extra_shipping,
            Some(315)
        );

        button(root, "Inventory").clicked();
        respond(&window, "Add a part", |dialog| {
            set_entry(dialog, "e.g. 38 mm case", "Spare dial");
            set_entry(dialog, "Before shipping and tax", "12.15");
            set_entry(dialog, "https://…", "https://example.com/dial");
        });
        button(root, "Add with details").clicked();
        let reopen = window.clone();
        respond(&window, "Price history", move |dialog| {
            set_entry(dialog, "0.00", "11.50");
            glib::idle_add_local_once(move || press(&sheet(&reopen), ResponseType::Cancel));
        });
        button(root, "Price history").clicked();
        let spare = store::load(&read)
            .unwrap()
            .parts
            .into_iter()
            .find(|part| part.name == "Spare dial")
            .unwrap();
        assert_eq!(
            store::listing_prices(&read, spare.id).unwrap()[0].price,
            1150
        );
        respond(&window, "Assign to build", move |dialog| {
            find(dialog.upcast_ref(), &|_: &gtk::ComboBoxText| true)
                .unwrap()
                .set_active_id(Some(&build_id.to_string()));
        });
        button(root, "Assign to build").clicked();
        assert!(
            store::load(&read)
                .unwrap()
                .parts
                .iter()
                .all(|part| part.build_id == Some(build_id))
        );

        button(root, "Receipts").clicked();
        respond(&window, "Record receipt", |dialog| {
            set_entry(dialog, "e.g. AliExpress order 123", "Supplier order");
            for name in ["Case", "Spare dial"] {
                find(dialog.upcast_ref(), &|item: &gtk::CheckButton| {
                    item.label().as_deref() == Some(name)
                })
                .unwrap()
                .set_active(true);
            }
        });
        button(root, "Record receipt").clicked();
        let saved = store::load(&read).unwrap();
        assert_eq!(saved.receipts[0].charged, 5740);
        assert_eq!(
            cost(Some(&saved.builds[0]), &saved.parts, &saved.shares).total,
            Some(6055)
        );

        button(root, "Field watch").clicked();
        let actions = find(root, &|menu: &gtk::MenuButton| {
            menu.label().as_deref() == Some("Build actions")
        })
        .unwrap();
        respond(&window, "Duplicate as plan", |_| {});
        button(actions.popover().unwrap().upcast_ref(), "Duplicate as plan").clicked();
        let cloned = store::load(&read).unwrap();
        assert_eq!(cloned.builds[0].name, "Field watch copy");
        assert_eq!(
            cost(
                Some(&cloned.builds[0]),
                &build_parts(&cloned, cloned.builds[0].id),
                &[]
            )
            .total,
            None
        );
        let actions = find(root, &|menu: &gtk::MenuButton| {
            menu.label().as_deref() == Some("Build actions")
        })
        .unwrap();
        respond_to_confirmation(&window, "Delete build?", ResponseType::Accept);
        button(actions.popover().unwrap().upcast_ref(), "Delete build").clicked();
        assert!(store::load(&read).unwrap().builds[0].deleted_at.is_some());
        button(root, "Trash").clicked();
        assert!(find(root, &|label: &gtk::Label| label.text() == "Auto-deletes").is_some());
        assert!(find(root, &|label: &gtk::Label| label.text().contains(" · ")).is_some());
        button(root, "Restore").clicked();
        assert!(store::load(&read).unwrap().builds[0].deleted_at.is_none());
        let copy_id = cloned.builds[0].id;
        button(root, "Field watch copy").clicked();
        let actions = find(root, &|menu: &gtk::MenuButton| {
            menu.label().as_deref() == Some("Build actions")
        })
        .unwrap();
        respond_to_confirmation(&window, "Delete build?", ResponseType::Accept);
        button(actions.popover().unwrap().upcast_ref(), "Delete build").clicked();
        button(root, "Trash").clicked();
        respond_to_confirmation(&window, "Permanently delete build?", ResponseType::Cancel);
        button(root, "×").clicked();
        assert!(
            store::load(&read)
                .unwrap()
                .builds
                .iter()
                .any(|build| build.id == copy_id)
        );
        respond_to_confirmation(&window, "Permanently delete build?", ResponseType::Accept);
        button(root, "×").clicked();
        let after = store::load(&read).unwrap();
        assert!(after.builds.iter().all(|build| build.id != copy_id));
        assert_eq!(after.receipts[0].charged, 5740);

        button(root, "Receipts").clicked();
        respond_with(&window, "Edit receipt", ResponseType::Reject, {
            let window = window.clone();
            move |_| respond_to_confirmation(&window, "Remove receipt?", ResponseType::Accept)
        });
        button(root, "Supplier order").clicked();
        button(root, "Trash").clicked();
        assert!(find(root, &|label: &gtk::Label| label.text() == "Receipt").is_some());
        button(root, "Restore").clicked();
        assert_eq!(store::load(&read).unwrap().receipts[0].charged, 5740);

        button(root, "Field watch").clicked();
        find(root, &|entry: &gtk::Entry| {
            entry.widget_name() == "quick-part-name"
        })
        .unwrap()
        .set_text("Spare spring");
        button(root, "Add part").clicked();
        respond_with(&window, "Edit part", ResponseType::Reject, {
            let window = window.clone();
            move |_| respond_to_confirmation(&window, "Remove part?", ResponseType::Accept)
        });
        button(root, "Edit").clicked();
        button(root, "Trash").clicked();
        assert!(find(root, &|label: &gtk::Label| label.text() == "Part").is_some());
        button(root, "Restore").clicked();
        assert!(
            store::load(&read)
                .unwrap()
                .parts
                .iter()
                .any(|part| part.name == "Spare spring")
        );

        let build_search = find(root, &|entry: &gtk::SearchEntry| {
            entry.widget_name() == "sidebar-build-search"
        })
        .unwrap();
        build_search.set_text("Nonexistent");
        assert!(
            find(root, &|label: &gtk::Label| label.text()
                == "No matching builds")
            .is_some()
        );
        build_search.set_text("");
        button(root, "Inventory").clicked();
        for (key, value) in [
            ("quick-part-name", "Spare crown"),
            ("quick-part-paid", "20.00"),
        ] {
            find(root, &|entry: &gtk::Entry| entry.widget_name() == key)
                .unwrap()
                .set_text(value);
        }
        button(root, "Add part").clicked();
        assert!(
            store::load(&read)
                .unwrap()
                .parts
                .iter()
                .any(|part| { part.build_id.is_none() && part.name == "Spare crown" })
        );
        respond(&window, "Record receipt", |dialog| {
            set_entry(dialog, "e.g. AliExpress order 123", "Inventory order");
            find(dialog.upcast_ref(), &|_: &gtk::SearchEntry| true)
                .unwrap()
                .set_text("crown");
            let spare = find(dialog.upcast_ref(), &|part: &gtk::CheckButton| {
                part.label().as_deref() == Some("Spare crown")
            })
            .unwrap();
            assert!(spare.parent().unwrap().is_visible());
            spare.set_active(true);
            let spring = find(dialog.upcast_ref(), &|part: &gtk::CheckButton| {
                part.label().as_deref() == Some("Spare spring")
            })
            .unwrap();
            assert!(!spring.parent().unwrap().is_visible());
        });
        button(root, "Record receipt").clicked();
        let inventory_receipt = store::load(&read).unwrap();
        assert_eq!(inventory_receipt.receipts[0].reference, "Inventory order");
        assert_eq!(inventory_receipt.receipts[0].charged, 2000);
        assert!(
            inventory_receipt
                .shares
                .iter()
                .any(|share| share.build_id == INVENTORY_GROUP_ID)
        );
        window.close();
    }
}
