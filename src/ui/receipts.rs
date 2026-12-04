use super::forms::{Editor, field, hint};
use super::*;
use crate::{
    models::{SavedReceipt, decimal},
    store::{CostShare, LineInput, ReceiptInput, ShareInput},
};

struct ReceiptLine {
    id: i64,
    saved: Option<u64>,
    selected: gtk::CheckButton,
    display: gtk::Label,
    paid: gtk::Entry,
}

struct SplitLine {
    build_id: i64,
    shipping: gtk::Entry,
    tax: gtk::Entry,
    discount: gtk::Entry,
    total: gtk::Label,
}

struct Draft {
    receipt_id: Option<i64>,
    reference: gtk::Entry,
    shipping: gtk::Entry,
    tax: gtk::Entry,
    discount: gtk::Entry,
    charged: gtk::Entry,
    lines: Vec<ReceiptLine>,
    splits: RefCell<Vec<SplitLine>>,
    split_view: gtk::Box,
    total: gtk::Label,
}

impl Draft {
    fn input(&self) -> ReceiptInput {
        let splits = self.splits.borrow();
        ReceiptInput {
            id: self.receipt_id,
            reference: self.reference.text().to_string(),
            shipping: self.shipping.text().to_string(),
            tax: self.tax.text().to_string(),
            discount: self.discount.text().to_string(),
            charged: self.charged.text().to_string(),
            lines: self
                .lines
                .iter()
                .filter(|line| line.selected.is_active())
                .map(|line| {
                    let paid = line.paid.text();
                    LineInput {
                        part_id: line.id,
                        paid: if paid == decimal(line.saved) {
                            String::new()
                        } else {
                            paid.to_string()
                        },
                    }
                })
                .collect(),
            shares: (!splits.is_empty()).then(|| {
                splits
                    .iter()
                    .map(|split| ShareInput {
                        build_id: split.build_id,
                        shipping: split.shipping.text().to_string(),
                        tax: split.tax.text().to_string(),
                        discount: split.discount.text().to_string(),
                    })
                    .collect()
            }),
        }
    }

    fn preview(&self, ui: &Workbench) -> Result<Vec<CostShare>> {
        store::preview_receipt(&ui.db.borrow(), &self.input())
    }

    fn update_total(&self, shares: &[CostShare]) {
        let amount: i128 = shares.iter().map(|share| i128::from(share.total)).sum();
        self.total
            .set_text(&format!("Receipt total {}", money(Some(amount))));
        for line in self.splits.borrow().iter() {
            if let Some(share) = shares.iter().find(|share| share.build_id == line.build_id) {
                line.total.set_text(&money(Some(share.total)));
            }
        }
    }

    fn clear_split(&self) {
        self.splits.borrow_mut().clear();
        clear(&self.split_view);
    }

    fn refresh_preview(&self, ui: &Workbench) {
        if let Ok(shares) = self.preview(ui) {
            self.update_total(&shares);
        } else {
            self.total.set_text("Receipt total —");
            for line in self.splits.borrow().iter() {
                line.total.set_text("—");
            }
        }
    }

    fn show_split(self: &Rc<Self>, ui: &Rc<Workbench>, shares: &[CostShare]) {
        self.clear_split();
        if shares.is_empty() {
            return;
        }
        let table = Table::new(&[
            ("Assigned to", false),
            ("Shipping", true),
            ("Tax", true),
            ("Discount", true),
            ("Total", true),
        ]);
        for share in shares {
            let input = |value| {
                let entry = gtk::Entry::new();
                entry.set_width_chars(8);
                entry.set_text(&decimal(Some(value)));
                let draft = Rc::downgrade(self);
                let ui = Rc::downgrade(ui);
                entry.connect_changed(move |_| {
                    if let (Some(draft), Some(ui)) = (draft.upgrade(), ui.upgrade()) {
                        draft.refresh_preview(&ui);
                    }
                });
                entry
            };
            let shipping = input(share.shipping);
            let tax = input(share.tax);
            let discount = input(share.discount);
            let total = right_label(&money(Some(share.total)));
            table.row(vec![
                label(&share.name).upcast(),
                shipping.clone().upcast(),
                tax.clone().upcast(),
                discount.clone().upcast(),
                total.clone().upcast(),
            ]);
            self.splits.borrow_mut().push(SplitLine {
                build_id: share.build_id,
                shipping,
                tax,
                discount,
                total,
            });
        }
        self.split_view.add(&table.finish(""));
        self.split_view.show_all();
    }

