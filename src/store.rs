use crate::models::{
    Build, INVENTORY_GROUP_ID, Part, ReceiptShare, SavedReceipt, Snapshot, TrashItem, TrashKind,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use workbench_costing::{Adjustments, Receipt};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_CENTS: u64 = 999_999_999;
const TRASH_RETENTION: &str = "+7 days";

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
        1..=11 => {}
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
    if version < 9 {
        tx.execute_batch(
            "ALTER TABLE builds ADD COLUMN purged INTEGER NOT NULL DEFAULT 0
                 CHECK(purged IN (0, 1) AND (purged = 0 OR deleted_at IS NOT NULL));
             PRAGMA user_version = 9;",
        )?;
    }
    if version < 10 {
        tx.execute_batch(
            "ALTER TABLE parts ADD COLUMN deleted_at TEXT;
             DROP INDEX selected_slot;
             CREATE UNIQUE INDEX selected_slot ON parts(build_id, slot)
                 WHERE selected AND slot <> '' AND deleted_at IS NULL;
             ALTER TABLE receipts ADD COLUMN deleted_at TEXT;
             CREATE TABLE trash_receipt_shares (
                 receipt_id INTEGER NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
                 build_id INTEGER NOT NULL,
                 shipping INTEGER NOT NULL CHECK(shipping >= 0),
                 tax INTEGER NOT NULL CHECK(tax >= 0),
                 discount INTEGER NOT NULL CHECK(discount >= 0),
                 total INTEGER NOT NULL CHECK(total >= 0),
                 PRIMARY KEY(receipt_id, build_id)
             ) STRICT;
             CREATE TABLE trash_receipt_lines (
                 receipt_id INTEGER NOT NULL,
                 original_part_id INTEGER NOT NULL,
                 part_id INTEGER REFERENCES parts(id) ON DELETE SET NULL,
                 build_id INTEGER NOT NULL,
                 paid INTEGER NOT NULL CHECK(paid >= 0),
                 PRIMARY KEY(receipt_id, original_part_id),
                 FOREIGN KEY(receipt_id, build_id) REFERENCES trash_receipt_shares(receipt_id, build_id)
                     ON DELETE CASCADE,
                 CHECK(part_id IS NULL OR part_id = original_part_id)
             ) STRICT;
             CREATE INDEX trash_receipt_lines_by_part ON trash_receipt_lines(part_id);
             PRAGMA user_version = 10;",
        )?;
    }
    if version < 11 {
        // Group zero represents unassigned parts. All build groups retain a
        // foreign key, while the inventory group needs no build record.
        tx.execute_batch(
            "ALTER TABLE receipt_shares RENAME TO old_receipt_shares;
             CREATE TABLE receipt_shares (
                 receipt_id INTEGER NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
                 build_id INTEGER NOT NULL,
                 build_ref INTEGER GENERATED ALWAYS AS (NULLIF(build_id,0)) VIRTUAL REFERENCES builds(id),
                 shipping INTEGER NOT NULL CHECK(shipping >= 0),
                 tax INTEGER NOT NULL CHECK(tax >= 0),
                 discount INTEGER NOT NULL CHECK(discount >= 0),
                 total INTEGER NOT NULL CHECK(total >= 0),
                 PRIMARY KEY(receipt_id, build_id)
             ) STRICT;
             INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total)
                 SELECT receipt_id,build_id,shipping,tax,discount,total FROM old_receipt_shares;
             DROP TABLE old_receipt_shares;
             ALTER TABLE receipt_lines ADD COLUMN inventory_shipping INTEGER NOT NULL DEFAULT 0 CHECK(inventory_shipping >= 0);
             ALTER TABLE receipt_lines ADD COLUMN inventory_tax INTEGER NOT NULL DEFAULT 0 CHECK(inventory_tax >= 0);
             ALTER TABLE receipt_lines ADD COLUMN inventory_discount INTEGER NOT NULL DEFAULT 0 CHECK(inventory_discount >= 0);
             ALTER TABLE trash_receipt_lines ADD COLUMN inventory_shipping INTEGER NOT NULL DEFAULT 0 CHECK(inventory_shipping >= 0);
             ALTER TABLE trash_receipt_lines ADD COLUMN inventory_tax INTEGER NOT NULL DEFAULT 0 CHECK(inventory_tax >= 0);
             ALTER TABLE trash_receipt_lines ADD COLUMN inventory_discount INTEGER NOT NULL DEFAULT 0 CHECK(inventory_discount >= 0);
             PRAGMA user_version = 11;",
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn purge_expired_trash(db: &mut Connection) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut count = 0;
    for table in ["receipts", "parts"] {
        count += tx.execute(
            &format!("DELETE FROM {table} WHERE CAST(strftime('%s', deleted_at, ?1) AS INTEGER)<=CAST(strftime('%s', 'now') AS INTEGER)"),
            [TRASH_RETENTION],
        )?;
    }
    if count > 0 {
        discard_unreferenced_purged_data(&tx)?;
    }
    count += purge_builds(&tx, None)?;
    tx.commit()?;
    Ok(count)
}

fn purge_builds(db: &Connection, build_id: Option<i64>) -> Result<usize> {
    // Receipts still need their original lines and allocations. Remove build
    // details and keep a placeholder only while a receipt references it.
    let count = db.execute(
        "UPDATE builds SET purged=1, name='Deleted build', total_paid=NULL,
             extra_shipping=NULL, extra_tax=NULL
         WHERE purged=0 AND deleted_at IS NOT NULL
           AND CASE WHEN ?1 IS NULL THEN CAST(strftime('%s', deleted_at, ?2) AS INTEGER)<=CAST(strftime('%s', 'now') AS INTEGER)
                    ELSE id=?1 END",
        params![build_id, TRASH_RETENTION],
    )?;
    if count > 0 {
        db.execute(
            "UPDATE parts SET build_id=NULL, slot='', selected=1 WHERE deleted_at IS NOT NULL
             AND build_id IN (SELECT id FROM builds WHERE purged=1)",
            [],
        )?;
        discard_unreferenced_purged_data(db)?;
        db.execute(
            "UPDATE parts SET link='', slot='', estimate=NULL,
                 shipping_paid=NULL, tax_paid=NULL, price_adjustment=NULL
             WHERE build_id IN (SELECT id FROM builds WHERE purged=1)",
            [],
        )?;
    }
    Ok(count)
}

fn discard_unreferenced_purged_data(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM parts WHERE build_id IN (SELECT id FROM builds WHERE purged=1)
             AND NOT EXISTS (SELECT 1 FROM receipt_lines WHERE part_id=parts.id)
             AND NOT EXISTS (SELECT 1 FROM trash_receipt_lines WHERE part_id=parts.id);
         DELETE FROM builds WHERE purged=1
             AND NOT EXISTS (SELECT 1 FROM receipt_shares WHERE build_id=builds.id)
             AND NOT EXISTS (SELECT 1 FROM parts WHERE build_id=builds.id);",
    )?;
    Ok(())
}

