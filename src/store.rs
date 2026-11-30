use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use workbench_costing::{Adjustments, Receipt};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_CENTS: u64 = 999_999_999;

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut db)?;
    Ok(db)
}

pub(crate) fn migrate(db: &mut Connection) -> Result<()> {
    // Replacing the parts table must preserve receipt lines that reference it.
    let enforce_keys: bool = db.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    db.pragma_update(None, "foreign_keys", false)?;
    let result = migrate_tables(db);
    db.pragma_update(None, "foreign_keys", enforce_keys)?;
    result
}

fn migrate_tables(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version = tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
    match version {
        0 => tx.execute_batch(
            "CREATE TABLE builds (
                id INTEGER PRIMARY KEY, name TEXT NOT NULL
            ) STRICT;
            CREATE TABLE parts (
                id INTEGER PRIMARY KEY, build_id INTEGER NOT NULL REFERENCES builds(id),
                name TEXT NOT NULL, variant TEXT NOT NULL, link TEXT NOT NULL,
                slot TEXT NOT NULL COLLATE NOCASE, quantity INTEGER NOT NULL CHECK(quantity > 0),
                estimate INTEGER CHECK(estimate >= 0),
                selected INTEGER NOT NULL CHECK(selected IN (0, 1))
            ) STRICT;
            CREATE UNIQUE INDEX selected_slot ON parts(build_id, slot) WHERE selected AND slot <> '';
            CREATE TABLE receipts (
                id INTEGER PRIMARY KEY, reference TEXT NOT NULL,
                recorded_at TEXT NOT NULL DEFAULT (datetime('now')),
                charged INTEGER NOT NULL CHECK(charged >= 0),
                shipping INTEGER NOT NULL CHECK(shipping >= 0),
                tax INTEGER NOT NULL CHECK(tax >= 0),
                discount INTEGER NOT NULL CHECK(discount >= 0)
            ) STRICT;
            CREATE TABLE receipt_lines (
                part_id INTEGER PRIMARY KEY REFERENCES parts(id),
                receipt_id INTEGER NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
                paid INTEGER NOT NULL CHECK(paid >= 0)
            ) STRICT;
            CREATE INDEX receipt_lines_by_receipt ON receipt_lines(receipt_id);
            CREATE TABLE receipt_shares (
                receipt_id INTEGER NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
                build_id INTEGER NOT NULL REFERENCES builds(id),
                shipping INTEGER NOT NULL CHECK(shipping >= 0),
                tax INTEGER NOT NULL CHECK(tax >= 0),
                discount INTEGER NOT NULL CHECK(discount >= 0),
                total INTEGER NOT NULL CHECK(total >= 0),
                PRIMARY KEY(receipt_id, build_id)
            ) STRICT;
            PRAGMA user_version = 1;",
        )?,
        1..=8 => {}
        _ => return Err("This database needs a newer version of Workbench.".into()),
    }
    if version < 2 {
        tx.execute_batch(
            "ALTER TABLE builds ADD COLUMN total_paid INTEGER CHECK(total_paid >= 0);
             ALTER TABLE parts ADD COLUMN paid_direct INTEGER CHECK(paid_direct IS NULL OR (paid_direct >= 0 AND selected));
             PRAGMA user_version = 2;",
        )?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE builds ADD COLUMN extra_shipping INTEGER CHECK(extra_shipping >= 0);
             ALTER TABLE builds ADD COLUMN extra_tax INTEGER CHECK(extra_tax >= 0);
             PRAGMA user_version = 3;",
        )?;
    }
    if version < 4 {
        tx.execute_batch(
            "CREATE TABLE listing_prices (
                id INTEGER PRIMARY KEY,
                link TEXT NOT NULL CHECK(link <> ''), variant TEXT NOT NULL,
                price INTEGER NOT NULL CHECK(price BETWEEN 0 AND 999999999),
                observed_at TEXT NOT NULL DEFAULT (datetime('now'))
            ) STRICT;
            CREATE INDEX listing_prices_lookup ON listing_prices(link,variant,id DESC);
            PRAGMA user_version = 4;",
        )?;
    }
    if version < 5 {
        tx.execute_batch(
            "ALTER TABLE parts ADD COLUMN shipping_paid INTEGER CHECK(shipping_paid IS NULL OR (shipping_paid >= 0 AND selected));
             ALTER TABLE parts ADD COLUMN tax_paid INTEGER CHECK(tax_paid IS NULL OR (tax_paid >= 0 AND selected));
             PRAGMA user_version = 5;",
        )?;
    }
    if version < 6 {
        tx.execute_batch(
            "ALTER TABLE parts ADD COLUMN price_adjustment INTEGER
                CHECK(price_adjustment IS NULL OR (price_adjustment BETWEEN -999999999 AND 999999999 AND selected));
             PRAGMA user_version = 6;",
        )?;
    }
    if version < 7 {
        tx.execute_batch(
            "CREATE TABLE parts_new (
                id INTEGER PRIMARY KEY, build_id INTEGER REFERENCES builds(id),
                name TEXT NOT NULL, variant TEXT NOT NULL, link TEXT NOT NULL,
                slot TEXT NOT NULL COLLATE NOCASE, quantity INTEGER NOT NULL CHECK(quantity > 0),
                estimate INTEGER CHECK(estimate >= 0),
                selected INTEGER NOT NULL CHECK(selected IN (0, 1)),
                paid_direct INTEGER CHECK(paid_direct IS NULL OR (paid_direct >= 0 AND selected)),
                shipping_paid INTEGER CHECK(shipping_paid IS NULL OR (shipping_paid >= 0 AND selected)),
                tax_paid INTEGER CHECK(tax_paid IS NULL OR (tax_paid >= 0 AND selected)),
                price_adjustment INTEGER CHECK(price_adjustment IS NULL OR (price_adjustment BETWEEN -999999999 AND 999999999 AND selected)),
                CHECK(build_id IS NOT NULL OR (selected AND slot = ''))
            ) STRICT;
            INSERT INTO parts_new (id,build_id,name,variant,link,slot,quantity,estimate,selected,
                                   paid_direct,shipping_paid,tax_paid,price_adjustment)
                SELECT id,build_id,name,variant,link,slot,quantity,estimate,selected,
                       paid_direct,shipping_paid,tax_paid,price_adjustment FROM parts;
            DROP TABLE parts;
            ALTER TABLE parts_new RENAME TO parts;
            CREATE UNIQUE INDEX selected_slot ON parts(build_id, slot) WHERE selected AND slot <> '';
            PRAGMA user_version = 7;",
        )?;
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err("The database has broken record links and could not be upgraded.".into());
        }
    }
    if version < 8 {
        tx.execute_batch(
            "ALTER TABLE builds ADD COLUMN deleted_at TEXT;
             PRAGMA user_version = 8;",
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn money(input: &str) -> Result<u64> {
    let invalid = "Enter a USD amount from 0 to 9,999,999.99 using up to two decimal places.";
    let (whole, fraction) = input.trim().split_once('.').unwrap_or((input.trim(), ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || fraction.len() > 2
    {
        return Err(invalid.into());
    }
    let dollars = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().map_err(|_| invalid)?
    };
    let cents = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<u64>()? * 10,
        _ => fraction.parse::<u64>()?,
    };
    dollars
        .checked_mul(100)
        .and_then(|d| d.checked_add(cents))
        .filter(|&amount| amount <= MAX_CENTS)
        .ok_or_else(|| invalid.into())
}

fn optional_money(input: &str) -> Result<Option<u64>> {
    (!input.trim().is_empty()).then(|| money(input)).transpose()
}

fn optional_adjustment(input: &str) -> Result<Option<i64>> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let (sign, amount) = match input.strip_prefix('-').or_else(|| input.strip_prefix('−')) {
        Some(amount) => (-1, amount),
        None => (1, input.strip_prefix('+').unwrap_or(input)),
    };
    let cents = money(amount).map_err(|_| "Enter a price adjustment in USD with up to two decimal places. Use a minus sign for discounts.")?;
    Ok(Some(sign * i64::try_from(cents)?))
}

fn description(value: &str, label: &str, max: usize, required: bool) -> Result<String> {
    let value = value.trim();
    if (required && value.is_empty())
        || value.chars().count() > max
        || value.chars().any(char::is_control)
    {
        return Err(format!("Enter a valid {label} using up to {max} characters.").into());
    }
    Ok(value.to_owned())
}

pub fn listing_url(value: &str) -> Result<url::Url> {
    let url =
        url::Url::parse(value.trim()).map_err(|_| "Enter a complete http or https listing URL.")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Enter a complete http or https listing URL without credentials.".into());
    }
    Ok(url)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Load,
    SaveBuild {
        id: Option<i64>,
        name: String,
        total: Option<String>,
    },
    DuplicateBuild {
        id: i64,
        name: String,
    },
    DeleteBuild {
        id: i64,
    },
    RestoreBuild {
        id: i64,
    },
    SetBuildCosts {
        id: i64,
        total: String,
        shipping: String,
        tax: String,
    },
    SavePart {
        part: PartInput,
    },
    AssignPart {
        id: i64,
        build_id: i64,
    },
    SetPartCharges {
        id: i64,
        shipping_paid: String,
        tax_paid: String,
        #[serde(default)]
        price_adjustment: String,
    },
    DeletePart {
        id: i64,
    },
    ListingPrices {
        part_id: i64,
    },
    LogListingPrice {
        part_id: i64,
        price: String,
    },
    PreviewReceipt {
        receipt: ReceiptInput,
    },
    SaveReceipt {
        receipt: ReceiptInput,
    },
    DeleteReceipt {
        id: i64,
    },
    OpenLink {
        link: String,
    },
    Backup,
    Restore,
}

