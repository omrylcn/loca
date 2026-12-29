// The browser accounts for every server frame in docs/protocol-frames.json:
// onFrame dispatches on it, or WEB_FRAME_HANDLING records why it is ignored.
// It reads the table and onFrame from the page the server actually serves.
const fs = require("node:fs");
const path = require("node:path");
const { test, expect } = require("./support/suite")(__filename);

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
// socket, and audiocall.js is the only code that reads or sends them (its
// callscreen.js says whose screen is shared), but for a Meeting's (every tag starting with "meeting"), which are meeting.js's.
const isMeeting = (tag) => tag.startsWith("meeting");
test("the call panel handles every frame of the call channel and sends only its listed frames", () => {
  const source = ["audiocall.js", "callscreen.js"].map((name) => fs.readFileSync(path.join(ROOT, "web/assets", name), "utf8")).join("\n");
  const listed = (section) => Object.keys(LIST[section]).filter((tag) => !tag.startsWith("$") && !isMeeting(tag)).sort();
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

// The Meeting's frames (the contract of docs/protocol.md "Meetings"): meeting.js
// takes every one the server sends, and hands those of a call into a meeting to
// meetingcall.js; which script reads and sends which is listed here.
const MEETING_SPOKEN = {
  "meeting.js": {
    reads: ["meetings", "meeting_roster", "meeting_joined", "meeting_offer", "meeting_reset", "meeting_muted_by", "meeting_left", "meeting_error",
      "meeting_available", "meeting_text", "meeting_screen_stopped", "meeting_screen_paused", "meeting_stage"],
    sends: ["meeting_join", "meeting_answer", "meeting_mute", "meeting_leave", "meeting_end", "meeting_resync", "meeting_hand", "meeting_hand_lower",
      "meeting_mute_person", "meeting_mute_all", "meeting_evict", "meeting_agent", "meeting_transcript", "meeting_leave_out", "meeting_screen_stop"],
  },
  "meetingcall.js": {
    reads: ["meeting_callable", "meeting_call_state", "meeting_ring", "meeting_ring_ended", "meeting_call_accepted", "meeting_error"],
    sends: ["meeting_callable", "meeting_call", "meeting_call_cancel", "meeting_call_accept", "meeting_call_decline"],
  },
  "meetingscreen.js": { reads: [], sends: ["meeting_screen"] },
  "meetingstage.js": { reads: [], sends: ["meeting_stage_give", "meeting_stage_take"] },
  "meetingvoice.js": { reads: ["meeting_voice", "meeting_error"], sends: ["meeting_voice_heard", "meeting_voice_talk", "meeting_voice_stop", "meeting_voice_word"] },
};
function meetingSource(file) {
  const source = fs.readFileSync(path.join(ROOT, "web/assets", file), "utf8");
  const handled = /const FRAMES = \{([^}]*)\}/.exec(source)?.[1] || "";
  const tags = (...found) => [...new Set(found.flatMap((all) => [...all]).map((m) => m[1]))].sort();
  return {
    reads: tags(source.matchAll(/\bframe\.t === "(meeting[a-z_]*)"/g), handled.matchAll(/\b(meeting[a-z_]*):/g)),
    sends: tags(source.matchAll(/\{ t: "(meeting[a-z_]*)"/g)),
  };
}
test("each of the Meeting's scripts reads and sends the frames listed for it, and no other script speaks one", () => {
  for (const [file, { reads, sends }] of Object.entries(MEETING_SPOKEN)) {
    expect(meetingSource(file), file).toEqual({ reads: [...reads].sort(), sends: [...sends].sort() });
  }
  for (const file of fs.readdirSync(path.join(ROOT, "web/assets"))) {
    if (!file.endsWith(".js") || file in MEETING_SPOKEN) continue;
    const other = fs.readFileSync(path.join(ROOT, "web/assets", file), "utf8");
    expect(other.match(/["']meeting_[a-z_]+["']|t === "meetings"/g), file).toBeNull();
  }
});
test("the Meeting frames the server lists are the ones the meeting reads and sends", () => {
  const listed = (kind) => Object.entries(LIST).filter(([section]) => section.endsWith(`${kind}_frames`) && /^(audio|meeting)_/.test(section))
    .flatMap(([, frames]) => Object.keys(frames)).filter(isMeeting).sort();
  const spoken = (kind) => [...new Set(Object.keys(MEETING_SPOKEN).flatMap((file) => meetingSource(file)[kind]))].sort();
  expect(spoken("reads")).toEqual(listed("server"));
  expect(spoken("sends")).toEqual(listed("client"));
  for (const tag of listed("server")) expect(tag in LIST.server_frames, tag).toBe(false);
});

// The line a Meeting leaves is told apart by its text and by having no person behind it (no Call back on it).
test("the web client reads a Meeting's lines as the server writes them", async ({ page }) => {
  const texts = LIST.meeting_line_texts;
  test.skip(!texts, "docs/protocol-frames.json lists no meeting_line_texts yet: the server's half adds them; this runs on the joined branch");
  await page.goto("/");
  const out = await page.evaluate(({ line, called_in: calledIn, not_line: notLine }) => ({
    line: [...Object.values(line), ...Object.values(calledIn)].map(text => callSignals.meetingLine({ kind: "call", sender: "loca", text })),
    notLine: notLine.map(text => callSignals.meetingLine({ kind: "call", sender: "loca", text })),
    said: Object.values(line).map(text => callSignals.meetingLine({ kind: "say", text })),
    byPerson: Object.values(line).map(text => callSignals.meetingLine({ kind: "call", sender_principal: "pr_x", text })),
  }), texts);
  expect(out.line.every(Boolean)).toBe(true);
  expect(out.notLine.some(Boolean)).toBe(false);
  expect(out.said.some(Boolean)).toBe(false);
  expect(out.byPerson.some(Boolean)).toBe(false);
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
