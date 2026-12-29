// The Meeting's parts with no page state and no clock (meetingCore in
// web/assets/meeting.js): the slot mapping of the contract, the offer's
// lines, who is speaking, the roster's changes, the hand queue, the rank
// rules that decide which controls are shown, every refusal and every way
// out in a sentence, and "Still there?".
const { test, expect } = require("./support/suite")(__filename);

test.beforeEach(async ({ page }) => { await page.goto("/"); });

test("a seat hears every other seat on its own slot, as the contract computes it, and back", async ({ page }) => {
  const out = await page.evaluate(() => {
    const rows = [];
    for (let r = 1; r <= 12; r++) {
      const slots = [];
      for (let s = 1; s <= 12; s++) slots.push(meetingCore.slotOf(s, r));
      const back = [];
      for (let k = 0; k < 11; k++) back.push(meetingCore.seatOfSlot(k, r));
      rows.push({ r, slots, back });
    }
    return { rows, odd: [meetingCore.slotOf(0, 3), meetingCore.slotOf(3, 3), meetingCore.slotOf(13, 1), meetingCore.slotOf(1.5, 2),
      meetingCore.seatOfSlot(11, 3), meetingCore.seatOfSlot(-1, 3), meetingCore.seatOfSlot(0, 0), meetingCore.seatOfSlot(0, 13)] };
  });
  for (const { r, slots, back } of out.rows) {
    // The contract: seat s != r on slot s - 1 if s < r, otherwise s - 2.
    const expected = Array.from({ length: 12 }, (_, i) => i + 1).map(s => (s === r ? null : s < r ? s - 1 : s - 2));
    expect(slots, `receiver ${r}`).toEqual(expected);
    // Every slot 0..10 names one other seat, each once, never the receiver's own.
    expect(back.includes(r)).toBe(false);
    expect(new Set(back).size).toBe(11);
    back.forEach((seat, k) => expect(slots[seat - 1], `receiver ${r} slot ${k}`).toBe(k));
  }
  expect(out.odd).toEqual([null, null, null, null, null, null, null, null]);
});

test("the offer's lines: the microphone's line, the receive slots in order and the shared screen's two, by mid", async ({ page }) => {
  const out = await page.evaluate(() => {
    const line = (mid, dir) => `m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=mid:${mid}\r\na=${dir}\r\na=rtpmap:111 opus/48000/2\r\n`;
    const media = "v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\na=ice-lite\r\n" + line("0", "recvonly")
      + Array.from({ length: 11 }, (_, i) => line(String(i + 1), "sendonly")).join("");
    const shuffled = "v=0\r\n" + line("a", "sendonly") + "m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:v\r\na=sendonly\r\n" + line("b", "recvonly")
      + "m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:w\r\na=recvonly\r\n" + line("c", "sendonly");
    return { media: meetingCore.sdpLines(media), shuffled: meetingCore.sdpLines(shuffled), none: meetingCore.sdpLines(""), bad: meetingCore.sdpLines(null) };
  });
  expect(out.media.send).toEqual({ kind: "audio", mid: "0", direction: "recvonly" });
  expect(out.media.receive.map(l => l.mid)).toEqual(["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"]);
  // Not by position: the line media receives on, wherever it stands; video is no slot.
  expect(out.shuffled.send.mid).toBe("b");
  expect(out.shuffled.receive.map(l => l.mid)).toEqual(["a", "c"]);
  // An offer without video lines carries no screen, either way.
  const nothing = { to: null, from: null };
  expect([out.shuffled.screen.to.mid, out.shuffled.screen.from.mid]).toEqual(["w", "v"]);
  expect(out.media.screen).toEqual(nothing);
  expect(out.none).toEqual({ send: null, receive: [], screen: nothing });
  expect(out.bad).toEqual({ send: null, receive: [], screen: nothing });
});

test("a slot's level is the loudest heard in the last second, on either clock; nothing heard is null", async ({ page }) => {
  const out = await page.evaluate(() => {
    const f = meetingCore.freshLevel;
    return [
      f([{ audioLevel: 0.2, timestamp: 1000 }, { audioLevel: 0.5, timestamp: 1500 }], 2000, 1.8e12),
      f([{ audioLevel: 0.9, timestamp: 500 }], 2000, 1.8e12),
      f([{ audioLevel: 0.4, timestamp: 1.8e12 - 200 }], 2000, 1.8e12),
      f([{ audioLevel: 0.4, timestamp: 1.8e12 - 2000 }], 2000, 1.8e12),
      f([{ timestamp: 1999 }], 2000, 1.8e12),
      f([], 2000, 1.8e12), f(undefined, 2000, 1.8e12),
      f([{ audioLevel: 0, timestamp: 1999 }], 2000, 1.8e12),
    ];
  });
  expect(out).toEqual([0.5, null, 0.4, null, null, null, null, 0]);
});