    fn connect(self: &Rc<Self>, ui: &Rc<Workbench>) {
        // Changing the order details replaces the old split with a fresh default.
        for field in [&self.shipping, &self.tax, &self.discount, &self.charged] {
            let draft = Rc::downgrade(self);
            let ui = Rc::downgrade(ui);
            let clears_split = *field != self.charged;
            field.connect_changed(move |_| {
                if let (Some(draft), Some(ui)) = (draft.upgrade(), ui.upgrade()) {
                    if clears_split {
                        draft.clear_split();
                    }
                    draft.refresh_preview(&ui);
                }
            });
        }
        for line in &self.lines {
            let draft = Rc::downgrade(self);
            let weak_ui = Rc::downgrade(ui);
            let display = line.display.clone();
            let paid = line.paid.clone();
            line.selected.connect_toggled(move |checkbox| {
                let selected = checkbox.is_active();
                display.set_visible(!selected);
                paid.set_visible(selected);
                if let (Some(draft), Some(ui)) = (draft.upgrade(), weak_ui.upgrade()) {
                    draft.clear_split();
                    draft.refresh_preview(&ui);
                }
            });

            let draft = Rc::downgrade(self);
            let ui = Rc::downgrade(ui);
            line.paid.connect_changed(move |_| {
                if let (Some(draft), Some(ui)) = (draft.upgrade(), ui.upgrade()) {
                    draft.clear_split();
                    draft.refresh_preview(&ui);
                }
            });
        }
    }
}

impl Workbench {
    pub(super) fn receipt_editor(self: &Rc<Self>, receipt: Option<&SavedReceipt>) {
        let editor = Editor::new(
            self,
            if receipt.is_some() {
                "Edit receipt"
            } else {
                "Record receipt"
            },
            "Save receipt",
            715,
        );
        let reference = field(
            &editor.body,
            "Supplier or order reference",
            receipt.map_or("", |r| &r.reference),
            "e.g. AliExpress order 123",
        );
        reference.set_max_length(140);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Find a part, variant, or build…"));
        editor.body.pack_start(&search, false, false, 0);
        let picker = vertical(8);
        let mut lines = Vec::new();
        let mut groups = Vec::new();
        let saved_shares;
        {
            let state = self.snapshot.borrow();
            let destinations = std::iter::once((None, "Inventory", true)).chain(
                state.builds.iter().map(|build| {
                    (
                        Some(build.id),
                        build.name.as_str(),
                        build.deleted_at.is_none(),
                    )
                }),
            );
            for (build_id, name, available) in destinations {
                let parts = state.parts.iter().filter(|part| {
                    part.build_id == build_id
                        && part.selected
                        && (receipt.is_some_and(|r| part.receipt_id == Some(r.id))
                            || (available && part.receipt_id.is_none()))
                });
                let group = vertical(5);
                let mut matches = Vec::new();
                for part in parts {
                    let row = horizontal(8);
                    let variant = if part.variant.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", part.variant)
                    };
                    let quantity = if part.quantity > 1 {
                        format!(" × {}", part.quantity)
                    } else {
                        String::new()
                    };
                    let selected =
                        gtk::CheckButton::with_label(&format!("{}{variant}{quantity}", part.name));
                    let active = receipt.is_some_and(|r| part.receipt_id == Some(r.id));
                    selected.set_active(active);
                    let display = right_label(&money(part.paid));
                    display.set_no_show_all(true);
                    display.set_visible(!active);
                    let paid = gtk::Entry::new();
                    paid.set_width_chars(12);
                    paid.set_text(&decimal(part.paid));
                    paid.set_placeholder_text(Some("Amount paid"));
                    paid.set_no_show_all(true);
                    paid.set_visible(active);
                    paid.set_tooltip_text(Some(&format!("Paid for {}", part.name)));
                    paid.set_activates_default(true);
                    row.pack_start(&selected, true, true, 0);
                    row.pack_end(&paid, false, false, 0);
                    row.pack_end(&display, false, false, 0);
                    group.add(&row);
                    matches.push((
                        format!("{name} {} {}", part.name, part.variant).to_lowercase(),
                        row,
                    ));
                    lines.push(ReceiptLine {
                        id: part.id,
                        saved: part.paid,
                        selected,
                        display,
                        paid,
                    });
                }
                if !matches.is_empty() {
                    let section = vertical(4);
                    section.add(&caption(name));
                    section.add(&group);
                    picker.pack_start(&section, false, false, 0);
                    groups.push((section, matches));
                }
            }
            saved_shares = receipt.map_or_else(Vec::new, |receipt| {
                state
                    .shares
                    .iter()
                    .filter(|share| share.receipt_id == receipt.id)
                    .map(|share| CostShare {
                        build_id: share.build_id,
                        name: if share.build_id == INVENTORY_GROUP_ID {
                            "Inventory".into()
                        } else {
                            state
                                .builds
                                .iter()
                                .find(|build| build.id == share.build_id)
                                .map_or_else(|| "Build".into(), |build| build.name.clone())
                        },
                        parts: 0,
                        shipping: share.shipping,
                        tax: share.tax,
                        discount: share.discount,
                        total: share.total,
                    })
                    .collect()
            });
        }
        let empty = muted("No matching parts");
        empty.set_no_show_all(true);
        picker.pack_start(&empty, false, false, 0);
        search.connect_changed(move |search| {
            let query = search.text().trim().to_lowercase();
            let mut any = false;
            for (section, rows) in &groups {
                let mut visible = false;
                for (terms, row) in rows {
                    let matches = query.split_whitespace().all(|word| terms.contains(word));
                    row.set_visible(matches);
                    visible |= matches;
                }
                section.set_visible(visible);
                any |= visible;
            }
            empty.set_visible(!any);
        });

