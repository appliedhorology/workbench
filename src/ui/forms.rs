use super::*;
use crate::models::decimal;

pub(super) struct Editor {
    pub dialog: gtk::Dialog,
    pub body: gtk::Box,
    error: gtk::Label,
}

impl Editor {
    pub fn new(ui: &Workbench, title: &str, submit: &str, width: i32) -> Self {
        let dialog = gtk::Dialog::with_buttons(
            Some(title),
            Some(&ui.window()),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", ResponseType::Cancel),
                (submit, ResponseType::Accept),
            ],
        );
        dialog.set_default_size(width, -1);
        dialog.set_default_response(ResponseType::Accept);
        if let Some(button) = dialog
            .widget_for_response(ResponseType::Accept)
            .and_downcast::<gtk::Button>()
        {
            appearance::primary(&button);
        }
        let body = vertical(12);
        margins(&body, 16);
        let error = label("");
        error.set_line_wrap(true);
        error.set_selectable(true);
        error.style_context().add_class("error");
        error.set_no_show_all(true);
        let content = dialog.content_area();
        content.pack_start(&body, true, true, 0);
        content.pack_end(&error, false, false, 0);
        error.set_margin_start(16);
        error.set_margin_end(16);
        error.set_margin_bottom(10);
        Self {
            dialog,
            body,
            error,
        }
    }

    pub fn action(&self, text: &str, response: ResponseType, destructive: bool) {
        let button = self.dialog.add_button(text, response);
        if destructive {
            button.style_context().add_class("destructive-action");
        }
    }

    pub fn run<T>(&self, submit: impl Fn(ResponseType) -> Result<Option<T>>) -> Option<T> {
        self.dialog.show_all();
        let result = loop {
            let response = self.dialog.run();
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
        self.dialog.hide();
        self.dialog.close();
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
        let content = vertical(10);
        margins(&content, 2);
        let scroll = scroll(&content);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(570);
        editor.body.pack_start(&scroll, true, true, 0);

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
