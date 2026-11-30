"use strict";

const $ = (selector, root = document) => root.querySelector(selector);
const editor = $("#editor");
const confirmation = $("#confirmation");
const workspace = $("#workspace");
const pending = new Map();
let requestId = 0;
let snapshot = { builds: [], parts: [], receipts: [], shares: [] };
let page = "home";
let noticeTimer;

window.receive = (id, reply) => {
  const request = pending.get(id);
  if (!request) return;
  pending.delete(id);
  clearTimeout(request.timer);
  if ("error" in reply) request.reject(new Error(reply.error));
  else request.resolve(reply.value);
};

function invoke(action, payload = {}) {
  return new Promise((resolve, reject) => {
    const id = ++requestId;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error("Workbench did not respond. Reopen the app and check whether the action was saved."));
    }, 20000);
    if (action === "backup" || action === "restore") clearTimeout(timer);
    pending.set(id, { resolve, reject, timer });
    window.ipc.postMessage(JSON.stringify({ request_id: id, command: { action, ...payload } }));
  });
}

const esc = (value) => String(value ?? "").replace(/[&<>"']/g, (char) => ({
  "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;"
})[char]);
const sum = (rows, get) => rows.reduce((total, row) => total + BigInt(get(row)), 0n);
const money = (value) => {
  if (value == null) return "—";
  const amount = BigInt(value);
  const cents = amount < 0n ? -amount : amount;
  return (amount < 0n ? "−$" : "$") + (cents / 100n).toLocaleString("en-US") + "." + (cents % 100n).toString().padStart(2, "0");
};
const decimal = (value) => {
  if (value == null) return "";
  const amount = BigInt(value);
  const cents = amount < 0n ? -amount : amount;
  return (amount < 0n ? "-" : "") + (cents / 100n).toString() + "." + (cents % 100n).toString().padStart(2, "0");
};
const partAmounts = (part) => [part.paid, part.shipping_paid, part.tax_paid, part.price_adjustment];
const workspaceRoutes = ["home", "parts", "receipts", "trash"];
const activeBuilds = () => snapshot.builds.filter((build) => build.deleted_at == null);

function announce(message) {
  const notice = $("#notice");
  notice.textContent = message;
  notice.hidden = false;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => { notice.hidden = true; }, 5000);
}

async function refresh(next = page) {
  snapshot = await invoke("load");
  page = workspaceRoutes.includes(next) || activeBuilds().some((build) => build.id === next)
    ? next : "home";
  render();
}

function navigate(next) {
  page = next;
  render();
  workspace.scrollTop = 0;
  $("h1", workspace)?.focus();
}