        let list = scroll(&picker);
        list.set_min_content_height(120);
        list.set_max_content_height(275);
        list.set_propagate_natural_height(true);
        editor.body.pack_start(&frame(&list, 10), true, true, 0);

        let advanced = gtk::Expander::new(Some("Order adjustments and total check"));
        let fields = vertical(8);
        margins(&fields, 4);
        let adjustments = horizontal(8);
        let shipping = field(
            &adjustments,
            "Shipping",
            &decimal(receipt.map(|r| r.shipping)),
            "0.00",
        );
        let tax = field(
            &adjustments,
            "Tax",
            &decimal(receipt.map(|r| r.tax)),
            "0.00",
        );
        let discount = field(
            &adjustments,
            "Discount",
            &decimal(receipt.map(|r| r.discount)),
            "0.00",
        );
        fields.add(&adjustments);
        let charged = field(&fields, "Check against charged amount", "", "Optional");
        hint(
            &fields,
            "Enter order charges here if they aren’t already recorded on a build or part.",
        );
        let review = gtk::Button::with_label("Review split");
        review.set_halign(Align::Start);
        fields.add(&review);
        let split_view = vertical(0);
        let split_scroll = scroll(&split_view);
        split_scroll.set_propagate_natural_height(true);
        split_scroll.set_max_content_height(150);
        fields.add(&split_scroll);
        advanced.add(&fields);
        editor.body.pack_start(&advanced, false, false, 0);
        let total = heading("Receipt total —", 15);
        editor.body.pack_start(&total, false, false, 0);
        reference.grab_focus();
        if receipt.is_some() {
            editor.action("Remove receipt", ResponseType::Reject, true);
        }
        let draft = Rc::new(Draft {
            receipt_id: receipt.map(|r| r.id),
            reference,
            shipping,
            tax,
            discount,
            charged,
            lines,
            splits: RefCell::new(Vec::new()),
            split_view,
            total,
        });
        draft.show_split(self, &saved_shares);
        draft.connect(self);
        draft.refresh_preview(self);
        let dialog = editor.dialog.downgrade();
        review.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.response(ResponseType::Other(1));
            }
        });

        if let Some(message) = editor.run(|response| match response {
            ResponseType::Reject => {
                let Some(receipt) = receipt else { return Ok(None) };
                if !self.confirm("Remove receipt?",
                    "This receipt will move to Trash for 7 days. Order adjustments will be removed. Part prices will stay on their builds.",
                    "Remove receipt") { return Ok(None) }
                self.execute(Command::DeleteReceipt { id: receipt.id })?;
                Ok(Some("Receipt moved to Trash"))
            }
            ResponseType::Other(1) => {
                let shares = draft.preview(self)?;
                draft.show_split(self, &shares);
                draft.update_total(&shares);
                Ok(None)
            }
            _ => {
                self.execute(Command::SaveReceipt { receipt: draft.input() })?;
                Ok(Some("Receipt saved"))
            }
        }) { self.update(self.page.get(), message); }
    }
}