#[derive(Deserialize)]
pub struct PartInput {
    id: Option<i64>,
    build_id: Option<i64>,
    name: String,
    variant: String,
    link: String,
    slot: String,
    quantity: u32,
    estimate: String,
    #[serde(default)]
    paid: String,
    #[serde(default)]
    shipping_paid: String,
    #[serde(default)]
    tax_paid: String,
    #[serde(default)]
    price_adjustment: String,
    selected: bool,
}

#[derive(Deserialize)]
pub struct ReceiptInput {
    id: Option<i64>,
    reference: String,
    #[serde(default)]
    charged: String,
    #[serde(default)]
    shipping: String,
    #[serde(default)]
    tax: String,
    #[serde(default)]
    discount: String,
    lines: Vec<LineInput>,
    shares: Option<Vec<ShareInput>>,
}

#[derive(Deserialize)]
struct LineInput {
    part_id: i64,
    #[serde(default)]
    paid: String,
}

#[derive(Deserialize)]
struct ShareInput {
    build_id: i64,
    shipping: String,
    tax: String,
    discount: String,
}

#[derive(Serialize)]
struct CostShare {
    build_id: i64,
    name: String,
    parts: u64,
    shipping: u64,
    tax: u64,
    discount: u64,
    total: u64,
}

pub fn execute(db: &mut Connection, command: Command) -> Result<Value> {
    match command {
        Command::Load => snapshot(db),
        Command::SaveBuild { id, name, total } => {
            let name = description(&name, "build name", 100, true)?;
            if let Some(id) = id {
                if db.execute(
                    "UPDATE builds SET name=?1 WHERE id=?2 AND deleted_at IS NULL",
                    params![name, id],
                )? != 1
                {
                    return Err("That build could not be found.".into());
                }
                Ok(json!(id))
            } else {
                let total = optional_money(total.as_deref().unwrap_or_default())?;
                db.execute(
                    "INSERT INTO builds (name,total_paid) VALUES (?1,?2)",
                    params![name, total],
                )?;
                Ok(json!(db.last_insert_rowid()))
            }
        }
        Command::SetBuildCosts {
            id,
            total,
            shipping,
            tax,
        } => {
            let total = optional_money(&total).map_err(|error| format!("All-in total. {error}"))?;
            let shipping =
                optional_money(&shipping).map_err(|error| format!("Extra shipping. {error}"))?;
            let tax = optional_money(&tax).map_err(|error| format!("Extra tax. {error}"))?;
            if db.execute(
                "UPDATE builds SET total_paid=?1,extra_shipping=?2,extra_tax=?3 WHERE id=?4 AND deleted_at IS NULL",
                params![total, shipping, tax, id],
            )? != 1
            {
                return Err("That build could not be found.".into());
            }
            Ok(Value::Null)
        }
        Command::DuplicateBuild { id, name } => duplicate_build(db, id, &name),
        Command::DeleteBuild { id } => {
            if db.execute(
                "UPDATE builds SET deleted_at=datetime('now') WHERE id=?1 AND deleted_at IS NULL",
                [id],
            )? != 1
            {
                return Err("That build could not be found.".into());
            }
            Ok(Value::Null)
        }
        Command::RestoreBuild { id } => {
            if db.execute(
                "UPDATE builds SET deleted_at=NULL WHERE id=?1 AND deleted_at IS NOT NULL",
                [id],
            )? != 1
            {
                return Err("That build could not be found in Trash.".into());
            }
            Ok(Value::Null)
        }
        Command::SavePart { part } => save_part(db, part),
        Command::AssignPart { id, build_id } => {
            if db.execute(
                "UPDATE parts SET build_id=?1 WHERE id=?2 AND build_id IS NULL
                 AND EXISTS (SELECT 1 FROM builds WHERE id=?1 AND deleted_at IS NULL)",
                params![build_id, id],
            )? != 1
            {
                return Err("The part is already assigned or the build could not be found.".into());
            }
            Ok(Value::Null)
        }
        Command::SetPartCharges {
            id,
            shipping_paid,
            tax_paid,
            price_adjustment,
        } => {
            let (shipping, tax) = part_charges(&shipping_paid, &tax_paid)?;
            let adjustment = optional_adjustment(&price_adjustment)?;
            if db.execute(
                "UPDATE parts SET shipping_paid=?1,tax_paid=?2,price_adjustment=?3 WHERE id=?4 AND selected
                 AND NOT EXISTS (SELECT 1 FROM builds WHERE id=parts.build_id AND deleted_at IS NOT NULL)",
                params![shipping, tax, adjustment, id],
            )? != 1
            {
                return Err("Select a part in the build before adding charges.".into());
            }
            Ok(Value::Null)
        }
        Command::ListingPrices { part_id } => {
            let (link, variant) = part_listing(db, part_id)?;
            let mut query = db.prepare(
                "SELECT price, observed_at FROM listing_prices WHERE link=?1 AND variant=?2 ORDER BY id DESC",
            )?;
            let rows = query.query_map(params![link, variant], |row| {
                Ok(json!({"price": row.get::<_,u64>(0)?, "observed_at": row.get::<_,String>(1)?}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(rows))
        }
        Command::LogListingPrice { part_id, price } => {
            let (link, variant) = part_listing(db, part_id)?;
            db.execute(
                "INSERT INTO listing_prices (link,variant,price) VALUES (?1,?2,?3)",
                params![link, variant, money(&price)?],
            )?;
            Ok(Value::Null)
        }
        Command::DeletePart { id } => {
            if db.execute("DELETE FROM parts WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM receipt_lines WHERE part_id=?1)
                           AND NOT EXISTS (SELECT 1 FROM builds WHERE id=parts.build_id AND deleted_at IS NOT NULL)", [id])? != 1 {
                return Err("Restore the build or remove the part from its receipt before deleting the part.".into());
            }
            Ok(Value::Null)
        }
        Command::PreviewReceipt { receipt } => Ok(json!(receipt_costs(db, &receipt)?.shares)),
        Command::SaveReceipt { receipt } => save_receipt(db, receipt),
        Command::DeleteReceipt { id } => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            detach_receipt_lines(&tx, id)?;
            if tx.execute("DELETE FROM receipts WHERE id=?1", [id])? != 1 {
                return Err("That receipt could not be found.".into());
            }
            tx.commit()?;
            Ok(Value::Null)
        }
        Command::Backup | Command::Restore | Command::OpenLink { .. } => {
            Err("This command requires the desktop window.".into())
        }
    }
}

fn duplicate_build(db: &mut Connection, id: i64, name: &str) -> Result<Value> {
    let name = description(name, "build name", 100, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "INSERT INTO builds (name) SELECT ?1 FROM builds WHERE id=?2 AND deleted_at IS NULL",
        params![name, id],
    )? != 1
    {
        return Err("That build could not be found.".into());
    }
    let new_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO parts (build_id,name,variant,link,slot,quantity,estimate,selected)
         SELECT ?1,name,variant,link,slot,quantity,estimate,selected FROM parts WHERE build_id=?2 ORDER BY id",
        params![new_id, id],
    )?;
    tx.commit()?;
    Ok(json!(new_id))
}

fn part_listing(db: &Connection, id: i64) -> Result<(String, String)> {
    let (link, variant) = db
        .query_row(
            "SELECT link,variant FROM parts WHERE id=?1 AND link<>''",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
        .ok_or("Add a listing link to this part first.")?;
    Ok((listing_url(&link)?.to_string(), variant))
}

fn part_charges(shipping: &str, tax: &str) -> Result<(Option<u64>, Option<u64>)> {
    let shipping = optional_money(shipping).map_err(|error| format!("Part shipping. {error}"))?;
    let tax = optional_money(tax).map_err(|error| format!("Part tax. {error}"))?;
    Ok((shipping, tax))
}

fn save_part(db: &mut Connection, part: PartInput) -> Result<Value> {
    let name = description(&part.name, "part name", 140, true)?;
    let variant = description(&part.variant, "variant", 150, false)?;
    let slot = description(&part.slot, "option group", 60, false)?;
    if part.build_id.is_none() && (!part.selected || !slot.is_empty()) {
        return Err("Assign the part to a build before making it an alternative.".into());
    }
    let link = description(&part.link, "listing link", 3000, false)?;
    if !link.is_empty() {
        listing_url(&link)?;
    }
    if !(1..=999).contains(&part.quantity) {
        return Err("Enter a whole quantity between 1 and 999.".into());
    }
    let estimate = optional_money(&part.estimate)?;
    let paid = optional_money(&part.paid)?;
    let (shipping, tax) = part_charges(&part.shipping_paid, &part.tax_paid)?;
    let adjustment = optional_adjustment(&part.price_adjustment)?;
    let has_cost = paid.is_some() || shipping.is_some() || tax.is_some() || adjustment.is_some();
    if !part.selected && has_cost {
        return Err("Include the part in the build or clear its recorded costs.".into());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(build_id) = part.build_id
        && !tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM builds WHERE id=?1 AND deleted_at IS NULL)",
            [build_id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err("That build could not be found.".into());
    }
    if let Some(id) = part.id {
        let locked: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM receipt_lines WHERE part_id=?1)",
            [id],
            |row| row.get(0),
        )?;
        if locked {
            return Err(
                "This part is recorded on a receipt. Remove it from the receipt before editing it."
                    .into(),
            );
        }
    }
    if part.selected && !slot.is_empty() {
        let purchased_option: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM parts p LEFT JOIN receipt_lines l ON p.id=l.part_id
                            WHERE p.build_id=?1 AND p.slot=?2 AND p.selected AND p.id<>?3
                              AND (p.paid_direct IS NOT NULL OR l.part_id IS NOT NULL
                                   OR p.shipping_paid IS NOT NULL OR p.tax_paid IS NOT NULL
                                   OR p.price_adjustment IS NOT NULL))",
            params![part.build_id, slot, part.id.unwrap_or(0)],
            |row| row.get(0),
        )?;
        if purchased_option {
            return Err("The selected option has a recorded cost. Correct that purchase before switching options.".into());
        }
        tx.execute(
            "UPDATE parts SET selected=0 WHERE build_id=?1 AND slot=?2 AND selected AND id<>?3",
            params![part.build_id, slot, part.id.unwrap_or(0)],
        )?;
    }
    let id = if let Some(id) = part.id {
        if tx.execute(
            "UPDATE parts SET name=?1, variant=?2, link=?3, slot=?4, quantity=?5, estimate=?6,
                              selected=?7, paid_direct=?8, shipping_paid=?9, tax_paid=?10, price_adjustment=?11
             WHERE id=?12 AND build_id IS ?13",
            params![
                name,
                variant,
                link,
                slot,
                part.quantity,
                estimate,
                part.selected,
                paid,
                shipping,
                tax,
                adjustment,
                id,
                part.build_id
            ],
        )? != 1
        {
            return Err("That part could not be found in this list.".into());
        }
        id
    } else {
        tx.execute(
            "INSERT INTO parts (build_id,name,variant,link,slot,quantity,estimate,selected,
                                paid_direct,shipping_paid,tax_paid,price_adjustment)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                part.build_id,
                name,
                variant,
                link,
                slot,
                part.quantity,
                estimate,
                part.selected,
                paid,
                shipping,
                tax,
                adjustment
            ],
        )?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(json!(id))
}