function render() {
  $("#build-list").innerHTML = activeBuilds().map((build) =>
    '<button class="nav-item" type="button" data-build="' + build.id + '"' +
      (page === build.id ? ' aria-current="page"' : "") + '>' + esc(build.name) + '</button>'
  ).join("");
  for (const route of workspaceRoutes) {
    const button = $("#" + route + "-nav");
    if (page === route) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  if (page === "home") workspace.innerHTML = homePage();
  else if (page === "parts") workspace.innerHTML = partsPage();
  else if (page === "receipts") workspace.innerHTML = receiptPage();
  else if (page === "trash") workspace.innerHTML = trashPage();
  else workspace.innerHTML = buildPage();
}

function buildCosts(build, parts, shares) {
  const selected = parts.filter((part) => part.selected);
  const partsPaid = sum(selected, (part) => part.paid ?? 0);
  const shipping = BigInt(build.extra_shipping ?? 0) + sum(shares, (share) => share.shipping)
    + sum(selected, (part) => part.shipping_paid ?? 0);
  const tax = BigInt(build.extra_tax ?? 0) + sum(shares, (share) => share.tax)
    + sum(selected, (part) => part.tax_paid ?? 0);
  const discounts = sum(shares, (share) => share.discount);
  const priceAdjustments = sum(selected, (part) => part.price_adjustment ?? 0);
  const hasPartCost = selected.some((part) => partAmounts(part).some((amount) => amount != null));
  const itemized = hasPartCost || build.extra_shipping != null || build.extra_tax != null
    ? partsPaid + shipping + tax + priceAdjustments - discounts : null;
  return { partsPaid, shipping, tax, discounts, priceAdjustments, itemized, total: build.total_paid ?? itemized };
}

function groupByBuild(rows) {
  const groups = new Map();
  for (const row of rows) {
    if (!groups.has(row.build_id)) groups.set(row.build_id, []);
    groups.get(row.build_id).push(row);
  }
  return groups;
}

function pageHeader(title, controls = "") {
  return '<header class="page-head"><h1 tabindex="-1">' + esc(title) + '</h1>' +
    (controls ? '<div class="action-group">' + controls + '</div>' : '') + '</header>';
}

function homePage() {
  const partsByBuild = groupByBuild(snapshot.parts);
  const sharesByBuild = groupByBuild(snapshot.shares);
  const builds = activeBuilds().map((build) => {
    const parts = partsByBuild.get(build.id) ?? [];
    const costs = buildCosts(build, parts, sharesByBuild.get(build.id) ?? []);
    return { ...build, partCount: parts.filter((part) => part.selected).length, total: costs.total };
  });
  const recorded = builds.filter((build) => build.total != null);
  const rows = builds.map((build) =>
    '<tr data-action="open-build" data-id="' + build.id + '"><td><button type="button" class="text-button part-name table-link">' +
    esc(build.name) + '</button></td><td class="amount">' + build.partCount +
    '</td><td class="amount">' + money(build.total) + '</td></tr>'
  ).join("");
  return '<div class="content">' + pageHeader("Home") +
    '<div class="workspace-grid home-grid"><section class="worksheet" aria-labelledby="home-builds">' +
    '<div class="section-head"><h2 id="home-builds">Builds</h2>' +
      (rows ? '<div class="build-search"><input type="search" data-build-search aria-label="Find a build" placeholder="Find a build…"></div>' : '') + '</div>' +
    '<div class="panel">' + (rows
      ? '<table class="build-table" aria-labelledby="home-builds"><thead><tr><th scope="col">Name</th>' +
        '<th scope="col" class="amount">Parts</th><th scope="col" class="amount">Recorded cost</th></tr></thead><tbody>' +
        rows + '</tbody></table><p class="empty" role="status" data-no-builds hidden>No matching builds.</p>'
      : '<p class="empty">Create a build to start tracking its costs.</p>') + '</div></section>' +
    '<aside class="home-overview" aria-labelledby="home-overview"><div class="section-head"><h2 id="home-overview">Overview</h2></div>' +
    '<dl class="home-metrics">' +
      '<div class="home-spend"><dt>Recorded spend</dt><dd>' + money(recorded.length ? sum(recorded, (build) => build.total) : null) + '</dd></div>' +
      '<div><dt>Total builds</dt><dd>' + builds.length + '</dd></div>' +
      '<div><dt>Builds without costs</dt><dd>' + (builds.length - recorded.length) + '</dd></div></dl></aside>' +
    '</div></div>';
}

function partQuickEntry() {
  return '<form class="quick-entry" data-form="part">' +
    field("name", "Part name", "", 'required maxlength=140 placeholder="e.g. 38 mm case"') +
    field("paid", "Paid (USD)", "", 'inputmode=decimal placeholder="Optional"') +
    '<button class="primary">Add part</button><p class="error" role="alert" hidden></p></form>';
}

function partsTable(parts, emptyMessage = "No parts added.") {
  const canAssign = activeBuilds().length > 0;
  const rows = parts.map((part) => {
    const detail = [part.variant, part.quantity === 1 ? "" : "Qty " + part.quantity,
      !part.selected ? "Alternative" : "", part.slot].filter(Boolean).map(esc).join(" · ");
    let actions = part.receipt_id != null
      ? '<button class="text-button" data-action="receipt" data-id="' + part.receipt_id + '">Receipt</button>' +
        ' <button class="text-button" data-action="part-charges" data-id="' + part.id + '">Charges</button>'
      : '<button class="text-button" data-action="edit-part" data-id="' + part.id + '">Edit</button>';
    if (part.build_id == null && canAssign) {
      actions += ' <button class="text-button" data-action="assign-part" data-id="' + part.id + '">Assign to build</button>';
    }
    const paidAmounts = partAmounts(part).filter((amount) => amount != null);
    const partTotal = paidAmounts.length ? sum(paidAmounts, (amount) => amount) : null;
    return '<tr><td><span class="part-name">' + esc(part.name) + '</span>' +
      (detail ? '<span class="part-detail">' + detail + '</span>' : '') +
      (part.link ? '<div class="listing-actions"><button class="text-button listing" data-action="listing" data-id="' + part.id + '">Open listing</button>' +
        '<button class="text-button listing" data-action="listing-prices" data-id="' + part.id + '">Price history</button></div>' : '') +
      '</td><td class="amount">' + money(part.estimate) +
      '</td><td class="amount">' + money(partTotal) +
      '</td><td class="row-controls">' + actions + '</td></tr>';
  }).join("");
  return '<div class="panel">' + (rows
    ? '<table class="parts-table" aria-labelledby="parts-heading"><thead><tr><th scope="col">Part</th>' +
      '<th scope="col" class="amount">Estimate</th><th scope="col" class="amount">Total paid</th>' +
      '<th scope="col" aria-label="Actions"></th></tr></thead><tbody>' + rows + '</tbody></table>'
    : '<p class="empty">' + esc(emptyMessage) + '</p>') + '</div>';
}

function partsPage() {
  const parts = snapshot.parts.filter((part) => part.build_id == null);
  const { total } = buildCosts({}, parts, []);
  return '<div class="content">' + pageHeader("Parts") +
    '<div class="section-head"><div><h2 id="parts-heading">Parts without a build</h2>' +
    (total == null ? '' : '<p class="muted">Recorded spend <strong>' + money(total) + '</strong></p>') +
    '</div><button class="text-button" data-action="add-part">Add with details</button></div>' +
    partQuickEntry() + partsTable(parts, "Add parts you bought separately or are saving for a future build.") + '</div>';
}

function buildPage() {
  const build = activeBuilds().find((item) => item.id === page);
  if (!build) return homePage();
  const parts = snapshot.parts.filter((part) => part.build_id === build.id);
  const selected = parts.filter((part) => part.selected);
  const shares = snapshot.shares.filter((share) => share.build_id === build.id);
  const { partsPaid, shipping, tax, discounts, priceAdjustments, itemized, total } = buildCosts(build, parts, shares);
  const unpriced = selected.filter((part) => part.estimate == null && part.paid == null).length;
  const estimate = selected.some((part) => part.estimate != null) ? money(sum(selected, (part) => part.estimate ?? 0)) : "—";
  const costs = '<aside class="build-costs" aria-labelledby="build-cost-heading">' +
    '<div class="section-head"><h2 id="build-cost-heading">Build cost</h2></div>' +
    '<div class="summary"><div class="metric"><strong>' +
      money(total) + '</strong>' + (itemized != null
        ? '<dl class="cost-breakdown"><div><dt>Parts</dt><dd>' + money(partsPaid) +
          '</dd></div><div><dt>Shipping</dt><dd>' + money(shipping) +
          '</dd></div><div><dt>Tax</dt><dd>' + money(tax) + '</dd></div>' +
          (priceAdjustments ? '<div><dt>Part adjustments</dt><dd>' + money(priceAdjustments) + '</dd></div>' : '') +
          (discounts ? '<div><dt>Discounts</dt><dd>−' + money(discounts) + '</dd></div>' : '') +
          (build.total_paid != null ? '<div class="breakdown-total"><dt>Itemized subtotal</dt><dd>' + money(itemized) + '</dd></div>' : '') +
          '</dl>' : '') + '</div>' +
    '<form class="total-entry" data-form="costs">' +
      '<div class="cost-fields">' +
      field("shipping", "Extra shipping", decimal(build.extra_shipping), 'inputmode=decimal placeholder="0.00"') +
      field("tax", "Extra tax", decimal(build.extra_tax), 'inputmode=decimal placeholder="0.00"') +
      '</div><p class="cost-note">Add charges for the whole build that you haven’t entered on a part or receipt.</p>' +
      '<div class="cost-fields cost-submit">' +
      field("total", "All-in total (USD)", decimal(build.total_paid), 'inputmode=decimal placeholder="Optional"') +
      '<button class="primary">Save costs</button></div>' +
      '<p class="cost-note">Leave blank to use the itemized amount.</p><p class="error" role="alert" hidden></p></form></div></aside>';
  return '<div class="content">' + pageHeader(build.name,
    '<button class="secondary" data-action="rename">Rename</button>' +
    '<button class="secondary" data-action="duplicate-build">Duplicate as plan</button>' +
    '<button class="secondary danger" data-action="delete-build">Delete build</button>') +
    '<div class="workspace-grid"><section class="worksheet" aria-labelledby="parts-heading">' +
    '<div class="section-head"><div><h2 id="parts-heading">Parts</h2>' + (estimate !== "—"
      ? '<p class="muted">Estimated parts ' + estimate + (unpriced ? ' · ' + unpriced + ' unpriced' : '') + '</p>' : '') +
    '</div><button class="text-button" data-action="add-part">Add with details</button></div>' +
    partQuickEntry() + partsTable(parts) + '</section>' + costs + '</div></div>';
}

function receiptPage() {
  const ids = new Set(activeBuilds().map((build) => build.id));
  const rows = snapshot.receipts.map((receipt) => {
    const builds = snapshot.shares.filter((share) => share.receipt_id === receipt.id)
      .map((share) => snapshot.builds.find((build) => build.id === share.build_id)?.name).join(", ");
    return '<tr><td><button class="text-button part-name table-link" data-action="receipt" data-id="' + receipt.id + '">' +
      esc(receipt.reference) + '</button></td><td>' + esc(builds) + '</td><td>' + esc(receipt.date.slice(0, 10)) +
      '</td><td class="amount">' + money(receipt.charged) + '</td></tr>';
  }).join("");
  const canRecord = snapshot.parts.some((part) => ids.has(part.build_id) && part.selected && part.receipt_id == null);
  return '<div class="content">' + pageHeader("Receipts", canRecord
      ? '<button class="primary" data-action="new-receipt">Record receipt</button>' : '') +
    '<div class="panel">' + (rows ? '<table aria-label="Receipts"><thead><tr><th scope="col">Receipt</th><th scope="col">Builds</th><th scope="col">Recorded</th><th scope="col" class="amount">Total</th></tr></thead><tbody>' +
      rows + '</tbody></table>' : '<p class="empty">Recorded supplier receipts will appear here. Add a selected part to a build to get started.</p>') +
    '</div></div>';
}

function trashPage() {
  const rows = snapshot.builds.filter((build) => build.deleted_at != null).map((build) =>
    '<tr><td class="part-name">' + esc(build.name) + '</td><td>' + esc(build.deleted_at.slice(0, 10)) +
    '</td><td class="row-controls"><button class="text-button" data-action="restore-build" data-id="' + build.id +
    '">Restore</button></td></tr>'
  ).join("");
  return '<div class="content">' + pageHeader("Trash") + '<div class="panel">' + (rows
    ? '<table aria-label="Deleted builds"><thead><tr><th scope="col">Name</th><th scope="col">Deleted</th>' +
      '<th scope="col" aria-label="Actions"></th></tr></thead><tbody>' + rows + '</tbody></table>'
    : '<p class="empty">No deleted builds.</p>') + '</div></div>';
}

function field(name, label, value = "", attrs = "") {
  return '<label>' + esc(label) + '<input name="' + name + '" value="' + esc(value) + '" ' + attrs + '></label>';
}

function openEditor(title, body, actions, large = false) {
  editor.classList.toggle("wide", large);
  editor.innerHTML = '<form><header class="dialog-head"><h2 id="dialog-title">' + esc(title) +
    '</h2><button class="text-button" type="button" data-close aria-label="Close">✕</button></header>' +
    '<div class="dialog-body">' + body + '<p class="error" role="alert" hidden></p></div>' +
    '<footer class="dialog-actions">' + actions + '</footer></form>';
  editor.setAttribute("aria-labelledby", "dialog-title");
  if (!editor.open) editor.showModal();
  const form = $("form", editor);
  $("[data-close]", form).onclick = () => editor.close();
  $("[data-cancel]", form)?.addEventListener("click", () => editor.close());
  return form;
}
function confirmRemoval(title, description, action) {
  $("#confirmation-title").textContent = title;
  $("#confirmation-description").textContent = description;
  $('[value="remove"]', confirmation).textContent = action;
  confirmation.returnValue = "cancel";
  confirmation.showModal();
  return new Promise((resolve) => {
    confirmation.addEventListener("close", () => resolve(confirmation.returnValue === "remove"), { once: true });
  });
}

const actions = (label, extra = "") => extra + '<div class="action-group"><button type="button" class="secondary" data-cancel>Cancel</button><button class="primary">' + label + '</button></div>';

async function task(form, run) {
  if (form.dataset.busy) return;
  form.dataset.busy = "true";
  const error = $(".error", form);
  error.hidden = true;
  try {
    await run();
  } catch (reason) {
    error.textContent = reason.message;
    error.hidden = false;
    error.scrollIntoView({ block: "nearest" });
  } finally {
    delete form.dataset.busy;
  }
}

function buildEditor(build) {
  const form = openEditor(build ? "Rename build" : "New build",
    field("name", "Build name", build?.name, "required maxlength=100 autofocus") +
      (build ? "" : field("total", "All-in total (USD)", "", 'inputmode=decimal placeholder="Optional"')), actions("Save build"));
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      const id = await invoke("save_build", {
        id: build?.id ?? null, name: form.elements.name.value, total: form.elements.total?.value ?? null,
      });
      await refresh(id);
      editor.close();
      announce("Build saved");
    });
  };
}

