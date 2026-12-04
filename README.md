# Applied Horology Workbench

Workbench is a desktop app for independent watchmakers and microbrands. Plan
your builds, save parts and supplier listings, and see what each watch cost.
Your records stay on your computer.

## Install on Debian 13

Download the `applied-horology-workbench_1.0.0_amd64.deb` installer for 64-bit
Intel and AMD computers. Open the file with your software installer, choose
**Install**, then open **Workbench** from your applications
menu.

## Get started

1. Choose **New build** and give the watch a name. If you already know the
   all-in cost, enter it here.
2. Add parts by name and what you paid. Use **Add with details** to save a
   supplier link, estimate, or variant.
3. Save spare parts in **Inventory**. Use **Record receipt** to pick parts from
   Inventory, a build, or both. Workbench reuses saved prices and splits the
   order charges. An inventory part carries its share of those charges when
   you assign it to a build.

Use **Duplicate as plan** to reuse a build’s parts and estimates for another
watch. Use **Price history** on a linked part to log the unit price you see for
that listing and variant. Workbench records costs in US dollars.

Deleted builds, parts, and receipts stay in **Trash** for seven days. The
**Auto-deletes** column shows the deadline in your local time. Deleting a
receipt removes its order adjustments and leaves the prices paid for each part
on its build. To restore the receipt, restore its parts and builds first.

## Back up your records

Choose **Export backup** and save the file somewhere you can find it again.
Use **Restore backup** to open a saved copy. Workbench checks the backup first
and saves your previous records as a recovery copy before restoring.

<details>
<summary>Developer setup</summary>

On Debian 13, install Rust, `pkg-config`, `libgtk-3-dev`,
`libsqlite3-dev`. Run
`cargo build --release --locked` to build the app and
`cargo test --locked` to run the tests.

To build the Debian package, install `dpkg-dev` and run
`packaging/build-deb.sh`. The installer is written to `target/packages/`.

</details>

## License

MIT.

Copyright 2026 Applied Horology

Contact: hello [at] appliedhorology.com