test("speaking lights at a voice, stays through a breath, and goes out after a pause", async ({ page }) => {
  const out = await page.evaluate(() => {
    const steps = [[0.001, 0], [0.05, 100], [0.02, 200], [0.005, 300], [0.004, 900], [0.003, 1000], [0.02, 1100], [0.04, 1200], [null, 1300]];
    let memory = null;
    return steps.map(([level, now]) => (memory = meetingCore.speaking(memory, level, now)).on);
  });
  // Quiet; a voice; above the lower line stays on; below it for 700 ms goes
  // off; the band alone does not light it again; a voice does; nothing heard is off.
  expect(out).toEqual([false, true, true, true, true, false, false, true, false]);
});

test("the roster's changes are who joined, who left and whose hand went up, never oneself", async ({ page }) => {
  const out = await page.evaluate(() => {
    const p = (id, name, hand = 0) => ({ principal_id: id, name, seat: 1, hand_at: hand });
    return meetingCore.rosterChanges([p("me", "deniz"), p("a", "ada"), p("k", "kerem", 5)],
      [p("me", "deniz", 9), p("k", "kerem", 5), p("l", "lale", 7), p("e", "ece")], "me");
  });
  expect(out).toEqual({ joined: ["lale", "ece"], left: ["ada"], hands: ["lale"] });
});

test("the hand queue is in the order hands went up", async ({ page }) => {
  const out = await page.evaluate(() => meetingCore.handQueue([
    { name: "ada", seat: 1, hand_at: 30 }, { name: "kerem", seat: 2, hand_at: 0 }, { name: "lale", seat: 3, hand_at: 10 },
    { name: "ece", seat: 4, hand_at: 30 }, { name: "deniz", seat: 5 }]).map(p => p.name));
  expect(out).toEqual(["lale", "ada", "ece"]);
});

test("who may mute, remove or lower a hand, and end for everyone, follows the ranks", async ({ page }) => {
  const out = await page.evaluate(() => {
    const names = ["anyone", "Operator", "Smaster", "Master"];
    const moderate = {};
    for (let actor = 0; actor <= 3; actor++) for (let target = 0; target <= 3; target++) moderate[`${names[actor]}>${names[target]}`] = meetingCore.mayModerate(actor, target);
    const end = {};
    for (let actor = 0; actor <= 3; actor++) for (const started of [1, 2, 3, 0, undefined]) end[`${names[actor]}/${started}`] = meetingCore.mayEnd(actor, started);
    return { moderate, end };
  });
  expect(out.moderate).toEqual({
    // Nobody below Operator acts on anyone.
    "anyone>anyone": false, "anyone>Operator": false, "anyone>Smaster": false, "anyone>Master": false,
    // An Operator acts on people and other Operators, never on a Smaster or the Master.
    "Operator>anyone": true, "Operator>Operator": true, "Operator>Smaster": false, "Operator>Master": false,
    // Only the Master acts on a Smaster.
    "Smaster>anyone": true, "Smaster>Operator": true, "Smaster>Smaster": false, "Smaster>Master": false,
    // Nobody acts on the Master.
    "Master>anyone": true, "Master>Operator": true, "Master>Smaster": true, "Master>Master": false,
  });
  expect(out.end).toEqual({
    "anyone/1": false, "anyone/2": false, "anyone/3": false, "anyone/0": false, "anyone/undefined": false,
    // An Operator ends a meeting anyone or an Operator started, not a rank's.
    "Operator/1": true, "Operator/2": false, "Operator/3": false, "Operator/0": true, "Operator/undefined": true,
    "Smaster/1": true, "Smaster/2": true, "Smaster/3": false, "Smaster/0": true, "Smaster/undefined": true,
    "Master/1": true, "Master/2": true, "Master/3": true, "Master/0": true, "Master/undefined": true,
  });
});

test("every refusal and every way out is a sentence, never the server's code", async ({ page }) => {
  const out = await page.evaluate(() => {
    const codes = ["full", "not_seated", "forbidden", "off", "unavailable", "elsewhere", "busy", "rate", "bad_answer", "something_new"];
    const reasons = ["left", "replaced", "eligibility_changed", "ended", "lost", "evicted", "something_new"];
    return {
      refusals: codes.map(code => meetingCore.refusal(code)),
      forbidden: ["join", "end", "person"].map(doing => meetingCore.refusal("forbidden", doing)),
      left: reasons.map(reason => meetingCore.leftText(reason)),
      by: ["ended", "evicted", "left"].map(reason => meetingCore.leftText(reason, "ece")),
    };
  });
  const sentences = [...out.refusals, ...out.forbidden, ...out.left, ...out.by];
  for (const text of sentences) {
    expect(text).toMatch(/^[A-Z@].{12,}[.]$/);
    expect(text).not.toMatch(/\b(not_seated|bad_answer|eligibility_changed|something_new|forbidden)\b/);
  }
  expect(new Set(out.refusals.slice(0, 9)).size).toBe(9);
  expect(out.refusals[0]).toBe("This meeting is full (12 people).");
  expect(out.forbidden[1]).toContain("not one a higher rank started");
  expect(out.by).toEqual(["@ece ended the meeting for everyone.", "@ece removed you from the meeting.", "You left the meeting."]);
});