fn purge_item(db: &mut Connection, table: &str, id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        &format!("DELETE FROM {table} WHERE id=?1 AND deleted_at IS NOT NULL"),
        [id],
    )? != 1
    {
        return Err("That item is no longer in Trash.".into());
    }
    discard_unreferenced_purged_data(&tx)?;
    tx.commit()?;
    Ok(Value::Null)
}

fn restore_part(db: &mut Connection, id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (parent_trashed, occupied): (bool, bool) = tx
        .query_row(
            "SELECT b.deleted_at IS NOT NULL,
                p.selected AND p.slot<>'' AND EXISTS (
                    SELECT 1 FROM parts other WHERE other.build_id=p.build_id AND other.slot=p.slot
                    AND other.selected AND other.deleted_at IS NULL
                )
         FROM parts p LEFT JOIN builds b ON b.id=p.build_id
         WHERE p.id=?1 AND CAST(strftime('%s', p.deleted_at, ?2) AS INTEGER)>CAST(strftime('%s', 'now') AS INTEGER)",
            params![id, TRASH_RETENTION],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or("That part is no longer available to restore.")?;
    if parent_trashed {
        return Err("Restore the build before restoring this part.".into());
    }
    if occupied {
        return Err("Another part is selected in this option group. Clear that selection before restoring this part.".into());
    }
    tx.execute("UPDATE parts SET deleted_at=NULL WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(Value::Null)
}

fn trash_receipt(db: &mut Connection, id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE receipts SET deleted_at=datetime('now') WHERE id=?1 AND deleted_at IS NULL",
        [id],
    )? != 1
    {
        return Err("That receipt could not be found.".into());
    }
    tx.execute(
        "INSERT INTO trash_receipt_shares (receipt_id,build_id,shipping,tax,discount,total)
         SELECT receipt_id,build_id,shipping,tax,discount,total FROM receipt_shares WHERE receipt_id=?1",
        [id],
    )?;
    tx.execute(
        "INSERT INTO trash_receipt_lines (receipt_id,original_part_id,part_id,build_id,paid,
                                         inventory_shipping,inventory_tax,inventory_discount)
         SELECT l.receipt_id,l.part_id,l.part_id,COALESCE(p.build_id,0),l.paid,
                l.inventory_shipping,l.inventory_tax,l.inventory_discount
         FROM receipt_lines l JOIN parts p ON p.id=l.part_id WHERE l.receipt_id=?1",
        [id],
    )?;
    detach_receipt_lines(&tx, id)?;
    tx.execute("DELETE FROM receipt_lines WHERE receipt_id=?1", [id])?;
    tx.execute("DELETE FROM receipt_shares WHERE receipt_id=?1", [id])?;
    discard_unreferenced_purged_data(&tx)?;
    tx.commit()?;
    Ok(Value::Null)
}

