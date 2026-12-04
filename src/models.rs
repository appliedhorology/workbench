use serde::Serialize;

pub(crate) const INVENTORY_GROUP_ID: i64 = 0;

#[derive(Default, Serialize)]
pub struct Snapshot {
    pub builds: Vec<Build>,
    pub parts: Vec<Part>,
    pub receipts: Vec<SavedReceipt>,
    pub shares: Vec<ReceiptShare>,
    pub trash: Vec<TrashItem>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub enum TrashKind {
    Build,
    Part,
    Receipt,
}

#[derive(Serialize)]
pub struct TrashItem {
    pub kind: TrashKind,
    pub id: i64,
    pub name: String,
    pub auto_delete_at: i64,
}

#[derive(Clone, Serialize)]
pub struct Build {
    pub id: i64,
    pub name: String,
    pub total_paid: Option<u64>,
    pub extra_shipping: Option<u64>,
    pub extra_tax: Option<u64>,
    pub deleted_at: Option<String>,
    pub auto_delete_at: Option<i64>,
}

#[derive(Clone, Serialize)]
pub struct Part {
    pub id: i64,
    pub build_id: Option<i64>,
    pub name: String,
    pub variant: String,
    pub link: String,
    pub slot: String,
    pub quantity: u32,
    pub estimate: Option<u64>,
    pub selected: bool,
    pub receipt_id: Option<i64>,
    pub paid: Option<u64>,
    pub shipping_paid: Option<u64>,
    pub tax_paid: Option<u64>,
    pub price_adjustment: Option<i64>,
    pub inventory_receipt_adjustment: i64,
}

impl Part {
    pub fn total(&self) -> Option<i128> {
        let amounts = [
            self.paid.map(i128::from),
            self.shipping_paid.map(i128::from),
            self.tax_paid.map(i128::from),
            self.price_adjustment.map(i128::from),
        ];
        amounts.iter().any(Option::is_some).then(|| {
            amounts.into_iter().flatten().sum::<i128>()
                + i128::from(self.inventory_receipt_adjustment)
        })
    }

    pub fn details(&self) -> String {
        let mut details = Vec::new();
        if !self.variant.is_empty() {
            details.push(self.variant.clone());
        }
        if self.quantity > 1 {
            details.push(format!("Qty {}", self.quantity));
        }
        if !self.selected {
            details.push("Alternative".into());
        }
        if !self.slot.is_empty() {
            details.push(self.slot.clone());
        }
        details.join(" · ")
    }
}

#[derive(Clone, Serialize)]
pub struct SavedReceipt {
    pub id: i64,
    pub reference: String,
    pub charged: u64,
    pub shipping: u64,
    pub tax: u64,
    pub discount: u64,
    pub date: String,
}

#[derive(Clone, Serialize)]
pub struct ReceiptShare {
    pub receipt_id: i64,
    pub build_id: i64,
    pub shipping: u64,
    pub tax: u64,
    pub discount: u64,
    pub total: u64,
}

#[derive(Default)]
pub struct Cost {
    pub parts: i128,
    pub shipping: i128,
    pub tax: i128,
    pub discounts: i128,
    pub adjustments: i128,
    pub itemized: Option<i128>,
    pub total: Option<i128>,
}

pub fn cost(build: Option<&Build>, parts: &[Part], shares: &[ReceiptShare]) -> Cost {
    let extra_shipping = build.and_then(|b| b.extra_shipping);
    let extra_tax = build.and_then(|b| b.extra_tax);
    let mut has_cost = extra_shipping.is_some() || extra_tax.is_some();
    let mut result = Cost {
        shipping: extra_shipping.unwrap_or_default().into(),
        tax: extra_tax.unwrap_or_default().into(),
        ..Cost::default()
    };
    for part in parts.iter().filter(|part| part.selected) {
        has_cost |= part.total().is_some();
        result.parts += i128::from(part.paid.unwrap_or_default());
        result.shipping += i128::from(part.shipping_paid.unwrap_or_default());
        result.tax += i128::from(part.tax_paid.unwrap_or_default());
        result.adjustments += i128::from(part.price_adjustment.unwrap_or_default());
    }
    for share in shares {
        result.shipping += i128::from(share.shipping);
        result.tax += i128::from(share.tax);
        result.discounts += i128::from(share.discount);
    }
    result.itemized = has_cost.then(|| {
        result.parts + result.shipping + result.tax + result.adjustments - result.discounts
    });
    result.total = build
        .and_then(|b| b.total_paid)
        .map(i128::from)
        .or(result.itemized);
    result
}

pub fn decimal(amount: Option<impl Into<i128>>) -> String {
    let Some(amount) = amount.map(Into::into) else {
        return String::new();
    };
    let cents = amount.unsigned_abs();
    let sign = if amount < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", cents / 100, cents % 100)
}

pub fn money(amount: Option<impl Into<i128>>) -> String {
    let Some(amount) = amount.map(Into::into) else {
        return "—".into();
    };
    let cents = amount.unsigned_abs();
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (index, ch) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let sign = if amount < 0 { "−" } else { "" };
    format!("{sign}${grouped}.{:02}", cents % 100)
}