function duplicateBuildEditor(build) {
  const suggested = Array.from(build.name).slice(0, 95).join("") + " copy";
  const form = openEditor("Duplicate as plan",
    field("name", "New build name", suggested, "required maxlength=100 autofocus") +
    '<p class="muted">Copies parts, variants, listing links, and estimates. The new build starts with no recorded spend.</p>',
    actions("Create plan"));
  form.elements.name.select();
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      const id = await invoke("duplicate_build", { id: build.id, name: form.elements.name.value });
      await refresh(id);
      editor.close();
      announce("Build plan duplicated");
    });
  };
}

function listingPriceEditor(part) {
  const form = openEditor("Price history",
    '<div><strong>' + esc(part.name) + '</strong>' + (part.variant ? '<p class="muted">' + esc(part.variant) + '</p>' : '') +
    '<button type="button" class="text-button" data-open-listing>Open listing</button></div>' +
    field("price", "Observed unit price (USD)", "", 'required inputmode=decimal autofocus placeholder="0.00"') +
    '<div class="price-history" data-history aria-live="polite"></div>',
    actions("Log price"));
  const history = $("[data-history]", form);
  async function loadHistory() {
    const prices = await invoke("listing_prices", { part_id: part.id });
    history.innerHTML = prices.length ? '<table aria-label="Listing price observations"><thead><tr>' +
      '<th scope="col">Observed</th><th scope="col" class="amount">Unit price</th></tr></thead><tbody>' +
      prices.map((entry) => '<tr><td>' + esc(new Date(entry.observed_at.replace(" ", "T") + "Z").toLocaleString(undefined, {
        dateStyle: "medium", timeStyle: "short"
      })) + '</td><td class="amount">' + money(entry.price) + '</td></tr>').join("") +
      '</tbody></table>' : '<p class="empty">No prices logged for this listing and variant.</p>';
  }
  task(form, loadHistory);
  $("[data-open-listing]", form).onclick = () => {
    invoke("open_link", { link: part.link }).catch((error) => announce(error.message));
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      await invoke("log_listing_price", { part_id: part.id, price: form.elements.price.value });
      form.elements.price.value = "";
      await loadHistory();
      form.elements.price.focus();
      announce("Listing price logged");
    });
  };
}

