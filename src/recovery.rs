use crate::store;
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn copy_database(source: &Connection, destination: &mut Connection) -> Result<()> {
    match Backup::new(source, destination)?.step(-1)? {
        StepResult::Done => Ok(()),
        _ => Err("SQLite could not finish copying the database. Try again.".into()),
    }
}

fn sync_directory(directory: &Path) -> Result<()> {
    // Windows cannot open a folder as a file.
    if cfg!(unix) {
        File::open(directory)?.sync_all()?;
    }
    Ok(())
}

fn snapshot_file(db: &Connection, directory: &Path, prefix: &str) -> Result<NamedTempFile> {
    let file = Builder::new()
        .prefix(prefix)
        .suffix(".sqlite3")
        .tempfile_in(directory)?;
    let mut destination = Connection::open(file.path())?;
    copy_database(db, &mut destination)?;
    destination.close().map_err(|(_, error)| error)?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn export(db: &Connection, destination: &Path) -> Result<()> {
    let parent = destination.parent().ok_or("Choose a backup folder.")?;
    let staged = snapshot_file(db, parent, ".workbench-export-")?;
    staged.persist(destination)?;
    sync_directory(parent)?;
    Ok(())
}

pub struct VerifiedBackup {
    staged: Connection,
    _directory: tempfile::TempDir,
}

impl VerifiedBackup {
    pub fn open(source_path: &Path, data_directory: &Path) -> Result<Self> {
        if source_path.canonicalize()? == data_directory.join("builds.sqlite3").canonicalize()? {
            return Err("Choose an exported backup instead of the active database.".into());
        }
        let source = Connection::open_with_flags(source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        source.pragma_update(None, "trusted_schema", false)?;
        let directory = Builder::new()
            .prefix(".restore-")
            .tempdir_in(data_directory)?;
        let mut staged = Connection::open(directory.path().join("candidate.sqlite3"))?;
        copy_database(&source, &mut staged)?;
        staged.pragma_update(None, "trusted_schema", false)?;
        staged.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = staged.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            return Err("This file is not a Workbench backup.".into());
        }
        if staged.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))? != "ok" {
            return Err("This backup failed SQLite integrity checks.".into());
        }

        store::migrate(&mut staged)?;
        let reference = store::open(Path::new(":memory:"))?;
        if schema(&staged)? != schema(&reference)? {
            return Err("This backup has an unexpected Workbench database structure.".into());
        }
        if staged.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err("This backup contains missing record links.".into());
        }
        verify_receipts(&staged)?;
        Ok(Self {
            staged,
            _directory: directory,
        })
    }

    pub fn restore(&self, live: &mut Connection, data_directory: &Path) -> Result<PathBuf> {
        let recovery_directory = data_directory.join("recovery");
        fs::create_dir_all(&recovery_directory)?;
        let (_, recovery_path) =
            snapshot_file(live, &recovery_directory, "before-restore-")?.keep()?;
        sync_directory(&recovery_directory)?;
        sync_directory(data_directory)?;
        // SQLite commits the destination backup only when the complete copy succeeds.
        copy_database(&self.staged, live).map_err(|error| {
            format!(
                "Restore failed. The recovery copy is at {}. {error}",
                recovery_path.display()
            )
        })?;
        Ok(recovery_path)
    }
}

fn schema(db: &Connection) -> Result<Vec<(String, String, String)>> {
    let mut statement = db.prepare(
        "SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY type,name",
    )?;
    let objects = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, String>(2)?
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(objects)
}

