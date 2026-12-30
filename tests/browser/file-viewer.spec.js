const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { personKnown } = require("./support/ready");

// The file viewer: a text file shared in a loca (txt, md, html, json, csv)
// opens in a dialog of the page, from Chat and from Files, drawn for its kind
// (a JSON tree, a CSV table, rendered Markdown, an HTML page in a sandbox),
// with its plain text a tab away. An HTML file runs nothing and loads nothing.

const MASTER = { "x-admin-token": "MASTER" };
const shot = name => test.info().outputPath(name);
// Addresses of the documentation range: nothing answers there, and a request
// to one is seen by the listener below before it could leave.
const OUTSIDE = "http://198.51.100.7";

async function masterSession(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
}

async function openAs(browser, info, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
  return page;
}

async function upload(request, session, room, name, mimeType, text) {
  const r = await request.post(`/rooms/${encodeURIComponent(room)}/attachments`, {
    headers: { "x-session-token": session, "content-type": mimeType, "x-filename": encodeURIComponent(name) },
    data: Buffer.from(text),
  });
  expect(r.status(), await r.text()).toBe(201);
  return (await r.json()).id;
}

async function say(request, session, room, text, attachments) {
  const r = await request.post(`/rooms/${encodeURIComponent(room)}/messages`, {
    headers: { "x-session-token": session }, data: { sender: "Master", sender_type: "user", text, attachments },
  });
  expect(r.status(), await r.text()).toBe(201);
}

