# Applied Horology Workbench

Workbench is being developed for independent watchmakers and microbrands. The first milestone is the Rust library for recording what a build cost when a supplier receipt covers multiple watches.

## How a shared receipt is split

Enter the parts subtotal for each build and the receipt's shipping, tax, discount, and final charge. Workbench checks the entered amounts against the final charge before allocating anything. Supply amounts in the receipt currency's smallest unit, such as cents for USD.

| Sample order | Blue Dial GMT | Field Watch | Receipt |
| --- | ---: | ---: | ---: |
| Parts | $65.00 | $35.00 | $100.00 |
| Shipping | $3.24 | $1.75 | $4.99 |
| Tax | $4.73 | $2.55 | $7.28 |
| Discount | −$5.52 | −$2.98 | −$8.50 |
| Actual cost | **$67.45** | **$36.32** | **$103.77** |

The default weights shipping and tax by parts subtotal, then weights the discount by each build's gross cost. All-zero weights give each row equal weight. Leftover cents go to the largest fractional shares, with input order breaking ties. Manual shares must match the receipt's shipping, tax, and discount individually. The library reconciles one receipt in one currency at a time.

Run the receipt tests with `cargo test --offline`.

## Desktop app on Debian 13

Open **Applied Horology Workbench** from the desktop or application menu. To
record a whole build, enter its name and total paid. To track individual parts,
use the inline entry for a name and an optional paid amount. Add listing links,
estimates, variants, or alternatives when you need them. Enter shipping and
tax you paid outside a saved receipt in **Extra shipping** and **Extra tax**.
The itemized amount includes parts, shipping, tax, and saved discounts.
A manually entered all-in total is displayed alongside the itemized amount.
Clear it and save to show the itemized amount as the build cost.

**Duplicate as plan** carries over parts, variants, choices, listing links, and
estimates. The copy begins with no recorded spending or receipts. Parts with a
link offer **Price history** for dated unit prices you observe. History follows
the exact listing and variant across builds.

For a shared order, open **Receipts**, enter a reference, and select the
parts on the order. Workbench reuses saved paid amounts and calculates the total
and split. Enter prices for any parts without a paid amount. Order adjustments,
a charged-amount check, and manual splits are available under **Order adjustments
and total check**. Charges already on a build only need to be recorded there.
Removing a receipt keeps each part's price and drops the receipt adjustments.
Use separate part rows for purchases in installments. This version records USD only.

Records are stored locally in
`$XDG_DATA_HOME/applied-horology/workbench-builds/builds.sqlite3`.
On a default Linux setup, `XDG_DATA_HOME` is `~/.local/share`. **Export backup**
creates a SQLite snapshot. **Restore backup** validates and, if necessary,
upgrades the selected backup before offering to restore it. Each completed
restore keeps a copy of the previous database in the `recovery` subfolder.
Workbench displays the location when the restore finishes.

To build from source on Debian 13, install Rust, `pkg-config`,
`libgtk-3-dev`, `libwebkit2gtk-4.1-dev`, and `libsqlite3-dev`, then run
`cargo build --release --locked`.