fn verify_receipts(db: &Connection) -> Result<()> {
    let invalid: bool = db.query_row(
        "WITH all_lines AS (
            SELECT l.receipt_id, COALESCE(p.build_id,0) AS build_id, l.paid, 0 AS trashed,
                   l.inventory_shipping, l.inventory_tax, l.inventory_discount
            FROM receipt_lines l JOIN parts p ON p.id=l.part_id
            UNION ALL SELECT receipt_id, build_id, paid, 1, inventory_shipping,inventory_tax,inventory_discount
            FROM trash_receipt_lines
         ), all_shares AS (
            SELECT receipt_id,build_id,shipping,tax,discount,total,0 AS trashed FROM receipt_shares
            UNION ALL SELECT receipt_id,build_id,shipping,tax,discount,total,1 FROM trash_receipt_shares
         ), line_totals AS (
            SELECT receipt_id, build_id, trashed, SUM(paid) AS parts,
                   SUM(inventory_shipping) AS shipping, SUM(inventory_tax) AS tax,
                   SUM(inventory_discount) AS discount
            FROM all_lines GROUP BY receipt_id,build_id,trashed
         ), shares AS (
            SELECT receipt_id, trashed, SUM(shipping) AS shipping, SUM(tax) AS tax,
                   SUM(discount) AS discount, SUM(total) AS total
            FROM all_shares GROUP BY receipt_id,trashed
         )
         SELECT EXISTS (
            SELECT 1 FROM receipts r LEFT JOIN shares s ON s.receipt_id=r.id
            WHERE s.receipt_id IS NULL OR s.shipping<>r.shipping OR s.tax<>r.tax
               OR s.discount<>r.discount OR s.total<>r.charged
               OR s.trashed<>(r.deleted_at IS NOT NULL)
         ) OR EXISTS (
            SELECT 1 FROM line_totals l LEFT JOIN all_shares s
              ON s.receipt_id=l.receipt_id AND s.build_id=l.build_id AND s.trashed=l.trashed
            WHERE s.receipt_id IS NULL
         ) OR EXISTS (
            SELECT 1 FROM all_shares s LEFT JOIN line_totals l
              ON s.receipt_id=l.receipt_id AND s.build_id=l.build_id AND s.trashed=l.trashed
            WHERE l.receipt_id IS NULL OR l.parts+s.shipping+s.tax-s.discount<>s.total
               OR l.shipping>s.shipping OR l.tax>s.tax OR l.discount>s.discount
               OR (s.build_id=0 AND (l.shipping<>s.shipping OR l.tax<>s.tax OR l.discount<>s.discount))
         ) OR EXISTS (
            SELECT 1 FROM all_lines WHERE paid+inventory_shipping+inventory_tax<inventory_discount
         ) OR EXISTS (
            SELECT 1 FROM receipt_lines l JOIN parts p ON p.id=l.part_id
            WHERE NOT p.selected OR p.paid_direct IS NOT NULL OR p.deleted_at IS NOT NULL
         )",
        [],
        |row| row.get(0),
    )?;
    if invalid {
        return Err("This backup contains receipt costs that do not reconcile.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn execute(db: &mut Connection, command: Value) -> Value {
        store::execute(db, serde_json::from_value(command).unwrap()).unwrap()
    }

    #[test]
    fn restore_roundtrip_preserves_costs_and_keeps_a_recovery_copy() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("builds.sqlite3");
        let mut live = store::open(&path).unwrap();
        let build = execute(
            &mut live,
            json!({"action":"save_build","name":"Field watch"}),
        );
        let part = execute(
            &mut live,
            json!({"action":"save_part","part":{
                "build_id":build,"name":"Case","variant":"Steel","link":"https://example.com/cases",
            "slot":"","quantity":1,"estimate":"62.30","paid":"65.19",
            "shipping_paid":"2.75","tax_paid":"1.17","price_adjustment":"-1.25","selected":true
            }}),
        );
        execute(
            &mut live,
            json!({"action":"log_listing_price","part_id":part,"price":"63.97"}),
        );
        execute(
            &mut live,
            json!({"action":"save_receipt","receipt":{
                "reference":"Order 1","shipping":"4.99","tax":"2.52","discount":"0.37","charged":"72.33",
                "lines":[{"part_id":part}]
            }}),
        );
        let original = execute(&mut live, json!({"action":"load"}));
        assert_eq!(original["shares"][0]["total"], 7233);
        assert_eq!(original["parts"][0]["shipping_paid"], 275);
        assert_eq!(original["parts"][0]["tax_paid"], 117);
        assert_eq!(original["parts"][0]["price_adjustment"], -125);
        let exported = directory.path().join("exported.sqlite3");
        export(&live, &exported).unwrap();

        execute(
            &mut live,
            json!({"action":"save_build","id":build,"name":"Current watch"}),
        );
        let current = execute(&mut live, json!({"action":"load"}));
        let verified = VerifiedBackup::open(&exported, directory.path()).unwrap();
        let recovery = verified.restore(&mut live, directory.path()).unwrap();
        assert_eq!(execute(&mut live, json!({"action":"load"})), original);
        assert_eq!(
            execute(&mut live, json!({"action":"listing_prices","part_id":part}))[0]["price"],
            6397
        );
        assert_eq!(
            execute(
                &mut store::open(&recovery).unwrap(),
                json!({"action":"load"})
            ),
            current
        );
        drop(live);
        assert_eq!(
            execute(&mut store::open(&path).unwrap(), json!({"action":"load"})),
            original
        );
    }

    #[test]
    fn restore_rejects_invalid_files_and_migrates_a_version_three_backup() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("builds.sqlite3");
        let mut live = store::open(&path).unwrap();
        let build = execute(
            &mut live,
            json!({"action":"save_build","name":"Original","total":"89.95"}),
        );
        let part = execute(
            &mut live,
            json!({"action":"save_part","part":{
                "build_id":build,"name":"Dial","variant":"","link":"","slot":"",
                "quantity":1,"estimate":"","paid":"19.00","selected":true
            }}),
        );
        execute(
            &mut live,
            json!({"action":"save_receipt","receipt":{
                "reference":"Order 2","lines":[{"part_id":part}]
            }}),
        );
        let original = execute(&mut live, json!({"action":"load"}));
        let malformed = directory.path().join("bad.sqlite3");
        fs::write(&malformed, "not SQLite").unwrap();
        assert!(VerifiedBackup::open(&malformed, directory.path()).is_err());
        assert!(VerifiedBackup::open(&path, directory.path()).is_err());

        let wrong_schema = directory.path().join("wrong-schema.sqlite3");
        {
            let wrong = Connection::open(&wrong_schema).unwrap();
            wrong
                .execute_batch("CREATE TABLE builds (name TEXT); PRAGMA user_version=8;")
                .unwrap();
        }
        assert!(VerifiedBackup::open(&wrong_schema, directory.path()).is_err());

        let broken_receipt = directory.path().join("broken-receipt.sqlite3");
        export(&live, &broken_receipt).unwrap();
        {
            let broken = Connection::open(&broken_receipt).unwrap();
            broken
                .execute("UPDATE receipt_shares SET total=total+1", [])
                .unwrap();
        }
        assert!(
            matches!(VerifiedBackup::open(&broken_receipt, directory.path()), Err(error)
            if error.to_string().contains("do not reconcile"))
        );
        assert_eq!(execute(&mut live, json!({"action":"load"})), original);
        assert!(!directory.path().join("recovery").exists());

        let legacy = directory.path().join("legacy.sqlite3");
        export(&live, &legacy).unwrap();
        {
            let older = Connection::open(&legacy).unwrap();
            store::remove_part_and_receipt_trash_schema(&older).unwrap();
            older
                .execute_batch(
                    "ALTER TABLE builds DROP COLUMN purged;
                 ALTER TABLE builds DROP COLUMN deleted_at;
                 ALTER TABLE parts DROP COLUMN price_adjustment;
                 ALTER TABLE parts DROP COLUMN shipping_paid;
                               ALTER TABLE parts DROP COLUMN tax_paid;
                               DROP TABLE listing_prices; PRAGMA user_version=3;",
                )
                .unwrap();
        }
        VerifiedBackup::open(&legacy, directory.path())
            .unwrap()
            .restore(&mut live, directory.path())
            .unwrap();
        assert_eq!(execute(&mut live, json!({"action":"load"})), original);
        assert_eq!(
            live.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            11
        );
    }
}