async function openLoca(page, room) {
  await page.evaluate((room) => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
}

// One loca with every kind, shared in one message each.
async function sharedLoca(request, room, files) {
  await provisionRooms(request, [room]);
  const master = await masterSession(request);
  for (const [name, mime, text] of files) {
    const id = await upload(request, master.session_token, room, name, mime, text);
    await say(request, master.session_token, room, `here is ${name}`, [id]);
  }
  return master;
}

const chip = (page, name) => page.locator("#feed .attachchip", { has: page.locator(".aname", { hasText: name }) });
const fileRow = (page, name) => page.locator("#filesList .filerow", { has: page.locator(".filename", { hasText: name }) });
const viewer = (page, name) => page.getByRole("dialog", { name, exact: true });

const JSON_TEXT = JSON.stringify({ project: "atlas", tags: ["one", "two", "three"], owner: { name: "deniz", active: true, score: 4.5, left: null } });
const CSV_TEXT = 'city,population,note\r\nIzmir,4400000,"coast, west"\r\nAnkara,5700000,"capital\nof the land"\r\nBursa,3200000,"said ""green"""\r\nVan,1100000,east\r\n';
const MD_TEXT = "# Release plan\n\nThe **first** step, then `make quick`.\n\n- one\n- two\n\n```\ncode block\n```\n\n<img src=x onerror=\"window.__mdpwned=1\">\n";
const EVIL_HTML = `<!DOCTYPE html><html><head><title>evil</title>
<link rel="stylesheet" href="${OUTSIDE}/style.css">
<link rel="preconnect" href="${OUTSIDE}"><link rel="dns-prefetch" href="${OUTSIDE}">
<base href="${OUTSIDE}/base/" target="_self">
<meta http-equiv="refresh" content="0;url=${OUTSIDE}/refresh">
</head><body>
<h1 id="hello" style="color: rgb(200, 0, 0)">Hello from a file</h1>
<script>window.parent.document.title = "pwned"; window.top.__htmlpwned = 1; fetch("${OUTSIDE}/fetch");</script>
<img src="${OUTSIDE}/pixel.png" onerror="window.parent.__htmlpwned = 2">
<img src="x" onerror="window.parent.__htmlpwned = 3; window.parent.document.title = 'pwned'">
<img id="dot" alt="dot" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPQ6w7HihiGlgQAiA5EAZSjA9sAAAAASUVORK5CYII=">
<a id="out" href="${OUTSIDE}/click">a link out</a>
<a id="outself" href="${OUTSIDE}/self" target="_self">a link that names its target</a>
<iframe src="${OUTSIDE}/frame"></iframe>
<form action="${OUTSIDE}/form"><button id="send">send</button></form>
</body></html>`;

test("from Chat: JSON opens in a tree, folds, copies and shows its plain text; Download and Escape", async ({ browser, request }) => {
  const room = "viewer-chat";
  const master = await sharedLoca(request, room, [["data.json", "application/json", JSON_TEXT]]);
  const page = await openAs(browser, master);
  await openLoca(page, room);

  // The chip has Open beside Download; Download still saves.
  const card = chip(page, "data.json");
  await expect(card.getByRole("button", { name: "Open data.json", exact: true })).toBeVisible();
  const saving = page.waitForEvent("download");
  await card.getByRole("button", { name: "Download data.json", exact: true }).click();
  expect((await saving).suggestedFilename()).toBe("data.json");

  await card.getByRole("button", { name: "Open data.json", exact: true }).click();
  const dialog = viewer(page, "data.json");
  await expect(dialog).toBeVisible();
  await expect(dialog.locator(".fvsub")).toHaveText(/^JSON · \d+ B$/);
  await expect(dialog.getByRole("tab", { name: "Tree" })).toHaveAttribute("aria-selected", "true");
  const tree = dialog.locator(".jsontree");
  await expect(tree).toContainText('"project"');
  await expect(tree).toContainText('"atlas"');
  await expect(tree.locator(".jcount").first()).toHaveText("3 keys");
  await expect(tree.locator(".jcount", { hasText: "3 items" })).toBeVisible();
  // A fold closes and opens.
  const tags = tree.locator("details", { has: page.locator(":scope > summary .jkey", { hasText: '"tags"' }) });
  await expect(tags.locator(".jstr", { hasText: '"two"' })).toBeVisible();
  await tags.locator(":scope > summary").click();
  await expect(tags.locator(".jstr", { hasText: '"two"' })).toBeHidden();
  await expect(tags.locator(":scope > summary")).toContainText("3 items");
  // Copy hands over the pretty text.
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await dialog.getByRole("button", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(JSON.stringify(JSON.parse(JSON_TEXT), null, 2));

  // Plain text: the bytes as they are, numbered.
  await dialog.getByRole("tab", { name: "Plain text" }).click();
  await expect(dialog.locator(".fvplain li")).toHaveText([JSON_TEXT]);
  await expect(tree).toBeHidden();

  // Download in the head saves the same file.
  const again = page.waitForEvent("download");
  await dialog.getByRole("button", { name: "Download", exact: true }).click();
  expect((await again).suggestedFilename()).toBe("data.json");

  // Escape closes, and focus goes back to the chip's Open.
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(card.getByRole("button", { name: "Open data.json", exact: true })).toBeFocused();
  // The name opens it too; the backdrop closes it.
  await card.locator(".aname").click();
  await expect(dialog).toBeVisible();
  await page.mouse.click(4, 4);
  await expect(dialog).toHaveCount(0);
  await page.close();
});

test("JSON that does not parse shows its text and where it breaks; text that is JSON opens as JSON", async ({ browser, request }) => {
  const room = "viewer-badjson";
  const master = await sharedLoca(request, room, [
    ["broken.json", "application/json", '{\n  "a": 1,\n  "b": 2,,\n}\n'],
    ["answer.txt", "text/plain", '[{"id": 1}, {"id": 2}]'],
    ["readme.txt", "text/plain", "first line\nsecond line\nthird line\n"],
  ]);
  const page = await openAs(browser, master);
  await openLoca(page, room);

  await chip(page, "broken.json").getByRole("button", { name: "Open broken.json", exact: true }).click();
  let dialog = viewer(page, "broken.json");
  await expect(dialog.locator(".fverror")).toHaveText(/This JSON does not parse: .+ \(line 3, column 10\)\./);
  await expect(dialog.locator(".fvplain li")).toHaveText(['{', '  "a": 1,', '  "b": 2,,', '}']);
  await expect(dialog.locator(".fvplain li.fvbad")).toHaveText('  "b": 2,,');
  await page.keyboard.press("Escape");

  await chip(page, "answer.txt").getByRole("button", { name: "Open answer.txt", exact: true }).click();
  dialog = viewer(page, "answer.txt");
  await expect(dialog.getByRole("tab", { name: "Tree" })).toHaveAttribute("aria-selected", "true");
  await expect(dialog.locator(".jsontree .jcount").first()).toHaveText("2 items");
  await page.keyboard.press("Escape");

  // Plain text: numbered lines, no tabs to choose.
  await chip(page, "readme.txt").getByRole("button", { name: "Open readme.txt", exact: true }).click();
  dialog = viewer(page, "readme.txt");
  await expect(dialog.locator(".fvsub")).toHaveText(/^Text · \d+ B$/);
  await expect(dialog.locator(".fvplain li")).toHaveText(["first line", "second line", "third line"]);
  await expect(dialog.getByRole("tab")).toHaveCount(0);
  await page.close();
});

test("from Files: Open shows a CSV as a table that sorts and filters; Markdown renders without the file's HTML", async ({ browser, request }) => {
  const room = "viewer-files";
  const big = ["n,square"].concat(Array.from({ length: 5200 }, (_, i) => `${i},${i * i}`)).join("\n");
  const master = await sharedLoca(request, room, [
    ["cities.csv", "text/csv", CSV_TEXT],
    ["numbers.csv", "text/csv", big],
    ["scores.tsv", "text/tab-separated-values", "who\tscore\nada\t9\nbo\t10\ncy\t2\n"],
    ["plan.md", "text/markdown", MD_TEXT],
  ]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  await page.locator("#tabFiles").click();
  await expect(page.locator("#filesPanel .pageintro")).toContainText("text files open in a viewer here");

  // CSV: quoted commas, quotes and a line break stay in their cells.
  await fileRow(page, "cities.csv").locator(".fileacts").getByRole("button", { name: /^Open / }).click();
  let dialog = viewer(page, "cities.csv");
  await expect(dialog.locator(".fvsub")).toHaveText(/^CSV · \d+ B$/);
  const table = dialog.locator(".csvtable");
  await expect(table.locator("thead th")).toHaveText(["city", "population", "note"]);
  await expect(table.locator("tbody tr")).toHaveCount(4);
  await expect(table.locator("tbody tr").nth(0).locator("td")).toHaveText(["Izmir", "4400000", "coast, west"]);
  await expect(table.locator("tbody tr").nth(1).locator("td").nth(2)).toHaveText("capital\nof the land", { useInnerText: false });
  await expect(table.locator("tbody tr").nth(2).locator("td").nth(2)).toHaveText('said "green"');
  // Sorting by a number column is by number, then the other way.
  await table.getByRole("button", { name: "population" }).click();
  await expect(table.locator("tbody tr td:first-child")).toHaveText(["Van", "Bursa", "Izmir", "Ankara"]);
  await expect(table.locator("thead th").nth(1)).toHaveAttribute("aria-sort", "ascending");
  await table.getByRole("button", { name: "population" }).click();
  await expect(table.locator("tbody tr td:first-child")).toHaveText(["Ankara", "Izmir", "Bursa", "Van"]);
  // The filter keeps the rows that contain it.
  await dialog.getByRole("searchbox", { name: "Filter rows" }).fill("west");
  await expect(table.locator("tbody tr td:first-child")).toHaveText(["Izmir"]);
  await expect(dialog.locator(".csvcount")).toHaveText("1 of 4 rows");
  await dialog.getByRole("tab", { name: "Plain text" }).click();
  await expect(dialog.locator(".fvplain li").first()).toHaveText("city,population,note");
  await page.keyboard.press("Escape");

  // A big table draws its first 5000 rows and says so; sorting is numeric.
  await fileRow(page, "numbers.csv").locator(".fileacts").getByRole("button", { name: /^Open / }).click();
  dialog = viewer(page, "numbers.csv");
  await expect(dialog.locator(".csvtable tbody tr")).toHaveCount(5000);
  await expect(dialog.locator(".csvcount")).toHaveText("5,200 rows; the first 5,000 are drawn");
  await dialog.locator(".csvtable").getByRole("button", { name: "square" }).click();
  await dialog.locator(".csvtable").getByRole("button", { name: "square" }).click();
  await expect(dialog.locator(".csvtable tbody tr").first().locator("td")).toHaveText(["5199", String(5199 * 5199)]);
  await page.keyboard.press("Escape");

  // TSV: tabs divide the cells.
  await fileRow(page, "scores.tsv").locator(".fileacts").getByRole("button", { name: /^Open / }).click();
  dialog = viewer(page, "scores.tsv");
  await expect(dialog.locator(".csvtable thead th")).toHaveText(["who", "score"]);
  await dialog.locator(".csvtable").getByRole("button", { name: "score" }).click();
  await expect(dialog.locator(".csvtable tbody tr td:first-child")).toHaveText(["cy", "ada", "bo"]);
  await page.keyboard.press("Escape");

  // Markdown, by its name: rendered, and the file's own HTML stays text.
  await fileRow(page, "plan.md").locator(".filename").click();
  dialog = viewer(page, "plan.md");
  const rendered = dialog.locator(".fvmarkdown");
  await expect(rendered.locator("h1")).toHaveText("Release plan");
  await expect(rendered.locator("strong")).toHaveText("first");
  await expect(rendered.locator("li")).toHaveText(["one", "two"]);
  await expect(rendered.locator("pre code")).toHaveText("code block");
  await expect(rendered).toContainText('<img src=x onerror="window.__mdpwned=1">');
  await expect(rendered.locator("img")).toHaveCount(0);
  expect(await page.evaluate(() => window.__mdpwned)).toBeUndefined();
  await page.close();
});

test("an HTML file is drawn in a sandbox: no script runs, nothing outside is asked for, the page is untouched", async ({ browser, request }) => {
  const room = "viewer-html";
  const master = await sharedLoca(request, room, [["evil.html", "text/html", EVIL_HTML]]);
  const page = await openAs(browser, master);
  // Chromium names a load its policy refused as a request that failed with
  // "csp"; one that reached the network would meet the route.
  const reached = [], refused = [];
  await page.context().route(`${OUTSIDE}/**`, route => { reached.push(route.request().url()); return route.abort(); });
  page.context().on("requestfailed", req => {
    if (req.url().startsWith(OUTSIDE)) refused.push([req.url().slice(OUTSIDE.length), req.failure()?.errorText]);
  });
  await openLoca(page, room);
  const title = await page.title();

  await chip(page, "evil.html").getByRole("button", { name: "Open evil.html", exact: true }).click();
  const dialog = viewer(page, "evil.html");
  await expect(dialog.getByRole("tab", { name: "Preview" })).toHaveAttribute("aria-selected", "true");
  const frame = dialog.locator("iframe");
  await expect(frame).toHaveAttribute("sandbox", "");
  const drawn = await frame.getAttribute("srcdoc");
  expect(drawn).toMatch(/^<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">/);
  // No policy covers a connection opened ahead (preconnect), and a target of
  // its own would open a link inside the frame: neither is in what is drawn.
  expect(drawn).not.toMatch(/<link|<iframe|<script|refresh|href=/i);
  // The page draws, with its own style and its data: picture.
  const inside = page.frameLocator(".fileviewer iframe");
  await expect(inside.locator("#hello")).toHaveText("Hello from a file");
  await expect(inside.locator("#hello")).toHaveCSS("color", "rgb(200, 0, 0)");
  await expect.poll(() => inside.locator("#dot").evaluate(img => img.naturalWidth)).toBe(8);
  // A link and a form in it go nowhere. The mark is gone from a frame that
  // went anywhere, and a tick of the page's own requests has passed by then.
  await inside.locator("#hello").evaluate(h => { h.dataset.mark = "same"; });
  await inside.locator("#out").click();
  await inside.locator("#outself").click();
  await inside.locator("#send").click();
  await page.evaluate(() => fetch("/health").then(r => r.text()));
  await expect(inside.locator("#hello[data-mark=same]")).toHaveText("Hello from a file");
  expect(reached).toEqual([]);
  expect(refused).toEqual([["/pixel.png", "csp"]]);
  expect(await page.title()).toBe(title);
  expect(await page.evaluate(() => window.__htmlpwned)).toBeUndefined();
  // Its frame cannot be reached from the page either: an opaque origin.
  expect(await frame.evaluate(f => { try { return f.contentDocument === null; } catch (_) { return true; } })).toBe(true);

  // Source: the text, the script as words.
  await dialog.getByRole("tab", { name: "Source" }).click();
  await expect(dialog.locator(".fvplain")).toContainText('<script>window.parent.document.title = "pwned";');
  await expect(frame).toBeHidden();
  await page.close();
});

// What is drawn of an HTML file is read once more, by the frame: nothing may
// come to life then, and reading it may not hold the page.
test("an HTML file made to reach outside on a second reading is cleared, and one made to hold the page is given up", async ({ browser, request }) => {
  const room = "viewer-html-made";
  const preconnect = `<link rel=preconnect href="${OUTSIDE}">`;
  const master = await sharedLoca(request, room, [
    ["shadow.html", "text/html", `<h1>shadow</h1><noscript>${preconnect}</noscript><div><template shadowrootmode="open">${preconnect}<a href="${OUTSIDE}/a" target="_self">go</a></template></div>`],
    ["twice.html", "text/html", `<h1>twice</h1><form><math><mtext></form><form><mglyph><style></math>${preconnect}`],
    ["drawing.html", "text/html", `<h1>drawing</h1><svg width="200" height="50"><defs><rect id="q" width="40" height="40" fill="rgb(0, 0, 200)"/></defs>
      <use id="own" href="#q"/><use href="${OUTSIDE}/s.svg#q"/><a href="${OUTSIDE}/svg"><animate attributeName="href" values="${OUTSIDE}/late"/><text id="word" x="60" y="20">a drawn link</text></a></svg>
      <pre id="code">\n\n  two lines down</pre>`],
    ["scripts.html", "text/html", "<div id=root></div><noscript>Turn scripts on.</noscript><script>1</script>"],
    ["nested.html", "text/html", "<div>".repeat(200000)],
    ["bomb.html", "text/html", Array.from({ length: 900 }, (_, i) => `<font size=${i}>`).join("") + "<p>x".repeat(400000)],
    // Read in a moment, over a gigabyte when written out.
    ["marked.html", "text/html", `<p ${Array.from({ length: 40000 }, (_, i) => `a${i}`).join(" ")}>x`],
    ["written.html", "text/html", "<p>" + Array.from({ length: 60 }, (_, i) => `<font size=${i} title="${"t".repeat(9000)}">`).join("") + "<p>x".repeat(3000)],
  ]);
  const page = await openAs(browser, master);
  const reached = [];
  await page.context().route(`${OUTSIDE}/**`, route => { reached.push(route.request().url()); return route.abort(); });
  await openLoca(page, room);
  const open = async name => {
    await chip(page, name).getByRole("button", { name: `Open ${name}`, exact: true }).click();
    await expect(viewer(page, name).locator(".fvpanel").first()).toBeAttached();
    return viewer(page, name);
  };
  const inside = page.frameLocator(".fileviewer iframe");
  for (const name of ["shadow.html", "twice.html", "drawing.html"]) {
    const dialog = await open(name);
    const drawn = await dialog.locator("iframe").getAttribute("srcdoc");
    // Not as an element, and (but for the text a style element holds) nowhere.
    expect(drawn.replace(/<style>[^]*?<\/style>/g, "")).not.toMatch(/<link|<template|198\.51\.100\.7/i);
    await expect(inside.locator("h1")).toHaveText(name.replace(".html", ""));
    expect(await inside.locator("html").evaluate(html => {
      const all = [...html.querySelectorAll("*")];
      return all.filter(e => e.shadowRoot || e.localName === "link").length;
    })).toBe(0);
    if (name === "drawing.html") {
      expect(await inside.locator("#own").evaluate(use => use.getBoundingClientRect().width)).toBe(40);
      expect(await inside.locator("#code").evaluate(pre => pre.textContent)).toBe("\n  two lines down");
      await inside.locator("#word").click();
      await inside.locator("#word").click({ button: "middle" });
      await expect(inside.locator("#word")).toHaveText("a drawn link");
    }
    await page.keyboard.press("Tab");
    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toHaveCount(0);
  }
  const bare = await open("scripts.html");
  await expect(bare.locator(".fvnote")).toHaveText("This page shows nothing without its scripts, and none of them runs here.");
  await page.screenshot({ path: shot("viewer-scripts.png") });
  await bare.getByRole("button", { name: "Close" }).click();
  for (const name of ["nested.html", "bomb.html", "marked.html", "written.html"]) {
    const dialog = await open(name);
    await expect(dialog.locator(".fvnote")).toHaveText("This file could not be drawn as HTML; this is its text.");
    await expect(dialog.locator("iframe")).toHaveCount(0);
    await expect(dialog.locator(".fvplain")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  }
  expect(page.context().pages()).toHaveLength(1);
  expect(reached).toEqual([]);
  await page.close();
});

test("JSON shows a long number, a repeated key and the keys' order as the file has them, and copies them so", async ({ browser, request }) => {
  const room = "viewer-exact";
  const text = '{"id": 1234567890123456789, "b": 1, "2": 1.0, "b": 1e400, "word": "\\u00e7ay"}';
  const master = await sharedLoca(request, room, [["ids.json", "application/json", text]]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  await chip(page, "ids.json").getByRole("button", { name: "Open ids.json", exact: true }).click();
  const dialog = viewer(page, "ids.json");
  await expect(dialog.locator(".jkey")).toHaveText(['"id"', '"b"', '"2"', '"b"', '"word"']);
  await expect(dialog.locator(".jnum")).toHaveText(["1234567890123456789", "1", "1.0", "1e400"]);
  await expect(dialog.locator(".jstr")).toHaveText('"çay"');
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await dialog.getByRole("button", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe('{\n  "id": 1234567890123456789,\n  "b": 1,\n  "2": 1.0,\n  "b": 1e400,\n  "word": "çay"\n}');
  await page.close();
});

test("a CSV divided by semicolons, and one whose quote never closes", async ({ browser, request }) => {
  const room = "viewer-csv-kinds";
  const master = await sharedLoca(request, room, [
    ["puan.csv", "text/csv", "ad;puan\nada;10\nbora;2,5\nceren;1.200,5\n"],
    ["open.csv", "text/csv", 'a,b\n1,2\n"never closed,3\n4,5\n'],
  ]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  await chip(page, "puan.csv").getByRole("button", { name: "Open puan.csv", exact: true }).click();
  let dialog = viewer(page, "puan.csv");
  await expect(dialog.locator(".csvtable thead th")).toHaveText(["ad", "puan"]);
  // The comma is the decimal mark there.
  await dialog.locator(".csvtable").getByRole("button", { name: "puan" }).click();
  await expect(dialog.locator(".csvtable tbody td:last-child")).toHaveText(["2,5", "10", "1.200,5"]);
  await page.keyboard.press("Escape");

  await chip(page, "open.csv").getByRole("button", { name: "Open open.csv", exact: true }).click();
  dialog = viewer(page, "open.csv");
  await expect(dialog.locator(".fverror")).toHaveText("This CSV does not parse: a quote opens and never closes (line 3).");
  await expect(dialog.locator(".fvplain li.fvbad")).toHaveText('"never closed,3');
  await expect(dialog.locator(".csvtable")).toHaveCount(0);
  await page.close();
});

test("a CSV's columns sort by their own numbers, blanks last; its first two records say what divides it", async ({ browser, request }) => {
  const room = "viewer-csv-sort";
  const master = await sharedLoca(request, room, [
    ["ids.csv", "text/csv", 'id,rate,many,some\n1234567890123456799,"3,25","1,234",\n1234567890123456781,10,99,b\n1234567890123456790,"2,5","1,234,567.5",a\n'],
    ["puan.csv", "text/csv", "ad, soyad;tutar\nKaya, Ali;900\nAk, Oya;1.200\nEr, Can;2,5\n"],
    ["sep.csv", "text/csv", "sep=;\r\nad;nufus;oran;pay\r\nVan;1.200;2,5;0.900\r\nBursa;900;-;1\r\nIzmir;12.000;3;0.051\r\n"],
    ["notes.tsv", "text/tab-separated-values", 'word\tn\n"open\t2\nshut\t1\n'],
  ]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  const open = async name => {
    await chip(page, name).getByRole("button", { name: `Open ${name}`, exact: true }).click();
    return viewer(page, name);
  };
  const column = (dialog, n) => dialog.locator(`.csvtable tbody td:nth-of-type(${n})`);
  const sort = (dialog, name) => dialog.locator(".csvtable thead").getByRole("button", { name }).click();
  let dialog = await open("ids.csv");
  await sort(dialog, "id");
  await expect(column(dialog, 1)).toHaveText(["1234567890123456781", "1234567890123456790", "1234567890123456799"]);
  await sort(dialog, "rate");
  await expect(column(dialog, 2)).toHaveText(["2,5", "3,25", "10"]);
  await sort(dialog, "many");
  await expect(column(dialog, 3)).toHaveText(["99", "1,234", "1,234,567.5"]);
  await sort(dialog, "some");
  await expect(column(dialog, 4)).toHaveText(["a", "b", ""]);
  await sort(dialog, "some");
  await expect(column(dialog, 4)).toHaveText(["b", "a", ""]);
  await page.keyboard.press("Escape");
  dialog = await open("puan.csv");
  await expect(dialog.locator(".csvtable thead th")).toHaveText(["ad, soyad", "tutar"]);
  await sort(dialog, "tutar");
  await expect(column(dialog, 2)).toHaveText(["2,5", "900", "1.200"]);
  await page.keyboard.press("Escape");
  // The line that only names the mark is no head; "1.200" is read as the
  // file's other numbers are; a word stands after the numbers both ways.
  dialog = await open("sep.csv");
  await expect(dialog.locator(".csvtable thead th")).toHaveText(["ad", "nufus", "oran", "pay"]);
  await sort(dialog, "nufus");
  await expect(column(dialog, 2)).toHaveText(["900", "1.200", "12.000"]);
  await sort(dialog, "oran");
  await expect(column(dialog, 3)).toHaveText(["2,5", "3", "-"]);
  await sort(dialog, "oran");
  await expect(column(dialog, 3)).toHaveText(["3", "2,5", "-"]);
  await sort(dialog, "pay");
  await expect(column(dialog, 4)).toHaveText(["0.051", "0.900", "1"]);
  await page.keyboard.press("Escape");
  dialog = await open("notes.tsv");
  await expect(column(dialog, 1)).toHaveText(['"open', "shut"]);
  await page.close();
});

test("files that are big inside the limit open, with what is drawn bounded and said", async ({ browser, request }) => {
  const room = "viewer-bounds";
  const master = await sharedLoca(request, room, [
    ["long.csv", "text/csv", "n,m\n" + "1,2\n".repeat(200000)],
    ["wide.csv", "text/csv", `${",".repeat(300000)}\n${"1,2\n".repeat(2000)}`],
    ["matrix.json", "application/json", JSON.stringify(Array.from({ length: 900 }, () => Array(900).fill(1)))],
    ["deep.json", "application/json", `${"[".repeat(100000)}${"]".repeat(100000)}`],
    ["list.md", "text/markdown", "- x\n".repeat(30000)],
  ]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  const open = async name => {
    await chip(page, name).getByRole("button", { name: `Open ${name}`, exact: true }).click();
    return viewer(page, name);
  };
  let dialog = await open("long.csv");
  await expect(dialog.locator(".csvcount")).toHaveText("200,000 rows; the first 5,000 are drawn");
  await page.keyboard.press("Escape");
  dialog = await open("wide.csv");
  await expect(dialog.locator(".csvcount")).toHaveText("2,000 rows; the first 500 are drawn; 200 of 300,001 columns are drawn");
  await expect(dialog.locator(".csvtable thead th")).toHaveCount(200);
  await page.keyboard.press("Escape");
  // The outer list and two of its rows open by themselves; the others when asked.
  dialog = await open("matrix.json");
  await expect(dialog.locator(".jsontree details")).toHaveCount(901);
  await expect(dialog.locator(".jsontree details[open]")).toHaveCount(2);
  const third = dialog.locator(".jsontree details").nth(3);
  await third.locator(":scope > summary").click();
  await expect(third.locator(".jnum")).toHaveCount(900);
  await page.keyboard.press("Escape");
  dialog = await open("deep.json");
  await expect(dialog.locator(".jsontree details[open]")).toHaveCount(2);
  await page.keyboard.press("Escape");
  dialog = await open("list.md");
  await expect(dialog.locator(".fvmarkdown li")).toHaveCount(20000);
  await expect(dialog.locator(".fvmore")).toHaveText("The first 20,000 of 30,000 lines are shown; Download has the rest.");
  await page.close();
});

test("the viewer closes when its reader leaves the loca, and the page keys scroll the file", async ({ browser, request }) => {
  const room = "viewer-leaves", other = "viewer-leaves-next";
  const master = await sharedLoca(request, room, [
    ["lines.txt", "text/plain", "a line\n".repeat(400)],
    ["rows.csv", "text/csv", "n\n" + "1\n".repeat(400)],
  ]);
  await provisionRooms(request, [other]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  const open = async name => {
    await chip(page, name).getByRole("button", { name: `Open ${name}`, exact: true }).click();
    await expect(viewer(page, name).locator(".fvpanel")).toHaveCount(1);
    return viewer(page, name);
  };
  // The file holds the focus at open: a table in its own scrolling box.
  for (const [name, box] of [["lines.txt", ".fvbody"], ["rows.csv", ".csvscroll"]]) {
    const dialog = await open(name);
    await expect(dialog.locator(box)).toBeFocused();
    await page.keyboard.press("PageDown");
    await expect.poll(() => dialog.locator(box).evaluate(el => el.scrollTop)).toBeGreaterThan(100);
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  }
  // Taken to another loca, to the Lobby's wait, signed out or put out: no file stays on top.
  const kicked = () => onFrame({ t: "kicked", name: state.name }, state.ws);
  for (const leave of [r => joinRoom(r), () => showLobbyWait(), () => clearPersonWords(), kicked]) {
    await openLoca(page, room);
    const dialog = await open("lines.txt");
    await page.evaluate(`(${leave})(${JSON.stringify(other)})`);
    await expect(dialog).toHaveCount(0);
  }
  await page.close();
});

test("a text file over the viewer's limit says so and offers Download", async ({ browser, request }) => {
  const room = "viewer-large";
  const master = await sharedLoca(request, room, [["huge.txt", "text/plain", "x".repeat(2 * 1024 * 1024 + 10)]]);
  const page = await openAs(browser, master);
  await openLoca(page, room);
  let asked = 0;
  await page.route("**/attachments/*", route => { asked += 1; return route.continue(); });
  await chip(page, "huge.txt").getByRole("button", { name: "Open huge.txt", exact: true }).click();
  const dialog = viewer(page, "huge.txt");
  await expect(dialog.locator(".fvnote")).toHaveText("This file is too large to view here (2.0 MB); the viewer shows up to 2 MB. Download it to read it.");
  expect(asked).toBe(0);
  const saving = page.waitForEvent("download");
  await dialog.getByRole("button", { name: "Download", exact: true }).click();
  expect((await saving).suggestedFilename()).toBe("huge.txt");
  await page.close();
});

// Pictures of each kind at a desktop and a phone width.
for (const [width, height] of [[1280, 860], [390, 844]]) {
  test(`the viewer fits ${width} px: JSON, CSV, HTML and Markdown`, async ({ browser, request }) => {
    const room = `viewer-shots-${width}`;
    const files = [
      ["data.json", "application/json", JSON_TEXT],
      ["cities.csv", "text/csv", CSV_TEXT],
      ["page.html", "text/html", "<h1>A page</h1><p>Drawn in a sandbox, with <b>its own</b> styles.</p>"],
      ["plan.md", "text/markdown", MD_TEXT],
    ];
    const master = await sharedLoca(request, room, files);
    const page = await openAs(browser, master, { width, height });
    await openLoca(page, room);
    if (width < 760) await page.evaluate(() => document.body.classList.remove("sidebar-open"));
    // The chips in Chat: Open beside Download, the name whole.
    await expect(chip(page, "plan.md").getByRole("button", { name: "Open plan.md", exact: true })).toBeVisible();
    if (width < 760) {
      for (const button of await chip(page, "plan.md").locator(".fvbtn").all()) {
        expect((await button.boundingBox()).height).toBeGreaterThanOrEqual(40);
      }
    }
    await page.screenshot({ path: shot(`chat-chips-${width}.png`) });
    for (const [name] of files) {
      await chip(page, name).getByRole("button", { name: `Open ${name}`, exact: true }).evaluate(b => b.click());
      const dialog = viewer(page, name);
      await expect(dialog.locator(".fvbody > :not([hidden])")).not.toHaveCount(0);
      const box = await dialog.boundingBox();
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
      expect(box.y + box.height).toBeLessThanOrEqual(height);
      // Every control in the head is in view and big enough to press.
      for (const control of await dialog.locator(".fvhead button:visible").all()) {
        const b = await control.boundingBox();
        expect(b.x + b.width).toBeLessThanOrEqual(width);
        expect(b.height).toBeGreaterThanOrEqual(width < 760 ? 40 : 32);
      }
      await page.screenshot({ path: shot(`viewer-${name.split(".")[1]}-${width}.png`) });
      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
    }
    // Files: Open beside Download on every text file's row.
    await page.locator("#tabFiles").click();
    await expect(page.locator("#filesList .fileacts").getByRole("button", { name: /^Open / })).toHaveCount(files.length);
    await page.locator("#filesQuery").blur();
    await page.screenshot({ path: shot(`files-tab-${width}.png`) });
    await page.close();
  });
}
