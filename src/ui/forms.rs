use super::*;
use crate::models::decimal;
use gtk::glib::translate::IntoGlib;

/// A panel that opens inside the main window, over a dimmed backdrop, instead
/// of a separate window. `wait` blocks (running a nested loop) until a button
/// or Escape answers it, so callers read like they did with dialogs.
pub(super) struct Sheet {
    overlay: gtk::Overlay,
    shell: gtk::Box,
    window: gtk::ApplicationWindow,
    scrim: gtk::EventBox,
    scroller: gtk::ScrolledWindow,
    pub body: gtk::Box,
    buttons: gtk::Box,
    response: Rc<Cell<Option<ResponseType>>>,
    main_loop: glib::MainLoop,
    default: RefCell<Option<gtk::Button>>,
}

impl Sheet {
    pub fn new(ui: &Workbench, title: &str, width: i32) -> Self {
        let scrim = gtk::EventBox::new();
        appearance::scrim(&scrim);
        let sheet = vertical(0);
        sheet.set_halign(Align::Center);
        sheet.set_valign(Align::Center);
        sheet.set_size_request(width, -1);
        margins(&sheet, 14);
        appearance::sheet(&sheet);
        let head = heading(title, 15);
        head.set_margin_top(18);
        head.set_margin_start(24);
        head.set_margin_end(24);
        head.set_margin_bottom(4);
        sheet.add(&head);
        let body = vertical(9);
        margins(&body, 24);
        body.set_margin_top(10);
        body.set_margin_bottom(14);
        let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroller.set_policy(PolicyType::Never, PolicyType::Automatic);
        scroller.set_propagate_natural_height(true);
        scroller.set_shadow_type(gtk::ShadowType::None);
        scroller.set_overlay_scrolling(false);
        scroller.add(&body);
        sheet.pack_start(&scroller, true, true, 0);
        let buttons = horizontal(8);
        buttons.set_margin_start(24);
        buttons.set_margin_end(24);
        buttons.set_margin_bottom(16);
        buttons.set_margin_top(2);
        sheet.pack_end(&buttons, false, false, 0);
        scrim.add(&sheet);
        let response = Rc::new(Cell::new(None));
        let main_loop = glib::MainLoop::new(None, false);
        {
            let response = response.clone();
            let main_loop = main_loop.clone();
            scrim.connect_key_press_event(move |_, key| {
                if key.keyval() == gtk::gdk::keys::constants::Escape {
                    response.set(Some(ResponseType::Cancel));
                    main_loop.quit();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        Self {
            overlay: ui.overlay.clone(),
            shell: ui.shell.clone(),
            window: ui.window(),
            scrim,
            scroller,
            body,
            buttons,
            response,
            main_loop,
            default: RefCell::new(None),
        }
    }

    /// Adds a button. `kind` 0 is plain, 1 is the main action, 2 is destructive.
    pub fn button(&self, text: &str, response: ResponseType, kind: u8) -> gtk::Button {
        let button = gtk::Button::with_label(text);
        match kind {
            1 => {
                appearance::primary(&button);
                button.set_can_default(true);
                *self.default.borrow_mut() = Some(button.clone());
                self.buttons.pack_end(&button, false, false, 0);
            }
            2 => {
                button.set_relief(gtk::ReliefStyle::None);
                appearance::destructive_text(&button);
                self.buttons.pack_start(&button, false, false, 0);
            }
            _ => {
                button.set_relief(gtk::ReliefStyle::None);
                self.buttons.pack_end(&button, false, false, 0);
            }
        }
        button.set_widget_name(&format!("response:{}", response.into_glib()));
        let responder = self.responder();
        button.connect_clicked(move |_| responder(response));
        button
    }

    pub fn responder(&self) -> impl Fn(ResponseType) + 'static {
        let response = self.response.clone();
        let main_loop = self.main_loop.clone();
        move |answer| {
            response.set(Some(answer));
            main_loop.quit();
        }
    }

    fn first_entry(widget: &gtk::Widget) -> Option<gtk::Entry> {
        if let Some(entry) = widget.downcast_ref::<gtk::Entry>()
            && gtk::prelude::WidgetExt::is_visible(entry)
            && !entry.is::<gtk::SearchEntry>()
        {
            return Some(entry.clone());
        }
        widget
            .downcast_ref::<gtk::Container>()?
            .children()
            .iter()
            .find_map(Self::first_entry)
    }

    pub fn open_on(&self, focus: Option<&gtk::Button>) {
        self.open(focus);
    }

    fn open(&self, focus: Option<&gtk::Button>) {
        let room = (self.overlay.allocated_height() - 118).max(220);
        self.scroller.set_max_content_height(room);
        self.scrim.show_all();
        self.overlay.add_overlay(&self.scrim);
        self.shell.set_sensitive(false);
        if let Some(button) = self.default.borrow().as_ref() {
            self.window.set_default(Some(button));
        }
        match focus {
            Some(button) => button.grab_focus(),
            None => {
                if let Some(entry) = Self::first_entry(self.body.upcast_ref()) {
                    entry.grab_focus();
                } else if let Some(button) = self.default.borrow().as_ref() {
                    button.grab_focus();
                }
            }
        }
    }

    pub fn close(&self) {
        self.shell.set_sensitive(true);
        self.window.set_default(None::<&gtk::Widget>);
        self.overlay.remove(&self.scrim);
    }

    pub fn wait(&self) -> ResponseType {
        self.response.set(None);
        let responder = self.responder();
        let id = self.window.connect_delete_event(move |_, _| {
            responder(ResponseType::Cancel);
            glib::Propagation::Proceed
        });
        self.main_loop.run();
        self.window.disconnect(id);
        self.response.take().unwrap_or(ResponseType::Cancel)
    }
}

pub(super) struct Editor {
    sheet: Sheet,
    pub body: gtk::Box,
    error: gtk::Label,
}

impl Editor {
    pub fn new(ui: &Workbench, title: &str, submit: &str, width: i32) -> Self {
        let sheet = Sheet::new(ui, title, width);
        sheet.button(submit, ResponseType::Accept, 1);
        sheet.button("Cancel", ResponseType::Cancel, 0);
        let body = sheet.body.clone();
        let error = label("");
        error.set_line_wrap(true);
        error.set_selectable(true);
        error.style_context().add_class("error");
        error.set_no_show_all(true);
        sheet.body.pack_end(&error, false, false, 0);
        Self { sheet, body, error }
    }

    pub fn action(&self, text: &str, response: ResponseType, destructive: bool) {
        self.sheet
            .button(text, response, if destructive { 2 } else { 0 });
    }

    /// Lets code inside the form answer it, as a button would.
    pub fn responder(&self) -> impl Fn(ResponseType) + 'static {
        self.sheet.responder()
    }

    pub fn run<T>(&self, submit: impl Fn(ResponseType) -> Result<Option<T>>) -> Option<T> {
        self.sheet.open(None);
        let result = loop {
            let response = self.sheet.wait();
            if matches!(
                response,
                ResponseType::Cancel
                    | ResponseType::Close
                    | ResponseType::DeleteEvent
                    | ResponseType::None
            ) {
                break None;
            }
            self.error.hide();
            match submit(response) {
                Ok(Some(value)) => break Some(value),
                Ok(None) => {}
                Err(error) => {
                    self.error.set_text(&error.to_string());
                    self.error.show();
                }
            }
        };
        self.sheet.close();
        result
    }
}

pub(super) fn field(parent: &gtk::Box, title: &str, value: &str, placeholder: &str) -> gtk::Entry {
    let group = vertical(4);
    let caption = label(title);
    let entry = gtk::Entry::new();
    caption.set_mnemonic_widget(Some(&entry));
    entry.set_text(value);
    if !placeholder.is_empty() {
        entry.set_placeholder_text(Some(placeholder));
    }
    entry.set_activates_default(true);
    group.add(&caption);
    group.add(&entry);
    parent.pack_start(&group, true, true, 0);
    entry
}

pub(super) fn hint(parent: &gtk::Box, text: &str) {
    let note = muted(text);
    note.set_line_wrap(true);
    parent.add(&note);
}

struct PartCharges {
    shipping: gtk::Entry,
    tax: gtk::Entry,
    adjustment: gtk::Entry,
}

impl PartCharges {
    fn new(body: &gtk::Box, part: Option<&Part>) -> Self {
        let row = horizontal(12);
        let shipping = field(
            &row,
            "Part shipping (USD)",
            &decimal(part.and_then(|p| p.shipping_paid)),
            "Optional",
        );
        let tax = field(
            &row,
            "Part tax (USD)",
            &decimal(part.and_then(|p| p.tax_paid)),
            "Optional",
        );
        body.add(&row);
        let adjustment = field(
            body,
            "Price adjustment (USD)",
            &decimal(part.and_then(|p| p.price_adjustment)),
            "e.g. -1.25",
        );
        hint(
            body,
            "Use a negative price adjustment for discounts like coins.",
        );
        Self {
            shipping,
            tax,
            adjustment,
        }
    }
}

impl Workbench {
    pub(super) fn build_editor(self: &Rc<Self>, build: Option<&Build>, duplicate: bool) {
        let (title, submit, suggested) = match (build, duplicate) {
            (Some(build), true) => (
                "Duplicate as plan",
                "Create plan",
                format!("{} copy", build.name.chars().take(95).collect::<String>()),
            ),
            (Some(build), false) => ("Rename build", "Save build", build.name.clone()),
            (None, _) => ("New build", "Save build", String::new()),
        };
        let editor = Editor::new(self, title, submit, 440);
        let name = field(&editor.body, "Build name", &suggested, "");
        name.set_max_length(100);
        let total = build
            .is_none()
            .then(|| field(&editor.body, "All-in total (USD)", "", "Optional"));
        if duplicate {
            hint(
                &editor.body,
                "Copies parts, variants, listing links, and estimates. The new build starts with no recorded spend.",
            );
        }
        name.grab_focus();
        if duplicate {
            name.select_region(0, -1);
        }
        let response = editor.run(|_| {
            let name = name.text().to_string();
            let command = if let Some(build) = build.filter(|_| duplicate) {
                Command::DuplicateBuild { id: build.id, name }
            } else {
                Command::SaveBuild {
                    id: build.map(|b| b.id),
                    name,
                    total: total.as_ref().map(|value| value.text().to_string()),
                }
            };
            let id = self
                .execute(command)?
                .as_i64()
                .ok_or("Workbench could not open the saved build.")?;
            Ok(Some(id))
        });
        if let Some(id) = response {
            self.update(
                Page::Build(id),
                if duplicate {
                    "Build plan duplicated"
                } else {
                    "Build saved"
                },
            );
        }
    }

    pub(super) fn cost_editor(self: &Rc<Self>, build: &Build) {
        let editor = Editor::new(self, "Edit build costs", "Save costs", 450);
        let total = field(
            &editor.body,
            "All-in total (USD)",
            &decimal(build.total_paid),
            "Optional",
        );
        hint(
            &editor.body,
            "Leave the total blank to calculate it from itemized costs.",
        );
        let row = horizontal(12);
        let shipping = field(
            &row,
            "Extra shipping",
            &decimal(build.extra_shipping),
            "0.00",
        );
        let tax = field(&row, "Extra tax", &decimal(build.extra_tax), "0.00");
        editor.body.add(&row);
        hint(
            &editor.body,
            "Use for charges that apply to the whole build and are still unrecorded.",
        );
        let draft: Vec<_> = self
            .quick_part_fields()
            .into_iter()
            .map(|entry| entry.text())
            .collect();
        if editor
            .run(|_| {
                self.execute(Command::SetBuildCosts {
                    id: build.id,
                    total: total.text().to_string(),
                    shipping: shipping.text().to_string(),
                    tax: tax.text().to_string(),
                })?;
                Ok(Some(()))
            })
            .is_some()
        {
            self.update(Page::Build(build.id), "Build costs saved");
            for (entry, value) in self.quick_part_fields().into_iter().zip(draft) {
                entry.set_text(&value);
            }
        }
    }

    pub(super) fn part_editor(self: &Rc<Self>, build_id: Option<i64>, part: Option<&Part>) {
        let editor = Editor::new(
            self,
            if part.is_some() {
                "Edit part"
            } else {
                "Add a part"
            },
            "Save part",
            480,
        );
        let content = editor.body.clone();

        let name = field(
            &content,
            "Part name",
            part.map_or("", |p| &p.name),
            "e.g. 38 mm case",
        );
        name.set_max_length(140);
        let prices = horizontal(12);
        let paid = field(
            &prices,
            "Part price (USD)",
            &decimal(part.and_then(|p| p.paid)),
            "Before shipping and tax",
        );
        let estimate = field(
            &prices,
            "Estimate (USD)",
            &decimal(part.and_then(|p| p.estimate)),
            "Optional",
        );
        content.add(&prices);
        let charges = PartCharges::new(&content, part);
        let link = field(
            &content,
            "Listing link",
            part.map_or("", |p| &p.link),
            "https://…",
        );
        link.set_max_length(3000);
        let variant = field(&content, "Variant", part.map_or("", |p| &p.variant), "");
        let options = vertical(6);
        let quantity = field(
            &options,
            "Quantity",
            &part.map_or(1, |p| p.quantity).to_string(),
            "",
        );
        quantity.set_max_length(3);
        let slot = field(
            &options,
            "Option group",
            part.map_or("", |p| &p.slot),
            "Optional",
        );
        let included = gtk::CheckButton::with_label("Include in build");
        included.set_active(part.is_none_or(|p| p.selected));
        if build_id.is_some() {
            options.add(&included);
            let advanced = gtk::Expander::new(Some("Quantity and alternatives"));
            advanced.set_expanded(
                part.is_some_and(|p| !p.slot.is_empty() || !p.selected || p.quantity != 1),
            );
            options.set_margin_top(10);
            advanced.add(&options);
            content.add(&advanced);
        } else {
            content.add(&options);
            if let Some(group) = slot.parent() {
                group.set_no_show_all(true);
            }
        }
        if part.is_some() {
            editor.action("Remove part", ResponseType::Reject, true);
        }
        name.grab_focus();

        if let Some(message) = editor.run(|response| {
            if response == ResponseType::Reject {
                let part = part.ok_or("That part could not be found.")?;
                let detail = if part.total().is_some() {
                    format!("{} will move to Trash for 7 days. Its cost will be removed from the total.", part.name)
                } else {
                    format!("{} will move to Trash for 7 days.", part.name)
                };
                if !self.confirm("Remove part?", &detail, "Remove part") {
                    return Ok(None);
                }
                self.execute(Command::DeletePart { id: part.id })?;
                return Ok(Some("Part moved to Trash"));
            }
            let quantity = quantity
                .text()
                .trim()
                .parse()
                .map_err(|_| "Enter a whole quantity between 1 and 999.")?;
            let input = PartInput {
                id: part.map(|p| p.id),
                build_id,
                name: name.text().to_string(),
                paid: paid.text().to_string(),
                estimate: estimate.text().to_string(),
                quantity,
                variant: variant.text().to_string(),
                link: link.text().to_string(),
                slot: slot.text().to_string(),
                selected: included.is_active(),
                shipping_paid: charges.shipping.text().to_string(),
                tax_paid: charges.tax.text().to_string(),
                price_adjustment: charges.adjustment.text().to_string(),
            };
            self.execute(Command::SavePart { part: input })?;
            Ok(Some("Part saved"))
        }) {
            self.update(self.page.get(), message);
        }
    }

    pub(super) fn charges_editor(self: &Rc<Self>, part: &Part) {
        let editor = Editor::new(self, "Part charges", "Save charges", 450);
        editor.body.add(&heading(&part.name, 15));
        let charges = PartCharges::new(&editor.body, Some(part));
        hint(
            &editor.body,
            "Add charges for this part that aren’t already included on its receipt.",
        );
        if editor
            .run(|_| {
                self.execute(Command::SetPartCharges {
                    id: part.id,
                    shipping_paid: charges.shipping.text().to_string(),
                    tax_paid: charges.tax.text().to_string(),
                    price_adjustment: charges.adjustment.text().to_string(),
                })?;
                Ok(Some(()))
            })
            .is_some()
        {
            self.update(self.page.get(), "Part charges saved");
        }
    }

    pub(super) fn assign_editor(self: &Rc<Self>, part: &Part) {
        let editor = Editor::new(self, "Assign to build", "Assign part", 430);
        editor.body.add(&heading(&part.name, 15));
        let builds = gtk::ComboBoxText::new();
        for build in self
            .snapshot
            .borrow()
            .builds
            .iter()
            .filter(|build| build.deleted_at.is_none())
        {
            builds.append(Some(&build.id.to_string()), &build.name);
        }
        let caption = label("Build");
        caption.set_mnemonic_widget(Some(&builds));
        editor.body.add(&caption);
        editor.body.add(&builds);
        if let Some(name) = editor.run(|_| {
            let build_id = builds
                .active_id()
                .and_then(|id| id.parse().ok())
                .ok_or("Choose a build.")?;
            self.execute(Command::AssignPart {
                id: part.id,
                build_id,
            })?;
            Ok(Some(builds.active_text().unwrap_or_default()))
        }) {
            self.update(Page::Inventory, &format!("Part assigned to {name}"));
        }
    }

    pub(super) fn price_history(self: &Rc<Self>, part: &Part) {
        let editor = Editor::new(self, "Price history", "Log price", 475);
        let header = horizontal(6);
        let identity = vertical(2);
        identity.add(&heading(&part.name, 15));
        if !part.variant.is_empty() {
            identity.add(&muted(&part.variant));
        }
        header.pack_start(&identity, true, true, 0);
        let link = part.link.clone();
        header.pack_end(
            &self.text_button("Open listing", move |ui| ui.open_listing(&link)),
            false,
            false,
            0,
        );
        editor.body.add(&header);
        let price = field(&editor.body, "Observed unit price (USD)", "", "0.00");
        let history = vertical(0);
        let view = scroll(&history);
        view.set_min_content_height(145);
        editor.body.pack_start(&view, true, true, 0);

        let refresh = || -> Result<()> {
            let prices = store::listing_prices(&self.db.borrow(), part.id)?;
            let table = Table::new(&[("Observed", false), ("Unit price", true)]);
            for entry in prices {
                let display = glib::DateTime::from_iso8601(
                    &format!("{}Z", entry.observed_at.replace(' ', "T")),
                    None,
                )
                .and_then(|time| time.to_local())
                .and_then(|time| time.format("%b %-d, %Y · %-I:%M %p"))
                .map_or(entry.observed_at, |date| date.to_string());
                table.row(vec![
                    label(&display).upcast(),
                    right_label(&money(Some(entry.price))).upcast(),
                ]);
            }
            clear(&history);
            history.add(&table.finish("No prices logged for this listing and variant."));
            history.show_all();
            Ok(())
        };
        if let Err(error) = refresh() {
            self.error(&error.to_string());
            return;
        }
        price.grab_focus();
        editor.run::<()>(|_| {
            self.execute(Command::LogListingPrice {
                part_id: part.id,
                price: price.text().to_string(),
            })?;
            price.set_text("");
            price.grab_focus();
            refresh()?;
            self.status.set_text("Listing price logged");
            Ok(None)
        });
    }
}