test("joins and leaves are said together, briefly", async ({ page }) => {
  const out = await page.evaluate(() => [[], ["ada"], ["ada", "kerem"], ["ada", "kerem", "lale"], ["ada", "kerem", "lale", "ece", "oya"]]
    .map(names => meetingCore.namesSentence(names, "joined")));
  expect(out).toEqual(["", "@ada joined the meeting.", "@ada and @kerem joined the meeting.", "@ada, @kerem and @lale joined the meeting.",
    "@ada, @kerem and 3 more joined the meeting."]);
});

test("Still there? is asked alone after five minutes, in silence after ten, every two hours; a minute without an answer leaves", async ({ page }) => {
  const out = await page.evaluate(() => {
    const { watchStep } = meetingCore, MIN = 60e3;
    const start = { lastSound: 0, lastCheck: 0, aloneSince: null, asking: null, since: null };
    const run = (steps) => { let w = start; return steps.map(([now, seen]) => { w = watchStep(w, seen, now); return [w.asking, w.leave]; }); };
    const voice = { alone: false, heard: true, measured: true }, hush = { alone: false, heard: false, measured: true };
    const alone = { alone: true, heard: true, measured: true }, unmeasured = { alone: false, heard: false, measured: false };
    return {
      alone: run([[0, alone], [5 * MIN - 1, alone], [5 * MIN, alone], [5.5 * MIN, { ...alone, alone: false }]]),
      silence: run([[0, hush], [10 * MIN, hush], [10.5 * MIN, hush], [11 * MIN, hush]]),
      answered: run([[0, hush], [10 * MIN, hush], [10.2 * MIN, voice]]),
      long: run([[0, voice], [120 * MIN, voice], [120.5 * MIN, voice], [121 * MIN, voice]]),
      unmeasured: run([[0, unmeasured], [30 * MIN, unmeasured]]),
    };
  });
  expect(out.alone).toEqual([[null, false], [null, false], ["alone", false], [null, false]]);
  expect(out.silence).toEqual([[null, false], ["silence", false], ["silence", false], ["silence", true]]);
  expect(out.answered).toEqual([[null, false], ["silence", false], [null, false]]);
  // A sound does not answer the two-hour question: only the button does.
  expect(out.long).toEqual([[null, false], ["long", false], ["long", false], ["long", true]]);
  // A browser that reports no levels is not asked about silence.
  expect(out.unmeasured).toEqual([[null, false], [null, false]]);
});

test("the meeting's time reads as minutes and seconds, with hours when it is long", async ({ page }) => {
  expect(await page.evaluate(() => [0, 999, 65_000, 3_599_000, 3_600_000, 7_384_000, -5].map(meetingCore.clock)))
    .toEqual(["0:00", "0:00", "1:05", "59:59", "1:00:00", "2:03:04", "0:00"]);
});

test("the end line of a meeting is the server's text, from loca, with nobody behind it", async ({ page }) => {
  const out = await page.evaluate(() => {
    const line = text => callSignals.meetingLine({ kind: "call", sender: "loca", text });
    return {
      yes: ["Meeting · 4 people · 12 min", "Meeting · 2 people · 1 min", "Meeting · 12 people · 75 min", "Meeting · 1 person · 3 min"].map(line),
      no: ["Meeting · 4 people · 12", "Meeting · 04 people · 12 min", "meeting · 4 people · 12 min", "Meeting · 4 people · 12 min extra",
        "Audio call · 3:12", "Meeting · 4 people · 0 min", "Meeting · 1 people · 1 min", "Meeting · 2 person · 1 min"].map(line),
      person: callSignals.meetingLine({ kind: "call", sender_principal: "pr_a", text: "Meeting · 4 people · 12 min" }),
      said: callSignals.meetingLine({ kind: "say", text: "Meeting · 4 people · 12 min" }),
    };
  });
  expect(out.yes).toEqual([true, true, true, true]);
  expect(out.no).toEqual([false, false, false, false, false, false, false, false]);
  expect(out.person).toBe(false);
  expect(out.said).toBe(false);
});