struct ReceiptCosts {
    receipt: Receipt,
    lines: Vec<(i64, u64)>,
    shares: Vec<CostShare>,
}

fn receipt_costs(db: &Connection, input: &ReceiptInput) -> Result<ReceiptCosts> {
    use std::collections::{BTreeMap, HashSet};
    if input.lines.is_empty() {
        return Err("Select at least one part from the order.".into());
    }
    let adjustments = Adjustments {
        shipping: optional_money(&input.shipping)?.unwrap_or_default(),
        tax: optional_money(&input.tax)?.unwrap_or_default(),
        discount: optional_money(&input.discount)?.unwrap_or_default(),
    };
    let mut lines = Vec::with_capacity(input.lines.len());
    let mut by_build = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut query = db.prepare(
        "SELECT b.id, b.name, l.receipt_id, p.name, COALESCE(l.paid,p.paid_direct)
         FROM parts p JOIN builds b ON p.build_id=b.id
         LEFT JOIN receipt_lines l ON l.part_id=p.id WHERE p.id=?1 AND p.selected
           AND (b.deleted_at IS NULL OR l.receipt_id=?2)",
    )?;
    for line in &input.lines {
        if !seen.insert(line.part_id) {
            return Err("Enter each part only once on a receipt.".into());
        }
        let row = query
            .query_row(params![line.part_id, input.id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<u64>>(4)?,
                ))
            })
            .optional()?;
        let (id, name, existing, part_name, saved_paid) =
            row.ok_or("Only selected build parts can be recorded on a receipt.")?;
        if existing.is_some() && existing != input.id {
            return Err("A selected part is already recorded on another receipt.".into());
        }
        let paid = optional_money(&line.paid)?
            .or(saved_paid)
            .ok_or_else(|| format!("Enter the amount paid for {part_name}."))?;
        lines.push((line.part_id, paid));
        let (_, subtotal) = by_build.entry(id).or_insert((name, 0_u64));
        *subtotal = subtotal
            .checked_add(paid)
            .ok_or("Order subtotal is too large.")?;
    }
    let subtotals: Vec<_> = by_build.values().map(|entry| entry.1).collect();
    let gross = subtotals.iter().copied().map(u128::from).sum::<u128>()
        + u128::from(adjustments.shipping)
        + u128::from(adjustments.tax);
    let calculated = gross
        .checked_sub(u128::from(adjustments.discount))
        .ok_or("The discount exceeds the order total.")?;
    let calculated = u64::try_from(calculated).map_err(|_| "Order total is too large.")?;
    let receipt = Receipt {
        charged: optional_money(&input.charged)?.unwrap_or(calculated),
        adjustments,
    };
    let costs = if let Some(shares) = &input.shares {
        let by_id: BTreeMap<_, _> = shares.iter().map(|share| (share.build_id, share)).collect();
        if by_id.len() != shares.len() || by_id.len() != by_build.len() {
            return Err("Enter one set of adjustments for every build on the receipt.".into());
        }
        let shares = by_build
            .keys()
            .map(|id| {
                let share = by_id.get(id).ok_or("A build is missing from the split.")?;
                Ok(Adjustments {
                    shipping: money(&share.shipping)?,
                    tax: money(&share.tax)?,
                    discount: money(&share.discount)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        receipt.split_manually(&subtotals, &shares)
    } else {
        receipt.split(&subtotals)
    }
    .map_err(|error| match error {
        workbench_costing::CostError::ReceiptMismatch {
            charged,
            calculated,
        } => format!(
            "The entered amounts total {}. The final charge is {}.",
            usd(calculated),
            usd(charged.into())
        ),
        _ => error.to_string(),
    })?;
    Ok(ReceiptCosts {
        receipt,
        lines,
        shares: by_build
            .into_iter()
            .zip(costs)
            .map(|((build_id, (name, _)), cost)| CostShare {
                build_id,
                name,
                parts: cost.parts,
                shipping: cost.adjustments.shipping,
                tax: cost.adjustments.tax,
                discount: cost.adjustments.discount,
                total: cost.total,
            })
            .collect(),
    })
}

fn usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn detach_receipt_lines(db: &Connection, receipt_id: i64) -> Result<()> {
    db.execute(
        "UPDATE parts SET paid_direct = (
            SELECT paid FROM receipt_lines WHERE receipt_id=?1 AND part_id=parts.id
         ) WHERE id IN (SELECT part_id FROM receipt_lines WHERE receipt_id=?1)",
        [receipt_id],
    )?;
    Ok(())
}

fn save_receipt(db: &mut Connection, input: ReceiptInput) -> Result<Value> {
    let reference = description(&input.reference, "receipt reference", 140, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ReceiptCosts {
        receipt,
        lines,
        shares,
    } = receipt_costs(&tx, &input)?;
    let adjustments = receipt.adjustments;
    let id = if let Some(id) = input.id {
        if tx.execute(
            "UPDATE receipts SET reference=?1,charged=?2,shipping=?3,tax=?4,discount=?5 WHERE id=?6",
            params![reference, receipt.charged, adjustments.shipping, adjustments.tax, adjustments.discount, id],
        )? != 1 {
            return Err("That receipt could not be found.".into());
        }
        detach_receipt_lines(&tx, id)?;
        tx.execute("DELETE FROM receipt_lines WHERE receipt_id=?1", [id])?;
        tx.execute("DELETE FROM receipt_shares WHERE receipt_id=?1", [id])?;
        id
    } else {
        tx.execute(
            "INSERT INTO receipts (reference,charged,shipping,tax,discount) VALUES (?1,?2,?3,?4,?5)",
            params![reference, receipt.charged, adjustments.shipping, adjustments.tax, adjustments.discount],
        )?;
        tx.last_insert_rowid()
    };
    for (part_id, paid) in lines {
        // The receipt now owns this cost. Clear the standalone entry in the same transaction.
        tx.execute("UPDATE parts SET paid_direct=NULL WHERE id=?1", [part_id])?;
        tx.execute(
            "INSERT INTO receipt_lines (part_id,receipt_id,paid) VALUES (?1,?2,?3)",
            params![part_id, id, paid],
        )?;
    }
    for share in shares {
        tx.execute("INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, share.build_id, share.shipping, share.tax, share.discount, share.total])?;
    }
    tx.commit()?;
    Ok(json!(id))
}

fn snapshot(db: &Connection) -> Result<Value> {
    let read = |query: &str,
                map: fn(&rusqlite::Row<'_>) -> rusqlite::Result<Value>|
     -> Result<Vec<Value>> {
        let mut statement = db.prepare(query)?;
        Ok(statement
            .query_map([], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    };
    Ok(json!({
        "builds": read("SELECT id,name,total_paid,extra_shipping,extra_tax,deleted_at FROM builds ORDER BY id DESC", |r| Ok(json!({
            "id":r.get::<_,i64>(0)?, "name":r.get::<_,String>(1)?, "total_paid":r.get::<_,Option<u64>>(2)?,
            "extra_shipping":r.get::<_,Option<u64>>(3)?, "extra_tax":r.get::<_,Option<u64>>(4)?,
            "deleted_at":r.get::<_,Option<String>>(5)?
        })))?,
        "parts": read("SELECT p.id,p.build_id,p.name,p.variant,p.link,p.slot,p.quantity,p.estimate,
                              p.selected,l.receipt_id,COALESCE(l.paid,p.paid_direct),p.shipping_paid,p.tax_paid,p.price_adjustment
                       FROM parts p LEFT JOIN receipt_lines l ON p.id=l.part_id
                       ORDER BY p.selected DESC,p.id", |r| Ok(json!({
            "id":r.get::<_,i64>(0)?, "build_id":r.get::<_,Option<i64>>(1)?, "name":r.get::<_,String>(2)?,
            "variant":r.get::<_,String>(3)?, "link":r.get::<_,String>(4)?, "slot":r.get::<_,String>(5)?,
            "quantity":r.get::<_,u32>(6)?, "estimate":r.get::<_,Option<u64>>(7)?,
            "selected":r.get::<_,bool>(8)?, "receipt_id":r.get::<_,Option<i64>>(9)?, "paid":r.get::<_,Option<u64>>(10)?,
            "shipping_paid":r.get::<_,Option<u64>>(11)?, "tax_paid":r.get::<_,Option<u64>>(12)?,
            "price_adjustment":r.get::<_,Option<i64>>(13)?
        })))?,
        "receipts": read("SELECT id,reference,charged,shipping,tax,discount,recorded_at FROM receipts ORDER BY id DESC", |r| Ok(json!({
            "id":r.get::<_,i64>(0)?, "reference":r.get::<_,String>(1)?, "charged":r.get::<_,u64>(2)?,
            "shipping":r.get::<_,u64>(3)?, "tax":r.get::<_,u64>(4)?,
            "discount":r.get::<_,u64>(5)?, "date":r.get::<_,String>(6)?
        })))?,
        "shares": read("SELECT receipt_id,build_id,shipping,tax,discount,total FROM receipt_shares", |r| Ok(json!({
            "receipt_id":r.get::<_,i64>(0)?, "build_id":r.get::<_,i64>(1)?, "shipping":r.get::<_,u64>(2)?,
            "tax":r.get::<_,u64>(3)?, "discount":r.get::<_,u64>(4)?, "total":r.get::<_,u64>(5)?
        })))?
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(db: &mut Connection, value: Value) -> Result<Value> {
        execute(db, serde_json::from_value(value)?)
    }

    fn part(db: &mut Connection, build_id: i64, name: &str, group: &str) -> i64 {
        run(
            db,
            json!({"action":"save_part","part":{
                "build_id":build_id,"name":name,"variant":"","link":"","slot":group,
                "quantity":1,"estimate":"50.00","selected":true
            }}),
        )
        .unwrap()
        .as_i64()
        .unwrap()
    }

    #[test]
    fn alternatives_and_shared_receipts_remain_consistent() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let first = run(
            &mut db,
            json!({"action":"save_build","name":"Blue Dial GMT"}),
        )
        .unwrap()
        .as_i64()
        .unwrap();
        let second = run(&mut db, json!({"action":"save_build","name":"Field Watch"}))
            .unwrap()
            .as_i64()
            .unwrap();
        let alternate = part(&mut db, first, "Polished case", "Case");
        let chosen = part(&mut db, first, "Brushed case", "case");
        let movement = part(&mut db, second, "Movement", "");
        let draft = json!({"reference":"Example","charged":"103.77","shipping":"4.99","tax":"7.28","discount":"8.50",
            "lines":[{"part_id":chosen,"paid":"65"},{"part_id":movement,"paid":"35"}]});
        let receipt = run(&mut db, json!({"action":"save_receipt","receipt":draft})).unwrap();
        let saved = snapshot(&db).unwrap();
        let alternative = saved["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == alternate)
            .unwrap();
        assert_eq!(alternative["selected"], false);
        let costs = saved["shares"].as_array().unwrap();
        assert!(
            costs
                .iter()
                .any(|r| r["build_id"] == first && r["total"] == 6745)
        );
        assert!(
            costs
                .iter()
                .any(|r| r["build_id"] == second && r["total"] == 3632)
        );

        assert!(run(&mut db, json!({"action":"save_receipt","receipt":draft})).is_err());
        let mut invalid = draft.clone();
        invalid["id"] = receipt.clone();
        invalid["charged"] = json!("103.76");
        assert!(run(&mut db, json!({"action":"save_receipt","receipt":invalid})).is_err());
        assert_eq!(snapshot(&db).unwrap(), saved);

        let mut edited = draft;
        edited["id"] = receipt.clone();
        edited["shares"] = json!([
            {"build_id":first,"shipping":"4.99","tax":"7.28","discount":"8.50"},
            {"build_id":second,"shipping":"0","tax":"0","discount":"0"}
        ]);
        run(&mut db, json!({"action":"save_receipt","receipt":edited})).unwrap();
        assert!(
            snapshot(&db).unwrap()["shares"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["build_id"] == first && r["total"] == 6877)
        );

        let updated = run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "id":receipt,"reference":"Corrected order","lines":[{"part_id":chosen}]
            }}),
        )
        .unwrap();
        assert_eq!(updated, receipt);
        let corrected = snapshot(&db).unwrap();
        assert_eq!(corrected["receipts"][0]["charged"], 6500);
        let detached = corrected["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == movement)
            .unwrap();
        assert_eq!(detached["paid"], 3500);
        assert!(detached["receipt_id"].is_null());
    }

    #[test]
    fn direct_amounts_upgrade_existing_data_and_move_into_receipts() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let id = run(
            &mut db,
            json!({"action":"save_build","name":"Existing watch"}),
        )
        .unwrap();
        let old_part = part(&mut db, id.as_i64().unwrap(), "Existing dial", "");
        db.execute_batch(
            "ALTER TABLE builds DROP COLUMN deleted_at;
                 ALTER TABLE parts DROP COLUMN price_adjustment;
                 ALTER TABLE parts DROP COLUMN shipping_paid;
                 ALTER TABLE parts DROP COLUMN tax_paid;
                 DROP TABLE listing_prices;
                 ALTER TABLE builds DROP COLUMN extra_shipping;
                 ALTER TABLE builds DROP COLUMN extra_tax;
                 ALTER TABLE builds DROP COLUMN total_paid;
                          ALTER TABLE parts DROP COLUMN paid_direct;
                          PRAGMA user_version = 1;",
        )
        .unwrap();

        migrate(&mut db).unwrap();
        run(
            &mut db,
            json!({"action":"set_build_costs","id":id,"total":"76.40","shipping":"7.25","tax":"2.34"}),
        )
        .unwrap();
        let new_part = run(
            &mut db,
            json!({"action":"save_part","part":{
                "build_id":id,"name":"Case","variant":"","link":"","slot":"",
                "quantity":1,"estimate":"","paid":"50.14","shipping_paid":"4.15","tax_paid":"2.59",
                "price_adjustment":"-1.25","selected":true
            }}),
        )
        .unwrap();
        let before = snapshot(&db).unwrap();
        assert_eq!(before["builds"][0]["total_paid"], 7640);
        assert_eq!(before["builds"][0]["extra_shipping"], 725);
        assert_eq!(before["builds"][0]["extra_tax"], 234);
        assert!(run(&mut db, json!({"action":"set_build_costs","id":id,"total":"25","shipping":"4","tax":"1.999"})).is_err());
        assert_eq!(snapshot(&db).unwrap(), before);
        assert_eq!(before["parts"][0]["id"], old_part);
        assert_eq!(before["parts"][0]["estimate"], 5000);
        assert_eq!(before["parts"][1]["paid"], 5014);
        assert_eq!(before["parts"][1]["shipping_paid"], 415);
        assert_eq!(before["parts"][1]["tax_paid"], 259);
        assert_eq!(before["parts"][1]["price_adjustment"], -125);
        assert!(before["parts"][1]["receipt_id"].is_null());

        let missing = run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "reference":"Supplier","lines":[{"part_id":old_part}]
            }}),
        );
        assert!(missing.unwrap_err().to_string().contains("Existing dial"));
        assert_eq!(snapshot(&db).unwrap(), before);

        let transaction = run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "reference":"Supplier","shipping":"5","lines":[{"part_id":new_part}]
            }}),
        )
        .unwrap();
        let after = snapshot(&db).unwrap();
        assert_eq!(after["builds"][0]["total_paid"], 7640);
        assert_eq!(after["builds"][0]["extra_shipping"], 725);
        assert_eq!(after["parts"][1]["receipt_id"], transaction);
        assert_eq!(after["parts"][1]["shipping_paid"], 415);
        assert_eq!(after["parts"][1]["tax_paid"], 259);
        assert_eq!(after["parts"][1]["price_adjustment"], -125);
        assert_eq!(after["receipts"][0]["charged"], 5514);
        assert_eq!(after["shares"][0]["total"], 5514);
        let standalone: Option<i64> = db
            .query_row(
                "SELECT paid_direct FROM parts WHERE id=?1",
                [new_part.as_i64().unwrap()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(standalone, None);

        assert!(
            run(
                &mut db,
                json!({"action":"set_part_charges","id":new_part,
            "shipping_paid":"6.00","tax_paid":"2.999","price_adjustment":"+0.83"})
            )
            .is_err()
        );
        assert_eq!(snapshot(&db).unwrap(), after);
        run(
            &mut db,
            json!({"action":"set_part_charges","id":new_part,
            "shipping_paid":"6.00","tax_paid":"","price_adjustment":"+0.83"}),
        )
        .unwrap();
        assert_eq!(snapshot(&db).unwrap()["receipts"], after["receipts"]);

        run(&mut db, json!({"action":"delete_receipt","id":transaction})).unwrap();
        let unlinked = snapshot(&db).unwrap();
        assert!(unlinked["parts"][1]["receipt_id"].is_null());
        assert_eq!(unlinked["parts"][1]["paid"], 5014);
        assert_eq!(unlinked["parts"][1]["shipping_paid"], 600);
        assert!(unlinked["parts"][1]["tax_paid"].is_null());
        assert_eq!(unlinked["parts"][1]["price_adjustment"], 83);
        assert_eq!(unlinked["shares"], json!([]));

        run(
            &mut db,
            json!({"action":"set_build_costs","id":id,"total":"","shipping":"0","tax":""}),
        )
        .unwrap();
        assert!(snapshot(&db).unwrap()["builds"][0]["total_paid"].is_null());
    }

    #[test]
    fn migration_preserves_existing_all_in_totals() {
        let mut db = open(Path::new(":memory:")).unwrap();
        run(
            &mut db,
            json!({"action":"save_build","name":"Field watch","total":"100.01"}),
        )
        .unwrap();
        db.execute_batch(
            "ALTER TABLE builds DROP COLUMN deleted_at;
                 ALTER TABLE parts DROP COLUMN price_adjustment;
                 ALTER TABLE parts DROP COLUMN shipping_paid;
                 ALTER TABLE parts DROP COLUMN tax_paid;
                 DROP TABLE listing_prices;
                 ALTER TABLE builds DROP COLUMN extra_shipping;
             ALTER TABLE builds DROP COLUMN extra_tax;
             PRAGMA user_version = 2;",
        )
        .unwrap();
        migrate(&mut db).unwrap();
        migrate(&mut db).unwrap();
        let builds = snapshot(&db).unwrap()["builds"].clone();
        assert_eq!(builds[0]["total_paid"], 10001);
        assert!(builds[0]["extra_shipping"].is_null());
        assert!(builds[0]["extra_tax"].is_null());
    }

    #[test]
    fn duplicate_plan_copies_part_details_and_keeps_prices_separate_from_costs() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let original = run(
            &mut db,
            json!({"action":"save_build","name":"Original","total":"145.22"}),
        )
        .unwrap();
        run(&mut db, json!({"action":"set_build_costs","id":original,"total":"145.22","shipping":"4.50","tax":"5.00"})).unwrap();
        let chosen = run(&mut db, json!({"action":"save_part","part":{
            "build_id":original,"name":"Case","variant":"Brushed","link":"https://example.com/case",
            "slot":"Case","quantity":2,"estimate":"52.10","paid":"51.27",
            "shipping_paid":"3.19","tax_paid":"1.87","price_adjustment":"-1.25","selected":true
        }})).unwrap();
        let alternative = run(&mut db, json!({"action":"save_part","part":{
            "build_id":original,"name":"Case","variant":"Polished","link":"https://example.com/case",
            "slot":"Case","quantity":2,"estimate":"58.00","selected":false
        }})).unwrap();
        run(
            &mut db,
            json!({"action":"log_listing_price","part_id":chosen,"price":"25.15"}),
        )
        .unwrap();
        run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "reference":"Case order","lines":[{"part_id":chosen}]
            }}),
        )
        .unwrap();
        assert_eq!(
            run(
                &mut db,
                json!({"action":"listing_prices","part_id":alternative})
            )
            .unwrap(),
            json!([])
        );

        let duplicate = run(
            &mut db,
            json!({"action":"duplicate_build","id":original,"name":"New plan"}),
        )
        .unwrap();
        let saved = snapshot(&db).unwrap();
        let new_build = &saved["builds"][0];
        assert_eq!(new_build["id"], duplicate);
        assert!(new_build["total_paid"].is_null());
        assert!(new_build["extra_shipping"].is_null());
        assert!(new_build["extra_tax"].is_null());
        assert_eq!(saved["receipts"].as_array().unwrap().len(), 1);
        let parts: Vec<_> = saved["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["build_id"] == duplicate)
            .collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["estimate"], 5210);
        assert_eq!(parts[0]["variant"], "Brushed");
        assert_eq!(parts[0]["link"], "https://example.com/case");
        assert_eq!(parts[0]["slot"], "Case");
        assert_eq!(parts[0]["quantity"], 2);
        assert_eq!(parts[0]["selected"], true);
        assert_eq!(parts[1]["selected"], false);
        assert!(parts.iter().all(|p| p["paid"].is_null()
            && p["receipt_id"].is_null()
            && p["shipping_paid"].is_null()
            && p["tax_paid"].is_null()
            && p["price_adjustment"].is_null()));
        assert_eq!(
            run(
                &mut db,
                json!({"action":"listing_prices","part_id":parts[0]["id"]})
            )
            .unwrap()[0]["price"],
            2515
        );
    }

    #[test]
    fn unassigned_part_keeps_its_costs_when_assigned() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let build = run(&mut db, json!({"action":"save_build","name":"Field watch"})).unwrap();
        let mut details = json!({
            "build_id":null,"name":"Spare case","variant":"Brushed","link":"https://example.com/case",
            "slot":"","quantity":1,"estimate":"55.00","paid":"49.95",
            "shipping_paid":"2.75","tax_paid":"1.17","price_adjustment":"-1.25","selected":true
        });
        let part_id = run(&mut db, json!({"action":"save_part","part":details})).unwrap();
        details["id"] = part_id.clone();
        details["name"] = json!("38 mm case");
        run(&mut db, json!({"action":"save_part","part":details})).unwrap();
        let original = snapshot(&db).unwrap()["parts"][0].clone();
        assert!(original["build_id"].is_null());
        assert_eq!(original["name"], "38 mm case");
        assert!(
            run(
                &mut db,
                json!({"action":"assign_part","id":part_id,"build_id":999})
            )
            .is_err()
        );
        assert_eq!(snapshot(&db).unwrap()["parts"][0], original);

        run(
            &mut db,
            json!({"action":"assign_part","id":part_id,"build_id":build}),
        )
        .unwrap();
        let mut expected = original;
        expected["build_id"] = build.clone();
        assert_eq!(snapshot(&db).unwrap()["parts"][0], expected);
        assert!(
            run(
                &mut db,
                json!({"action":"assign_part","id":part_id,"build_id":build})
            )
            .is_err()
        );
        assert_eq!(snapshot(&db).unwrap()["parts"][0], expected);
    }

    #[test]
    fn trash_preserves_shared_receipts_and_restores_the_build() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let first = run(&mut db, json!({"action":"save_build","name":"Field"})).unwrap();
        let second = run(&mut db, json!({"action":"save_build","name":"GMT"})).unwrap();
        let case = part(&mut db, first.as_i64().unwrap(), "Case", "");
        let dial = part(&mut db, second.as_i64().unwrap(), "Dial", "");
        let other = part(&mut db, first.as_i64().unwrap(), "Hands", "");
        let mut draft = json!({"reference":"Shared","shipping":"5.01",
            "lines":[{"part_id":case,"paid":"65.00"},{"part_id":dial,"paid":"35.00"}]});
        let receipt = run(&mut db, json!({"action":"save_receipt","receipt":draft})).unwrap();
        let original = snapshot(&db).unwrap();

        run(&mut db, json!({"action":"delete_build","id":first})).unwrap();
        let deleted = snapshot(&db).unwrap();
        assert_eq!(deleted["builds"][0], original["builds"][0]);
        assert!(deleted["builds"][1]["deleted_at"].is_string());
        for table in ["parts", "receipts", "shares"] {
            assert_eq!(deleted[table], original[table]);
        }
        assert!(
            run(
                &mut db,
                json!({"action":"save_receipt","receipt":{
                    "reference":"New","lines":[{"part_id":other,"paid":"19.00"}]
                }})
            )
            .is_err()
        );
        draft["id"] = receipt;
        run(&mut db, json!({"action":"save_receipt","receipt":draft})).unwrap();
        run(&mut db, json!({"action":"restore_build","id":first})).unwrap();
        assert_eq!(snapshot(&db).unwrap(), original);
    }

    #[test]
    fn money_requires_exact_decimal_input() {
        assert_eq!(optional_adjustment("-1.25").unwrap(), Some(-125));
        assert_eq!(optional_adjustment("−.02").unwrap(), Some(-2));
        assert_eq!(optional_adjustment("+2.01").unwrap(), Some(201));
        assert_eq!(optional_adjustment("").unwrap(), None);
        assert!(optional_adjustment("-1.251").is_err());
        assert_eq!(money(".5").unwrap(), 50);
        assert_eq!(money("0.01").unwrap(), 1);
        assert_eq!(money("9999999.99").unwrap(), MAX_CENTS);
        for invalid in [
            "",
            ".",
            "1.001",
            "-1.00",
            "1e2",
            "10000000",
            "18446744073709551615",
        ] {
            assert!(money(invalid).is_err(), "{invalid}");
        }
    }
}
