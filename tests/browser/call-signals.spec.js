const { test, expect } = require("./support/suite")(__filename);

// callsignals.js is pure: these check values, with no call and no microphone.
test.beforeEach(async ({ page }) => { await page.goto("/"); });

test("the bars are the last five readings, newest on the right, and silence lies flat", async ({ page }) => {
  const out = await page.evaluate(() => {
    let history = [];
    const seen = [];
    for (const level of [0.5, null, 0.001, 1, 0.1, 0.05]) { history = callSignals.remember(history, level); seen.push(history); }
    return { seen, bars: seen.map(callSignals.bars), empty: callSignals.bars([]), none: callSignals.bars(undefined) };
  });
  expect(out.seen[0]).toEqual([0.5]);
  // A reading the browser did not report is unknown, not silence.
  expect(out.seen[1]).toEqual([0.5, null]);
  expect(out.seen[4]).toEqual([0.5, null, 0.001, 1, 0.1]);
  // Five at most: the oldest leaves on the left.
  expect(out.seen[5]).toEqual([null, 0.001, 1, 0.1, 0.05]);
  // Not yet five readings: the bars on the left are silent.
  expect(out.bars[0]).toEqual([0, 0, 0, 0, expect.closeTo(0.9, 2)]);
  expect(out.bars[1]).toEqual([0, 0, 0, expect.closeTo(0.9, 2), null]);
  expect(out.bars[5][0]).toBe(null);
  expect(out.bars[5][1]).toBe(0);
  expect(out.bars[5][2]).toBe(1);
  expect(out.bars[5][3]).toBeGreaterThan(out.bars[5][4]);
  expect(out.empty).toEqual([0, 0, 0, 0, 0]);
  expect(out.none).toEqual([0, 0, 0, 0, 0]);
});

test("the speaking ring is none at silence and six pixels at full level, by loudness", async ({ page }) => {
  expect(await page.evaluate(() => [0, null, undefined, 0.001, 0.01, 0.1, 1, 2].map(callSignals.ring)))
    .toEqual([0, null, null, 0, 2, 4, 6, 6]);
});

test("a level is a meter length by loudness and a word that changes rarely", async ({ page }) => {
  expect(await page.evaluate(() => [0, 0.001, 0.01, 0.04, 0.5].map(level => callSignals.meter(level))))
    .toEqual([
      { length: 0, word: "silent" }, { length: 0, word: "silent" },
      { length: expect.closeTo(1 / 3, 5), word: "quiet" }, { length: expect.closeTo(0.534, 3), word: "sound" },
      { length: expect.closeTo(0.9, 2), word: "sound" },
    ]);
  expect(await page.evaluate(() => [0, 999, 65_000, 3_600_000].map(callSignals.elapsed))).toEqual(["0:00", "0:00", "1:05", "60:00"]);
});

test("the readings and the warnings go by timestamps, whatever the number of readings", async ({ page }) => {
  const out = await page.evaluate(() => {
    const reading = callSignals.read([
      { type: "media-source", kind: "audio", audioLevel: 0 },
      { type: "inbound-rtp", kind: "audio", audioLevel: 0.2, packetsReceived: 10 },
      { type: "inbound-rtp", kind: "video", audioLevel: 0.9, packetsReceived: 99 },
    ]);
    // Your microphone silent: told after five seconds, however often it was read.
    const often = {}, seldom = {};
    let packets = 10;
    const at = (memory, now) => callSignals.judge(memory, { ...reading, packets: packets += 5 }, now).warnings;
    const oftenSeen = [];
    for (let now = 0; now <= 5000; now += 100) oftenSeen.push(at(often, now).length);
    return { reading, oftenBefore: oftenSeen.at(-2), oftenAt: oftenSeen.at(-1), seldom: [at(seldom, 0), at(seldom, 4999), at(seldom, 5000)] };
  });
  expect(out.reading).toEqual({ mine: 0, theirs: 0.2, packets: 10 });
  expect(out.oftenBefore).toBe(0);
  expect(out.oftenAt).toBe(1);
  expect(out.seldom).toEqual([[], [], ["Your microphone is silent. Check which microphone the browser uses."]]);
});

test("silence arriving is the other microphone silent, unless they said they muted it or this browser is not playing it", async ({ page }) => {
  const out = await page.evaluate(() => {
    const run = (paused, theirsMuted = false) => {
      const memory = {};
      let packets = 0, last = null;
      for (let now = 0; now <= 6000; now += 500) last = callSignals.judge(memory, { mine: 0.2, theirs: 0, packets: packets += 10 }, now, { paused, theirsMuted, name: "bob" });
      return last;
    };
    return { playing: run(false), muted: run(false, true), paused: run(true) };
  });
  expect(out.playing).toEqual({ warnings: ["@bob's microphone is silent."], blocked: false });
  // Muted on their side: their face says so; no sentence guesses.
  expect(out.muted).toEqual({ warnings: [], blocked: false });
  // Paused: the level is 0 because nothing is decoded; the blocked playback is the whole message.
  expect(out.paused).toEqual({ warnings: ["Sound is arriving but this browser blocked playback."], blocked: true });
});