fn restore_receipt(db: &mut Connection, id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE receipts SET deleted_at=NULL WHERE id=?1 AND CAST(strftime('%s', deleted_at, ?2) AS INTEGER)>CAST(strftime('%s', 'now') AS INTEGER)",
        params![id, TRASH_RETENTION],
    )? != 1
    {
        return Err("That receipt is no longer available to restore.".into());
    }
    let blocked: bool = tx.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM trash_receipt_lines t
            LEFT JOIN parts p ON p.id=t.part_id LEFT JOIN builds b ON b.id=p.build_id
            LEFT JOIN receipt_lines l ON l.part_id=p.id
            WHERE t.receipt_id=?1 AND (
                p.id IS NULL OR COALESCE(p.build_id,0)<>t.build_id
                OR (b.deleted_at IS NOT NULL AND NOT b.purged)
                OR p.deleted_at IS NOT NULL
                OR NOT p.selected OR p.paid_direct IS NOT t.paid OR l.part_id IS NOT NULL
            )
         )",
        [id],
        |row| row.get(0),
    )?;
    if blocked {
        return Err("This receipt needs its original parts, builds and prices. Restore any missing items and check that the parts still have their original amounts paid and are free of other receipts.".into());
    }
    tx.execute(
        "INSERT INTO receipt_lines (part_id,receipt_id,paid,inventory_shipping,inventory_tax,inventory_discount)
         SELECT part_id,receipt_id,paid,inventory_shipping,inventory_tax,inventory_discount
         FROM trash_receipt_lines WHERE receipt_id=?1",
        [id],
    )?;
    tx.execute(
        "UPDATE parts SET paid_direct=NULL WHERE id IN (
            SELECT part_id FROM trash_receipt_lines WHERE receipt_id=?1
         )",
        [id],
    )?;
    tx.execute(
        "INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total)
         SELECT receipt_id,build_id,shipping,tax,discount,total FROM trash_receipt_shares WHERE receipt_id=?1",
        [id],
    )?;
    tx.execute("DELETE FROM trash_receipt_shares WHERE receipt_id=?1", [id])?;
    tx.commit()?;
    Ok(Value::Null)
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
    #[cfg(test)]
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
    PurgeBuild {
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
    RestorePart {
        id: i64,
    },
    PurgePart {
        id: i64,
    },
    #[cfg(test)]
    ListingPrices {
        part_id: i64,
    },
    LogListingPrice {
        part_id: i64,
        price: String,
    },
    #[cfg(test)]
    PreviewReceipt {
        receipt: ReceiptInput,
    },
    SaveReceipt {
        receipt: ReceiptInput,
    },
    DeleteReceipt {
        id: i64,
    },
    RestoreReceipt {
        id: i64,
    },
    PurgeReceipt {
        id: i64,
    },
}

#[derive(Deserialize)]
pub struct PartInput {
    pub id: Option<i64>,
    pub build_id: Option<i64>,
    pub name: String,
    pub variant: String,
    pub link: String,
    pub slot: String,
    pub quantity: u32,
    pub estimate: String,
    #[serde(default)]
    pub paid: String,
    #[serde(default)]
    pub shipping_paid: String,
    #[serde(default)]
    pub tax_paid: String,
    #[serde(default)]
    pub price_adjustment: String,
    pub selected: bool,
}

#[derive(Deserialize)]
pub struct ReceiptInput {
    pub id: Option<i64>,
    pub reference: String,
    #[serde(default)]
    pub charged: String,
    #[serde(default)]
    pub shipping: String,
    #[serde(default)]
    pub tax: String,
    #[serde(default)]
    pub discount: String,
    pub lines: Vec<LineInput>,
    pub shares: Option<Vec<ShareInput>>,
}

#[derive(Deserialize)]
pub struct LineInput {
    pub part_id: i64,
    #[serde(default)]
    pub paid: String,
}

#[derive(Deserialize)]
pub struct ShareInput {
    pub build_id: i64,
    pub shipping: String,
    pub tax: String,
    pub discount: String,
}

#[derive(Serialize)]
pub struct CostShare {
    pub build_id: i64,
    pub name: String,
    pub parts: u64,
    pub shipping: u64,
    pub tax: u64,
    pub discount: u64,
    pub total: u64,
}

