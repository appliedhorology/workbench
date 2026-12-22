# Applied Horology Workbench

A desktop app for independent watchmakers and microbrands. Plan builds, save
parts and supplier listings, and see what each watch cost. Your records stay on
your computer.

## Install

Download the installer from the
[latest release](https://github.com/appliedhorology/workbench/releases/latest).

**Windows (64-bit):** run `Workbench-<version>-setup.exe`. The installer is not
code signed yet, so Windows may warn you. Choose **More info**, then
**Run anyway**.

**Debian 13 (64-bit Intel or AMD):** open the `.deb` file with your software
installer, or run this in the folder you downloaded it to:

```sh
sudo apt install ./applied-horology-workbench_*_amd64.deb
```

macOS is not available yet.

## Get started

1. Choose **New build** and name the watch. If you already know the all-in cost,
   enter it here.
2. Add parts by name and what you paid. **Add with details** also saves a
   supplier link, estimate or variant.
3. Keep spare parts in **Inventory**. **Record receipt** picks parts from
   Inventory, a build or both, and splits the order charges between them. An
   inventory part keeps its share when you assign it to a build.

**Duplicate as plan** reuses a build's parts and estimates. **Price history**
logs the unit price of a linked listing. Costs are in US dollars.

Deleted builds, parts and receipts stay in **Trash** for seven days. Deleting a
receipt removes its order charges and keeps the price paid for each part. To
restore a receipt, restore its parts and builds first.

## Backups

**Export backup** saves a copy of your records. **Restore backup** checks a
saved copy, keeps a recovery copy of your current records, then loads it.
Backups work across Windows and Linux.

## Build from source

You need Rust 1.88 or newer, GTK 3, SQLite and `pkg-config`.

```sh
cargo test --locked
cargo run --release --locked
```

- Debian: install `libgtk-3-dev` and `libsqlite3-dev`. Package with
  `packaging/build-deb.sh` (needs `dpkg-dev`).
- Windows: use an MSYS2 UCRT64 shell. Package with
  `packaging/build-windows.sh` (needs Inno Setup).

To release, push a version tag such as `1.0`. GitHub Actions builds both
installers and attaches them to a draft release.

## License

[MIT](LICENSE). Contact: hello [at] appliedhorology.com

## Updates

When Workbench opens it asks GitHub once whether a newer release exists. If one
does, a bar at the top says so. On Windows, **Update now** downloads the
installer and runs it. On Linux, **Download** opens the releases page. Nothing
from your records is sent. Turn the check off with **Check for updates** in the
sidebar.