function partChargeFields(part) {
  return '<div class="fields">' +
    field("shipping_paid", "Part shipping (USD)", decimal(part?.shipping_paid), 'inputmode=decimal placeholder="Optional"') +
    field("tax_paid", "Part tax (USD)", decimal(part?.tax_paid), 'inputmode=decimal placeholder="Optional"') +
    '</div><div>' +
    field("price_adjustment", "Price adjustment (USD)", decimal(part?.price_adjustment), 'placeholder="e.g. -1.25" aria-describedby="part-adjustment-note"') +
    '<p class="cost-note" id="part-adjustment-note">Use a negative amount for discounts like coins.</p></div>';
}

function partChargesEditor(part) {
  const form = openEditor("Part charges", '<p><strong>' + esc(part.name) + '</strong></p>' +
    partChargeFields(part) + '<p class="muted">Add charges for this part that aren’t included on its saved receipt.</p>',
    actions("Save charges"));
  form.elements.shipping_paid.focus();
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      await invoke("set_part_charges", { id: part.id, ...Object.fromEntries(new FormData(form)) });
      await refresh();
      editor.close();
      announce("Part charges saved");
    });
  };
}

function partEditor(part) {
  const buildId = typeof page === "number" ? page : null;
  const quantity = field("quantity", "Quantity", part?.quantity ?? 1, 'inputmode=numeric pattern="[0-9]{1,3}" maxlength=3 required');
  const options = buildId == null ? quantity : '<details' +
    (part && (part.slot || part.quantity !== 1 || !part.selected) ? ' open' : '') +
    '><summary><span class="show-options">Show quantity and alternatives</span><span class="hide-options">Hide quantity and alternatives</span></summary><div class="fields">' +
    quantity + field("slot", "Option group", part?.slot, 'maxlength=60 placeholder="Optional"') +
    '</div><label class="checkbox"><input name="selected" type="checkbox" ' +
    ((part?.selected ?? true) ? "checked" : "") + '> Include in build</label></details>';
  const form = openEditor(part ? "Edit part" : "Add a part",
    field("name", "Part name", part?.name, 'required maxlength=140 autofocus placeholder="e.g. 38 mm field case"') +
    '<div class="fields">' +
    field("paid", "Part price (USD)", decimal(part?.paid), 'inputmode=decimal placeholder="Before shipping and tax"') +
    field("estimate", "Estimate (USD)", decimal(part?.estimate), 'inputmode=decimal placeholder="Optional"') +
    '</div>' + partChargeFields(part) + field("link", "Listing link", part?.link, 'maxlength=3000 placeholder="https://…"') +
    field("variant", "Variant", part?.variant, 'maxlength=150') + options,
    actions("Save part", part ? '<button class="danger" type="button" data-delete>Remove part</button>' : ''));
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      const data = Object.fromEntries(new FormData(form));
      await invoke("save_part", { part: {
        ...data, id: part?.id ?? null, build_id: buildId, slot: data.slot ?? "",
        quantity: Number(data.quantity), selected: form.elements.selected?.checked ?? true,
      } });
      await refresh();
      editor.close();
      announce("Part saved");
    });
  };
  if (part) $("[data-delete]", form).onclick = async () => {
    const hasCost = partAmounts(part).some((amount) => amount != null);
    const removed = hasCost ? part.name + " and its recorded cost" : part.name;
    if (!await confirmRemoval("Remove part?", removed + " will be removed.", "Remove part")) return;
    task(form, async () => {
      await invoke("delete_part", { id: part.id });
      await refresh();
      editor.close();
      announce("Part removed");
    });
  };
}