pub fn execute(db: &mut Connection, command: Command) -> Result<Value> {
    match command {
        #[cfg(test)]
        Command::Load => Ok(json!(load(db)?)),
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
                "UPDATE builds SET deleted_at=NULL WHERE id=?1 AND purged=0
                 AND CAST(strftime('%s', deleted_at, ?2) AS INTEGER)>CAST(strftime('%s', 'now') AS INTEGER)",
                params![id, TRASH_RETENTION],
            )? != 1
            {
                return Err("That build is no longer available to restore.".into());
            }
            Ok(Value::Null)
        }
        Command::PurgeBuild { id } => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if purge_builds(&tx, Some(id))? != 1 {
                return Err("That build is no longer in Trash.".into());
            }
            tx.commit()?;
            Ok(Value::Null)
        }
        Command::SavePart { part } => save_part(db, part),
        Command::AssignPart { id, build_id } => assign_inventory_part(db, id, build_id),
        Command::SetPartCharges {
            id,
            shipping_paid,
            tax_paid,
            price_adjustment,
        } => {
            let (shipping, tax) = part_charges(&shipping_paid, &tax_paid)?;
            let adjustment = optional_adjustment(&price_adjustment)?;
            if db.execute(
                "UPDATE parts SET shipping_paid=?1,tax_paid=?2,price_adjustment=?3 WHERE id=?4 AND selected AND deleted_at IS NULL
                 AND NOT EXISTS (SELECT 1 FROM builds WHERE id=parts.build_id AND deleted_at IS NOT NULL)",
                params![shipping, tax, adjustment, id],
            )? != 1
            {
                return Err("Select a part in the build before adding charges.".into());
            }
            Ok(Value::Null)
        }
        #[cfg(test)]
        Command::ListingPrices { part_id } => Ok(json!(listing_prices(db, part_id)?)),
        Command::LogListingPrice { part_id, price } => {
            let (link, variant) = part_listing(db, part_id)?;
            db.execute(
                "INSERT INTO listing_prices (link,variant,price) VALUES (?1,?2,?3)",
                params![link, variant, money(&price)?],
            )?;
            Ok(Value::Null)
        }
        Command::DeletePart { id } => {
            if db.execute("UPDATE parts SET deleted_at=datetime('now')
                           WHERE id=?1 AND deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM receipt_lines WHERE part_id=?1)
                           AND NOT EXISTS (SELECT 1 FROM builds WHERE id=parts.build_id AND deleted_at IS NOT NULL)", [id])? != 1 {
                return Err("Restore the build or remove the part from its receipt before deleting the part.".into());
            }
            Ok(Value::Null)
        }
        Command::RestorePart { id } => restore_part(db, id),
        Command::PurgePart { id } => purge_item(db, "parts", id),
        #[cfg(test)]
        Command::PreviewReceipt { receipt } => Ok(json!(preview_receipt(db, &receipt)?)),
        Command::SaveReceipt { receipt } => save_receipt(db, receipt),
        Command::DeleteReceipt { id } => trash_receipt(db, id),
        Command::RestoreReceipt { id } => restore_receipt(db, id),
        Command::PurgeReceipt { id } => purge_item(db, "receipts", id),
    }
}

fn assign_inventory_part(db: &mut Connection, id: i64, build_id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE parts SET build_id=?1 WHERE id=?2 AND build_id IS NULL AND deleted_at IS NULL
         AND EXISTS (SELECT 1 FROM builds WHERE id=?1 AND deleted_at IS NULL)",
        params![build_id, id],
    )? != 1
    {
        return Err("The part is already assigned or the build could not be found.".into());
    }
    let transferred = tx.execute(
        "INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total)
         SELECT receipt_id,?2,inventory_shipping,inventory_tax,inventory_discount,
                paid+inventory_shipping+inventory_tax-inventory_discount
         FROM receipt_lines WHERE part_id=?1
         ON CONFLICT (receipt_id,build_id) DO UPDATE SET
            shipping=shipping+excluded.shipping, tax=tax+excluded.tax,
            discount=discount+excluded.discount, total=total+excluded.total",
        params![id, build_id],
    )?;
    if transferred > 0 {
        let changed = tx.execute(
            "UPDATE receipt_shares SET
                    shipping=shipping-l.inventory_shipping, tax=tax-l.inventory_tax,
                    discount=discount-l.inventory_discount,
                    total=total-(l.paid+l.inventory_shipping+l.inventory_tax-l.inventory_discount)
             FROM receipt_lines l WHERE l.part_id=?1 AND receipt_shares.receipt_id=l.receipt_id
                  AND receipt_shares.build_id=0",
            [id],
        )?;
        if changed != 1 {
            return Err("The receipt's inventory costs could not be transferred.".into());
        }
        tx.execute(
            "DELETE FROM receipt_shares WHERE build_id=0
               AND receipt_id=(SELECT receipt_id FROM receipt_lines WHERE part_id=?1)
               AND NOT EXISTS (SELECT 1 FROM receipt_lines l JOIN parts p ON p.id=l.part_id
                               WHERE l.receipt_id=receipt_shares.receipt_id AND p.build_id IS NULL)",
            [id],
        )?;
    }
    tx.commit()?;
    Ok(Value::Null)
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
         SELECT ?1,name,variant,link,slot,quantity,estimate,selected FROM parts
         WHERE build_id=?2 AND deleted_at IS NULL ORDER BY id",
        params![new_id, id],
    )?;
    tx.commit()?;
    Ok(json!(new_id))
}

