// The browser accounts for every server frame in docs/protocol-frames.json:
// onFrame dispatches on it, or WEB_FRAME_HANDLING records why it is ignored.
// It reads the table and onFrame from the page the server actually serves.
const fs = require("node:fs");
const path = require("node:path");
const { test, expect } = require("@playwright/test");

const ROOT = path.join(__dirname, "..", "..");
const LIST = JSON.parse(fs.readFileSync(path.join(ROOT, "docs/protocol-frames.json"), "utf8"));

test("every server frame is handled or deliberately ignored", async ({ page }) => {
  await page.goto("/");
  const { table, source, owned } = await page.evaluate(() => ({
    table: WEB_FRAME_HANDLING,
    source: onFrame.toString(),
    // Frames a module owns whole: onFrame hands them over through this table.
    owned: Object.keys(OWNED_FRAMES),
  }));
  // Every frame the server sends; a frame the server does not send yet may be
  // listed only if docs/protocol-frames.json names it under not_sent_yet.
  const server = Object.keys(LIST.server_frames).sort();
  expect(Object.keys(table).filter((tag) => tag in LIST.server_frames).sort()).toEqual(server);
  for (const tag of Object.keys(table)) {
    if (!(tag in LIST.server_frames)) expect(Object.keys(LIST.not_sent_yet), tag).toContain(tag);
  }
  for (const [tag, decision] of Object.entries(table)) {
    if (decision === "handled") continue;
    expect(decision, tag).toMatch(/^ignored: .{10,}/);
  }
  const dispatched = new Set([...source.matchAll(/\bf\.t === "([a-z_]+)"/g)].map((m) => m[1]));
  expect(source).toContain("OWNED_FRAMES");
  for (const tag of owned) dispatched.add(tag);
  const handled = Object.keys(table).filter((tag) => table[tag] === "handled");
  for (const tag of handled) expect(dispatched.has(tag), `onFrame never compares ${tag}`).toBe(true);
  for (const tag of dispatched) expect(tag in table, `onFrame dispatches on unlisted ${tag}`).toBe(true);
});

test("the browser sends only listed client frames", () => {
  const sent = new Set();
  for (const file of fs.readdirSync(path.join(ROOT, "web/assets"))) {
    if (!file.endsWith(".js")) continue;
    const source = fs.readFileSync(path.join(ROOT, "web/assets", file), "utf8");
    for (const m of source.matchAll(/\.send\(JSON\.stringify\(\{\s*t:\s*"([a-z_]+)"/g)) sent.add(m[1]);
  }
  expect(sent.size).toBeGreaterThan(0);
  for (const tag of sent) expect(Object.keys(LIST.client_frames), tag).toContain(tag);
});

// The call channel has its own lists: its frames never travel on a loca's
// socket, and audiocall.js is the only code that reads or sends them.
test("the call panel handles every frame of the call channel and sends only its listed frames", () => {
  const source = fs.readFileSync(path.join(ROOT, "web/assets/audiocall.js"), "utf8");
  const listed = (section) => Object.keys(LIST[section]).filter((tag) => !tag.startsWith("$")).sort();
  const compared = new Set([...source.matchAll(/\bframe\.t === "([a-z_]+)"/g)].map((m) => m[1]));
  for (const group of source.matchAll(/\[([^\]]+)\]\.includes\(frame\.t\)/g)) {
    for (const m of group[1].matchAll(/"([a-z_]+)"/g)) compared.add(m[1]);
  }
  expect([...compared].sort()).toEqual(listed("audio_server_frames"));
  const sent = new Set();
  for (const call of source.matchAll(/\bsend\(\{\s*t:([^,]+),/g)) {
    for (const m of call[1].matchAll(/"([a-z_]+)"/g)) sent.add(m[1]);
  }
  expect([...sent].sort()).toEqual(listed("audio_client_frames"));
  // No tag of the channel is one a loca's socket dispatches on.
  for (const tag of listed("audio_server_frames")) expect(tag in LIST.server_frames, tag).toBe(false);
});

// The line of a call that connected is told apart by its text; the list of
// texts is the server's too (crates/server/tests/protocol_frames.rs).
test("the web client reads the call line texts as the server writes them", async ({ page }) => {
  await page.goto("/");
  const { talked, not_talked: notTalked, missed } = LIST.call_line_texts;
  const out = await page.evaluate(([talked, notTalked, missed]) => ({
    talked: talked.map(text => callSignals.talkedLine({ kind: "call", text })),
    notTalked: notTalked.map(text => callSignals.talkedLine({ kind: "call", text })),
    // Anyone may type those words: only the server's kind counts.
    said: talked.map(text => callSignals.talkedLine({ kind: "say", text })),
    // Missed call: the unanswered line, and no other call line.
    missed: [missed, ...talked, ...notTalked].filter(text => callSignals.missedLine({ kind: "call", text })),
    missedSaid: callSignals.missedLine({ kind: "say", text: missed }),
  }), [Object.values(talked), notTalked, missed]);
  expect(out.talked.every(Boolean)).toBe(true);
  expect(out.notTalked.some(Boolean)).toBe(false);
  expect(out.said.some(Boolean)).toBe(false);
  expect(out.missed).toEqual([missed, missed]);
  expect(out.missedSaid).toBe(false);
});