function assignPartEditor(part) {
  const builds = activeBuilds().map((build) => '<option value="' + build.id + '">' + esc(build.name) + '</option>').join("");
  const form = openEditor("Assign to build", '<p><strong>' + esc(part.name) + '</strong></p>' +
    '<label>Build<select name="build_id" required autofocus><option value="">Choose a build</option>' + builds + '</select></label>',
    actions("Assign part"));
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      const buildId = Number(form.elements.build_id.value);
      await invoke("assign_part", { id: part.id, build_id: buildId });
      const build = snapshot.builds.find((item) => item.id === buildId);
      await refresh();
      editor.close();
      announce("Part assigned to " + build.name);
    });
  };
}

function receiptEditor(receipt) {
  const ids = new Set(activeBuilds().map((build) => build.id));
  const eligible = snapshot.parts.filter((part) => part.selected && (
    (receipt && part.receipt_id === receipt.id) || (ids.has(part.build_id) && part.receipt_id == null)
  ));
  const byBuild = new Map();
  for (const part of eligible) {
    if (!byBuild.has(part.build_id)) byBuild.set(part.build_id, []);
    byBuild.get(part.build_id).push(part);
  }

  const groups = snapshot.builds.filter((build) => byBuild.has(build.id)).map((build) =>
    '<section class="receipt-group" aria-label="' + esc(build.name) + '"><h3>' + esc(build.name) + '</h3>' +
    byBuild.get(build.id).map((part) => {
      const selected = receipt && part.receipt_id === receipt.id;
      const label = part.name + (part.variant ? " · " + part.variant : "") +
        (part.quantity > 1 ? " × " + part.quantity : "");
      return '<div class="receipt-line" data-part="' + part.id + '" data-saved="' + decimal(part.paid) + '">' +
        '<label class="checkbox"><input type="checkbox" data-choice ' + (selected ? 'checked' : '') +
        '><span>' + esc(label) + '</span></label>' +
        '<span class="receipt-saved amount"' + (selected ? ' hidden' : '') + '>' + money(part.paid) + '</span>' +
        '<input class="receipt-paid" data-paid inputmode="decimal" aria-label="' + esc("Paid for " + label) +
        '" placeholder="Amount paid" value="' + decimal(part.paid) + '"' + (selected ? '' : ' hidden disabled') + '></div>';
    }).join("") + '</section>'
  ).join("");

  const form = openEditor(receipt ? "Edit receipt" : "Record receipt",
    field("reference", "Supplier or order reference", receipt?.reference, 'required maxlength=140 autofocus placeholder="e.g. AliExpress order 123"') +
    '<div class="receipt-picker" role="group" aria-label="Parts on this order">' + groups + '</div>' +
    '<details class="receipt-options"><summary>Order adjustments and total check</summary>' +
    '<div class="fields four">' + field("shipping", "Shipping", decimal(receipt?.shipping || null), 'inputmode=decimal placeholder="0.00"') +
    field("tax", "Tax", decimal(receipt?.tax || null), 'inputmode=decimal placeholder="0.00"') +
    field("discount", "Discount", decimal(receipt?.discount || null), 'inputmode=decimal placeholder="0.00"') +
    field("charged", "Check against charged amount", "", 'inputmode=decimal placeholder="Optional"') + '</div>' +
    '<p class="muted receipt-note">Enter order charges here if they aren’t already recorded on a build or part.</p>' +
    '<button type="button" class="text-button" data-review>Review split</button><div class="split"></div></details>',
    actions("Save receipt", '<div class="receipt-footer"><output data-order-total aria-live="polite">Receipt total —</output>' +
      (receipt ? '<button class="danger" type="button" data-delete>Remove receipt</button>' : '') + '</div>'), true);

  const split = $(".split", form);
  const orderTotal = $("[data-order-total]", form);
  let previewRevision = 0;
  let previewTimer;

  function showSplit(shares) {
    split.innerHTML = '<table aria-label="Split adjustments"><thead><tr><th>Build</th><th>Shipping</th><th>Tax</th><th>Discount</th><th>Build cost</th></tr></thead><tbody>' +
      shares.map((share) => '<tr data-share="' + share.build_id + '"><td class="part-name">' + esc(
        share.name ?? snapshot.builds.find((build) => build.id === share.build_id)?.name
      ) + '</td>' + ["shipping", "tax", "discount"].map((type) =>
        '<td><input aria-label="' + type + '" data-amount="' + type + '" inputmode="decimal" value="' +
        decimal(share[type]) + '"></td>').join("") + '<td class="amount" data-total>' + money(share.total) + '</td></tr>'
      ).join("") + '</tbody></table>';
  }

  function payload() {
    const shareRows = [...split.querySelectorAll("[data-share]")];
    return {
      id: receipt?.id ?? null,
      reference: form.elements.reference.value,
      charged: form.elements.charged.value,
      shipping: form.elements.shipping.value,
      tax: form.elements.tax.value,
      discount: form.elements.discount.value,
      lines: [...form.querySelectorAll("[data-choice]:checked")].map((choice) => {
        const row = choice.closest("[data-part]");
        const paid = $("[data-paid]", row).value;
        return { part_id: Number(row.dataset.part), paid: paid === row.dataset.saved ? "" : paid };
      }),
      shares: shareRows.length ? shareRows.map((row) => ({
        build_id: Number(row.dataset.share),
        shipping: $('[data-amount="shipping"]', row).value,
        tax: $('[data-amount="tax"]', row).value,
        discount: $('[data-amount="discount"]', row).value,
      })) : null,
    };
  }

  function updateTotal(shares) {
    orderTotal.textContent = "Receipt total " + money(sum(shares, (share) => share.total));
    for (const share of shares) {
      const displayed = $('[data-share="' + share.build_id + '"] [data-total]', split);
      if (displayed) displayed.textContent = money(share.total);
    }
  }

  function schedulePreview() {
    clearTimeout(previewTimer);
    const revision = ++previewRevision;
    const draft = payload();
    orderTotal.textContent = "Receipt total —";
    for (const displayed of split.querySelectorAll("[data-total]")) displayed.textContent = "—";
    if (!draft.lines.length) return;
    previewTimer = setTimeout(async () => {
      if (!form.isConnected || !editor.open) return;
      try {
        const shares = await invoke("preview_receipt", { receipt: draft });
        if (revision === previewRevision) updateTotal(shares);
      } catch {
        // Incomplete drafts have no total yet. Saving or reviewing shows the validation error.
      }
    }, 150);
  }

  if (receipt) {
    const shares = snapshot.shares.filter((share) => share.receipt_id === receipt.id);
    showSplit(shares);
    updateTotal(shares);
  }

  form.oninput = (event) => {
    const input = event.target;
    if (input.name === "reference") return;
    if (input.hasAttribute("data-choice")) {
      const row = input.closest("[data-part]");
      const paid = $("[data-paid]", row);
      paid.hidden = paid.disabled = !input.checked;
      $(".receipt-saved", row).hidden = input.checked;
    }
    if (!input.hasAttribute("data-amount") && input.name !== "charged") split.replaceChildren();
    schedulePreview();
  };

  $("[data-review]", form).onclick = () => {
    task(form, async () => {
      const shares = await invoke("preview_receipt", { receipt: payload() });
      showSplit(shares);
      updateTotal(shares);
    });
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    task(form, async () => {
      await invoke("save_receipt", { receipt: payload() });
      await refresh();
      editor.close();
      announce("Receipt saved");
    });
  };
  if (receipt) $("[data-delete]", form).onclick = async () => {
    if (!await confirmRemoval("Remove receipt?", "Order adjustments will be removed. The prices paid for individual parts will stay on their builds.", "Remove receipt")) return;
    task(form, async () => {
      await invoke("delete_receipt", { id: receipt.id });
      await refresh();
      editor.close();
      announce("Receipt removed");
    });
  };
}