fn part_listing(db: &Connection, id: i64) -> Result<(String, String)> {
    let (link, variant) = db
        .query_row(
            "SELECT link,variant FROM parts WHERE id=?1 AND link<>'' AND deleted_at IS NULL",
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
                            WHERE p.build_id=?1 AND p.slot=?2 AND p.selected AND p.id<>?3 AND p.deleted_at IS NULL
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
            "UPDATE parts SET selected=0 WHERE build_id=?1 AND slot=?2 AND selected AND id<>?3 AND deleted_at IS NULL",
            params![part.build_id, slot, part.id.unwrap_or(0)],
        )?;
    }
    let id = if let Some(id) = part.id {
        if tx.execute(
            "UPDATE parts SET name=?1, variant=?2, link=?3, slot=?4, quantity=?5, estimate=?6,
                              selected=?7, paid_direct=?8, shipping_paid=?9, tax_paid=?10, price_adjustment=?11
             WHERE id=?12 AND build_id IS ?13 AND deleted_at IS NULL",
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
    lines: Vec<(i64, u64, Adjustments)>,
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
    let mut inventory = Vec::new();
    let mut query = db.prepare(
        "SELECT COALESCE(b.id,0), COALESCE(b.name,'Inventory'), l.receipt_id, p.name, COALESCE(l.paid,p.paid_direct)
         FROM parts p LEFT JOIN builds b ON p.build_id=b.id
         LEFT JOIN receipt_lines l ON l.part_id=p.id WHERE p.id=?1 AND p.selected AND p.deleted_at IS NULL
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
        let (id, name, existing, part_name, saved_paid) = row.ok_or(
            "Only available inventory items and selected build parts can be recorded on a receipt.",
        )?;
        if existing.is_some() && existing != input.id {
            return Err("A selected part is already recorded on another receipt.".into());
        }
        let paid = optional_money(&line.paid)?
            .or(saved_paid)
            .ok_or_else(|| format!("Enter the amount paid for {part_name}."))?;
        if id == INVENTORY_GROUP_ID {
            inventory.push((line.part_id, lines.len(), paid));
        }
        lines.push((line.part_id, paid, Adjustments::default()));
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
            return Err("Enter one set of adjustments for each group on the receipt.".into());
        }
        let shares = by_build
            .keys()
            .map(|id| {
                let share = by_id.get(id).ok_or("A group is missing from the split.")?;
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
    if let Some((_, share)) = by_build
        .keys()
        .zip(&costs)
        .find(|(id, _)| **id == INVENTORY_GROUP_ID)
    {
        inventory.sort_by_key(|line| line.0);
        let amounts: Vec<_> = inventory.iter().map(|line| line.2).collect();
        let split = Receipt {
            charged: share.total,
            adjustments: share.adjustments,
        }
        .split(&amounts)?;
        for ((_, index, _), amount) in inventory.into_iter().zip(split) {
            lines[index].2 = amount.adjustments;
        }
    }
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

fn receipt_costs_unchanged(
    db: &Connection,
    id: i64,
    lines: &[(i64, u64, Adjustments)],
    shares: &[CostShare],
) -> Result<bool> {
    let mut submitted: Vec<_> = lines.iter().map(|&(part, paid, _)| (part, paid)).collect();
    submitted.sort_unstable();
    let mut saved =
        db.prepare("SELECT part_id,paid FROM receipt_lines WHERE receipt_id=?1 ORDER BY part_id")?;
    let saved = saved
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if saved != submitted {
        return Ok(false);
    }
    let mut saved = db.prepare(
        "SELECT build_id,shipping,tax,discount,total FROM receipt_shares WHERE receipt_id=?1 ORDER BY build_id",
    )?;
    let saved = saved
        .query_map([id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(saved.into_iter().eq(shares
        .iter()
        .map(|s| (s.build_id, s.shipping, s.tax, s.discount, s.total))))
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
            "UPDATE receipts SET reference=?1,charged=?2,shipping=?3,tax=?4,discount=?5 WHERE id=?6 AND deleted_at IS NULL",
            params![reference, receipt.charged, adjustments.shipping, adjustments.tax, adjustments.discount, id],
        )? != 1 {
            return Err("That receipt could not be found.".into());
        }
        // A reference edit preserves costs already assigned to individual parts.
        if receipt_costs_unchanged(&tx, id, &lines, &shares)? {
            tx.commit()?;
            return Ok(json!(id));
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
    for (part_id, paid, inventory) in lines {
        // The receipt now owns this cost. Clear the standalone entry in the same transaction.
        tx.execute("UPDATE parts SET paid_direct=NULL WHERE id=?1", [part_id])?;
        tx.execute(
            "INSERT INTO receipt_lines (part_id,receipt_id,paid,inventory_shipping,inventory_tax,inventory_discount)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![part_id, id, paid, inventory.shipping, inventory.tax, inventory.discount],
        )?;
    }
    for share in shares {
        tx.execute("INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, share.build_id, share.shipping, share.tax, share.discount, share.total])?;
    }
    if input.id.is_some() {
        discard_unreferenced_purged_data(&tx)?;
    }
    tx.commit()?;
    Ok(json!(id))
}

pub fn preview_receipt(db: &Connection, input: &ReceiptInput) -> Result<Vec<CostShare>> {
    Ok(receipt_costs(db, input)?.shares)
}

#[derive(Serialize)]
pub struct ListingPrice {
    pub price: u64,
    pub observed_at: String,
}

pub fn listing_prices(db: &Connection, part_id: i64) -> Result<Vec<ListingPrice>> {
    let (link, variant) = part_listing(db, part_id)?;
    Ok(db.prepare("SELECT price,observed_at FROM listing_prices WHERE link=?1 AND variant=?2 ORDER BY id DESC")?
        .query_map(params![link, variant], |row| Ok(ListingPrice { price: row.get(0)?, observed_at: row.get(1)? }))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn load(db: &Connection) -> Result<Snapshot> {
    fn read<T>(
        db: &Connection,
        sql: &str,
        map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        Ok(db
            .prepare(sql)?
            .query_map([], map)?
            .collect::<rusqlite::Result<_>>()?)
    }

    let builds: Vec<Build> = db
        .prepare(
            "SELECT id,name,total_paid,extra_shipping,extra_tax,deleted_at,
                CASE WHEN purged=0 THEN CAST(strftime('%s', deleted_at, ?1) AS INTEGER) END
         FROM builds ORDER BY id DESC",
        )?
        .query_map([TRASH_RETENTION], |r| {
            Ok(Build {
                id: r.get(0)?,
                name: r.get(1)?,
                total_paid: r.get(2)?,
                extra_shipping: r.get(3)?,
                extra_tax: r.get(4)?,
                deleted_at: r.get(5)?,
                auto_delete_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut trash = builds
        .iter()
        .filter_map(|build| {
            Some(TrashItem {
                kind: TrashKind::Build,
                id: build.id,
                name: build.name.clone(),
                auto_delete_at: build.auto_delete_at?,
            })
        })
        .collect::<Vec<_>>();
    trash.extend(db.prepare(
        "SELECT 0,id,name,CAST(strftime('%s', deleted_at, ?1) AS INTEGER) FROM parts WHERE deleted_at IS NOT NULL
         UNION ALL
         SELECT 1,id,reference,CAST(strftime('%s', deleted_at, ?1) AS INTEGER) FROM receipts WHERE deleted_at IS NOT NULL",
    )?.query_map([TRASH_RETENTION], |row| Ok(TrashItem {
        kind: if row.get::<_, i64>(0)? == 0 { TrashKind::Part } else { TrashKind::Receipt },
        id: row.get(1)?, name: row.get(2)?, auto_delete_at: row.get(3)?,
    }))?.collect::<rusqlite::Result<Vec<_>>>()?);
    trash.sort_by_key(|item| std::cmp::Reverse(item.auto_delete_at));

    Ok(Snapshot {
        builds,
        parts: read(db, "SELECT p.id,p.build_id,p.name,p.variant,p.link,p.slot,p.quantity,p.estimate,
                   p.selected,l.receipt_id,COALESCE(l.paid,p.paid_direct),p.shipping_paid,p.tax_paid,p.price_adjustment,
                   COALESCE(l.inventory_shipping+l.inventory_tax-l.inventory_discount,0)
                   FROM parts p LEFT JOIN receipt_lines l ON p.id=l.part_id
                   WHERE p.deleted_at IS NULL ORDER BY p.selected DESC,p.id", |r| Ok(Part {
            id: r.get(0)?, build_id: r.get(1)?, name: r.get(2)?, variant: r.get(3)?,
            link: r.get(4)?, slot: r.get(5)?, quantity: r.get(6)?, estimate: r.get(7)?,
            selected: r.get(8)?, receipt_id: r.get(9)?, paid: r.get(10)?, shipping_paid: r.get(11)?,
            tax_paid: r.get(12)?, price_adjustment: r.get(13)?,
            inventory_receipt_adjustment: r.get(14)?,
        }))?,
        receipts: read(db, "SELECT id,reference,charged,shipping,tax,discount,recorded_at FROM receipts WHERE deleted_at IS NULL ORDER BY id DESC", |r| Ok(SavedReceipt {
            id: r.get(0)?, reference: r.get(1)?, charged: r.get(2)?, shipping: r.get(3)?,
            tax: r.get(4)?, discount: r.get(5)?, date: r.get(6)?,
        }))?,
        shares: read(db, "SELECT receipt_id,build_id,shipping,tax,discount,total FROM receipt_shares", |r| Ok(ReceiptShare {
            receipt_id: r.get(0)?, build_id: r.get(1)?, shipping: r.get(2)?, tax: r.get(3)?,
            discount: r.get(4)?, total: r.get(5)?,
        }))?,
        trash,
    })
}

#[cfg(test)]
pub(crate) fn remove_part_and_receipt_trash_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DROP TABLE trash_receipt_lines;
         DROP TABLE trash_receipt_shares;
         ALTER TABLE receipt_lines DROP COLUMN inventory_shipping;
         ALTER TABLE receipt_lines DROP COLUMN inventory_tax;
         ALTER TABLE receipt_lines DROP COLUMN inventory_discount;
         ALTER TABLE receipt_shares RENAME TO new_receipt_shares;
         CREATE TABLE receipt_shares (
                receipt_id INTEGER NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
                build_id INTEGER NOT NULL REFERENCES builds(id),
                shipping INTEGER NOT NULL CHECK(shipping >= 0),
                tax INTEGER NOT NULL CHECK(tax >= 0),
                discount INTEGER NOT NULL CHECK(discount >= 0),
                total INTEGER NOT NULL CHECK(total >= 0),
                PRIMARY KEY(receipt_id, build_id)
            ) STRICT;
         INSERT INTO receipt_shares (receipt_id,build_id,shipping,tax,discount,total)
             SELECT receipt_id,build_id,shipping,tax,discount,total FROM new_receipt_shares;
         DROP TABLE new_receipt_shares;
         DROP INDEX selected_slot;
         ALTER TABLE parts DROP COLUMN deleted_at;
         CREATE UNIQUE INDEX selected_slot ON parts(build_id, slot) WHERE selected AND slot <> '';
         ALTER TABLE receipts DROP COLUMN deleted_at;
         PRAGMA user_version = 9;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(db: &Connection) -> Result<Value> {
        Ok(json!(load(db)?))
    }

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
        remove_part_and_receipt_trash_schema(&db).unwrap();
        db.execute_batch(
            "ALTER TABLE builds DROP COLUMN purged;
                 ALTER TABLE builds DROP COLUMN deleted_at;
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
        remove_part_and_receipt_trash_schema(&db).unwrap();
        db.execute_batch(
            "ALTER TABLE builds DROP COLUMN purged;
                 ALTER TABLE builds DROP COLUMN deleted_at;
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
    fn mixed_receipt_moves_inventory_cost_to_build_without_rebalancing() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = open(&directory.path().join("builds.sqlite3")).unwrap();
        let build = run(&mut db, json!({"action":"save_build","name":"GMT"}))
            .unwrap()
            .as_i64()
            .unwrap();
        let assigned = part(&mut db, build, "Case", "");
        let mut add_inventory = |name| {
            run(
                &mut db,
                json!({"action":"save_part","part":{
                    "name":name,"variant":"","link":"","slot":"","quantity":1,
                    "estimate":"","paid":"10.00","selected":true
                }}),
            )
            .unwrap()
            .as_i64()
            .unwrap()
        };
        let first = add_inventory("Dial");
        let second = add_inventory("Hands");
        let receipt = run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "reference":"Mixed","shipping":"0.05","tax":"0.02","discount":"0.02",
                "lines":[{"part_id":second},{"part_id":assigned,"paid":"10.00"},{"part_id":first}]
            }}),
        )
        .unwrap();
        let before = load(&db).unwrap();
        let land = |state: &Snapshot, id| {
            state
                .parts
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .total()
                .unwrap()
        };
        let saved_first = land(&before, first);
        let saved_second = land(&before, second);
        let inventory = before
            .shares
            .iter()
            .find(|share| share.build_id == INVENTORY_GROUP_ID)
            .unwrap();
        assert_eq!(i128::from(inventory.total), saved_first + saved_second);
        assert_eq!(before.receipts[0].charged, 3005);

        run(
            &mut db,
            json!({"action":"assign_part","id":first,"build_id":build}),
        )
        .unwrap();
        let after = load(&db).unwrap();
        assert_eq!(land(&after, first), saved_first);
        assert_eq!(land(&after, second), saved_second);
        assert_eq!(
            i128::from(
                after
                    .shares
                    .iter()
                    .find(|s| s.build_id == INVENTORY_GROUP_ID)
                    .unwrap()
                    .total
            ),
            saved_second
        );
        assert_eq!(after.shares.iter().map(|s| s.total).sum::<u64>(), 3005);
        let backup = directory.path().join("inventory.sqlite3");
        crate::recovery::export(&db, &backup).unwrap();
        crate::recovery::VerifiedBackup::open(&backup, directory.path()).unwrap();

        run(&mut db, json!({"action":"delete_receipt","id":receipt})).unwrap();
        assert_eq!(land(&load(&db).unwrap(), first), 1000);
        crate::recovery::export(&db, &backup).unwrap();
        crate::recovery::VerifiedBackup::open(&backup, directory.path()).unwrap();
        run(&mut db, json!({"action":"restore_receipt","id":receipt})).unwrap();
        let restored = load(&db).unwrap();
        assert_eq!(land(&restored, first), saved_first);
        assert_eq!(land(&restored, second), saved_second);

        run(
            &mut db,
            json!({"action":"assign_part","id":second,"build_id":build}),
        )
        .unwrap();
        let final_state = load(&db).unwrap();
        assert_eq!(final_state.shares.len(), 1);
        assert_eq!(final_state.shares[0].build_id, build);
        assert_eq!(final_state.shares[0].total, 3005);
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
    fn expired_trash_removes_builds_and_keeps_shared_receipts_reconciled() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = open(&directory.path().join("builds.sqlite3")).unwrap();
        let mut build = |name| {
            run(&mut db, json!({"action":"save_build","name":name}))
                .unwrap()
                .as_i64()
                .unwrap()
        };
        let expired = build("Expired");
        let empty = build("Empty");
        let recent = build("Recent");
        let active = build("Active");
        let case = part(&mut db, expired, "Case", "case");
        let dial = part(&mut db, active, "Dial", "dial");
        part(&mut db, expired, "Hands", "hands");
        let mut draft = json!({"reference":"Shared","shipping":"5.01",
            "lines":[{"part_id":case,"paid":"65.00"},{"part_id":dial,"paid":"35.00"}]});
        let receipt = run(&mut db, json!({"action":"save_receipt","receipt":draft})).unwrap();
        let before = load(&db).unwrap();
        assert!(run(&mut db, json!({"action":"purge_build","id":active})).is_err());
        for id in [expired, empty, recent] {
            run(&mut db, json!({"action":"delete_build","id":id})).unwrap();
        }
        db.execute(
            "UPDATE builds SET deleted_at=datetime('now', '-7 days') WHERE id IN (?1, ?2)",
            [expired, empty],
        )
        .unwrap();
        assert!(run(&mut db, json!({"action":"restore_build","id":expired})).is_err());
        assert_eq!(purge_expired_trash(&mut db).unwrap(), 2);
        assert_eq!(purge_expired_trash(&mut db).unwrap(), 0);
        let after = load(&db).unwrap();
        assert_eq!(after.receipts[0].charged, before.receipts[0].charged);
        assert_eq!(json!(after.shares), json!(before.shares));
        assert!(after.builds.iter().all(|build| build.id != empty));
        assert_eq!(after.parts.len(), 2);
        let placeholder = after
            .builds
            .iter()
            .find(|build| build.id == expired)
            .unwrap();
        assert_eq!(placeholder.name, "Deleted build");
        assert!(placeholder.deleted_at.is_some() && placeholder.auto_delete_at.is_none());
        assert!(
            after
                .builds
                .iter()
                .any(|build| build.id == recent && build.auto_delete_at.is_some())
        );
        assert!(run(&mut db, json!({"action":"restore_build","id":expired})).is_err());

        draft["id"] = receipt.clone();
        run(&mut db, json!({"action":"save_receipt","receipt":draft})).unwrap();
        let backup = directory.path().join("backup.sqlite3");
        crate::recovery::export(&db, &backup).unwrap();
        crate::recovery::VerifiedBackup::open(&backup, directory.path()).unwrap();
        run(&mut db, json!({"action":"delete_receipt","id":receipt})).unwrap();
        run(&mut db, json!({"action":"restore_receipt","id":receipt})).unwrap();
        assert_eq!(json!(load(&db).unwrap().shares), json!(before.shares));
        run(&mut db, json!({"action":"delete_receipt","id":receipt})).unwrap();
        run(&mut db, json!({"action":"purge_receipt","id":receipt})).unwrap();
        assert!(
            load(&db)
                .unwrap()
                .builds
                .iter()
                .all(|build| build.id != expired)
        );
        assert_eq!(load(&db).unwrap().parts[0].paid, Some(3500));
        run(&mut db, json!({"action":"restore_build","id":recent})).unwrap();
    }

    #[test]
    fn part_and_receipt_trash_round_trips_and_expires() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = open(&directory.path().join("builds.sqlite3")).unwrap();
        let build = run(&mut db, json!({"action":"save_build","name":"GMT"}))
            .unwrap()
            .as_i64()
            .unwrap();
        let dial = part(&mut db, build, "Dial", "");
        let receipt = run(
            &mut db,
            json!({"action":"save_receipt","receipt":{
                "reference":"Order","shipping":"7.00","tax":"2.00","discount":"1.00",
                "lines":[{"part_id":dial,"paid":"31.00"}]
            }}),
        )
        .unwrap();
        let original = snapshot(&db).unwrap();

        run(&mut db, json!({"action":"delete_receipt","id":receipt})).unwrap();
        let removed_receipt = load(&db).unwrap();
        assert!(removed_receipt.receipts.is_empty() && removed_receipt.shares.is_empty());
        assert_eq!(removed_receipt.parts[0].paid, Some(3100));
        assert_eq!(removed_receipt.trash[0].name, "Order");
        run(&mut db, json!({"action":"delete_part","id":dial})).unwrap();
        let both_trashed = snapshot(&db).unwrap();
        assert_eq!(both_trashed["parts"], json!([]));
        assert_eq!(both_trashed["trash"].as_array().unwrap().len(), 2);
        assert!(run(&mut db, json!({"action":"restore_receipt","id":receipt})).is_err());
        assert_eq!(snapshot(&db).unwrap(), both_trashed);
        let backup = directory.path().join("trash-backup.sqlite3");
        crate::recovery::export(&db, &backup).unwrap();
        crate::recovery::VerifiedBackup::open(&backup, directory.path()).unwrap();

        run(&mut db, json!({"action":"restore_part","id":dial})).unwrap();
        run(&mut db, json!({"action":"restore_receipt","id":receipt})).unwrap();
        assert_eq!(snapshot(&db).unwrap(), original);

        run(&mut db, json!({"action":"delete_receipt","id":receipt})).unwrap();
        run(&mut db, json!({"action":"delete_part","id":dial})).unwrap();
        db.execute(
            "UPDATE parts SET deleted_at=datetime('now','-7 days') WHERE id=?1",
            [dial],
        )
        .unwrap();
        assert_eq!(purge_expired_trash(&mut db).unwrap(), 1);
        let replacement = part(&mut db, build, "Replacement dial", "");
        assert_eq!(dial, replacement);
        assert!(run(&mut db, json!({"action":"restore_receipt","id":receipt})).is_err());
        db.execute_batch("UPDATE receipts SET deleted_at=datetime('now','-7 days')")
            .unwrap();
        assert_eq!(purge_expired_trash(&mut db).unwrap(), 1);
        assert!(load(&db).unwrap().trash.is_empty());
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