$("#new-build").onclick = () => buildEditor();
$("#home-nav").onclick = () => navigate("home");
$("#parts-nav").onclick = () => navigate("parts");
$("#trash-nav").onclick = () => navigate("trash");
$("#build-list").onclick = (event) => {
  const button = event.target.closest("[data-build]");
  if (button) navigate(Number(button.dataset.build));
};
$("#receipts-nav").onclick = () => navigate("receipts");
$("#backup").onclick = async (event) => {
  const button = event.currentTarget;
  button.disabled = true;
  try {
    if (await invoke("backup")) announce("Backup exported");
  } catch (error) {
    announce(error.message);
  } finally {
    button.disabled = false;
  }
};
$("#restore").onclick = async (event) => {
  const button = event.currentTarget;
  button.disabled = true;
  try {
    const recoveryPath = await invoke("restore");
    if (!recoveryPath) return;
    await refresh("home");
    openEditor("Backup restored",
      '<p>Your previous records are saved in this recovery copy:</p><p class="recovery-path">' + esc(recoveryPath) + '</p>',
      '<button type="button" class="primary" data-cancel>Done</button>');
  } catch (error) {
    announce(error.message);
  } finally {
    button.disabled = false;
  }
};
workspace.onsubmit = (event) => {
  const form = event.target;
  const type = form.dataset.form;
  if (!type) return;
  event.preventDefault();
  const route = page;
  const buildId = typeof route === "number" ? route : null;
  const values = Object.fromEntries(new FormData(form));

  task(form, async () => {
    if (type === "costs") {
      await invoke("set_build_costs", { id: buildId, ...values });
    } else {
      await invoke("save_part", { part: {
        build_id: buildId, name: values.name, paid: values.paid,
        variant: "", link: "", slot: "", quantity: 1, estimate: "", selected: true,
      } });
    }

    // Refresh both amounts from stored data and retain anything typed in the other form.
    const other = type === "costs" ? "part" : "costs";
    const otherForm = page === route ? $('[data-form="' + other + '"]', workspace) : null;
    const draft = otherForm ? new FormData(otherForm) : null;
    await refresh();
    if (page === route) {
      if (draft) {
        const otherForm = $('[data-form="' + other + '"]', workspace);
        for (const [name, value] of draft) otherForm.elements[name].value = value;
      }
      if (type === "part") $('[data-form="part"] [name="name"]', workspace).focus({ preventScroll: true });
    }
    announce(type === "costs" ? "Build costs saved" : "Part added");
  });
};

workspace.oninput = (event) => {
  if (!event.target.matches("[data-build-search]")) return;
  const query = event.target.value.trim().toLocaleLowerCase();
  let found = false;
  for (const row of workspace.querySelectorAll(".build-table tbody tr")) {
    row.hidden = !row.cells[0].textContent.toLocaleLowerCase().includes(query);
    if (!row.hidden) found = true;
  }
  $("[data-no-builds]", workspace).hidden = found;
};

async function changeBuildDeletion(button, build, deleting) {
  button.disabled = true;
  try {
    if (deleting && !await confirmRemoval("Delete build?",
      build.name + " will move to Trash. You can restore it later.", "Delete build")) return;
    await invoke(deleting ? "delete_build" : "restore_build", { id: build.id });
    await refresh();
    $("h1", workspace)?.focus();
    announce(deleting ? "Build moved to Trash" : "Build restored");
  } catch (error) {
    announce(error.message);
  } finally {
    button.disabled = false;
  }
}

workspace.onclick = (event) => {
  const target = event.target.closest("[data-action]");
  if (!target) return;
  const id = Number(target.dataset.id);
  switch (target.dataset.action) {
    case "open-build": navigate(id); break;
    case "rename": buildEditor(snapshot.builds.find((build) => build.id === page)); break;
    case "duplicate-build": duplicateBuildEditor(snapshot.builds.find((build) => build.id === page)); break;
    case "delete-build": changeBuildDeletion(target, activeBuilds().find((build) => build.id === page), true); break;
    case "restore-build": changeBuildDeletion(target, snapshot.builds.find((build) => build.id === id), false); break;
    case "add-part": partEditor(); break;
    case "edit-part": partEditor(snapshot.parts.find((part) => part.id === id)); break;
    case "assign-part": assignPartEditor(snapshot.parts.find((part) => part.id === id)); break;
    case "part-charges": partChargesEditor(snapshot.parts.find((part) => part.id === id)); break;
    case "listing": invoke("open_link", { link: snapshot.parts.find((part) => part.id === id).link }).catch((error) => announce(error.message)); break;
    case "listing-prices": listingPriceEditor(snapshot.parts.find((part) => part.id === id)); break;
    case "new-receipt": receiptEditor(); break;
    case "receipt": receiptEditor(snapshot.receipts.find((receipt) => receipt.id === id)); break;
  }
};

refresh().catch((error) => {
  workspace.textContent = error.message;
});
