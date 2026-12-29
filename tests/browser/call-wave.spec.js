const { test, expect } = require("./support/suite")(__filename);

// callwave.js's core and callSignals.linger are pure: plain values in, plain
// values out, with no call, no microphone and no clock of the page's own.
test.beforeEach(async ({ page }) => { await page.goto("/"); });

test("a buffer's level is its loudness, and a level is a height by decibels above a room's floor", async ({ page }) => {
  const out = await page.evaluate(() => {
    const sine = amplitude => Float32Array.from({ length: 1024 }, (_, i) => amplitude * Math.sin(i / 8));
    return {
      silence: callWave.level(new Float32Array(1024)),
      none: [callWave.level(null), callWave.level([])],
      full: callWave.level(Float32Array.from({ length: 64 }, (_, i) => (i % 2 ? 1 : -1))),
      sine: callWave.level(sine(0.5)),
      heights: [0, null, 0.001, 0.003, 0.0316, 0.1, 1, 2].map(callWave.height),
    };
  });
  expect(out.silence).toBe(0);
  expect(out.none).toEqual([null, null]);
  expect(out.full).toBe(1);
  // A sine's RMS is its amplitude over the square root of two.
  expect(out.sine).toBeCloseTo(0.5 / Math.SQRT2, 2);
  // -60 dB and -50 dB are a room: nothing; -30 dB is 40 %, -20 dB 60 %.
  expect(out.heights.slice(0, 4)).toEqual([0, 0, 0, expect.closeTo(0, 1)]);
  expect(out.heights[4]).toBeCloseTo(0.4, 2);
  expect(out.heights[5]).toBeCloseTo(0.6, 2);
  expect(out.heights.slice(6)).toEqual([1, 1]);
});

test("the trace keeps the last forty levels; it is drawn as 2 px bars 2 px apart, newest at the right, silence as dots", async ({ page }) => {
  const out = await page.evaluate(() => {
    let trace = [];
    for (let i = 0; i < 45; i++) trace = callWave.remember(trace, i === 44 ? undefined : i < 40 ? 0 : 0.3);
    const quiet = callWave.shape([0, 0.001, 0.002, null], 120, 28);
    const voice = callWave.shape([0.0316, 0.1, 1], 120, 28);
    const pill = callWave.shape(undefined, 44, 16);
    return { length: trace.length, tail: trace.slice(-5), quiet, voice, pill, points: callWave.POINTS };
  });
  expect(out.points).toBe(40);
  expect(out.length).toBe(40);
  expect(out.tail).toEqual([0.3, 0.3, 0.3, 0.3, null]);
  // 120 px holds thirty bars: x 2, 6, ... 118, the newest flush right.
  expect(out.voice.bars).toHaveLength(30);
  expect(out.voice.bars[0]).toEqual([2, 2, false]);
  expect(out.voice.bars.at(-1)).toEqual([118, 26, true]);
  // Mirrored about the middle, a bar is as tall as its loudness: full scale
  // is the box less a pixel each side, -20 dB 60 % of it, -30 dB 40 %.
  expect(out.voice.bars.at(-2)[1]).toBeCloseTo(15.6, 1);
  expect(out.voice.bars.at(-3)[1]).toBeCloseTo(10.4, 1);
  expect(out.voice.flat).toBe(false);
  // Silence, and a level not measured: dots, all of them.
  expect(out.quiet.flat).toBe(true);
  expect(out.quiet.bars.every(([, h, voiced]) => h === 2 && !voiced)).toBe(true);
  // The pill's (and dictation's) 44 px: eleven.
  expect(out.pill.bars).toHaveLength(11);
  expect(out.pill.bars.map(([x]) => x)).toEqual([2, 6, 10, 14, 18, 22, 26, 30, 34, 38, 42]);
  expect(out.pill.flat).toBe(true);
});

test("an ended attempt lingers eight seconds of nobody holding the panel, whatever the number of checks", async ({ page }) => {
  const out = await page.evaluate(() => {
    // Pure: each step returns the next state and leaves the one given alone.
    const run = steps => {
      let memory;
      return steps.map(([now, held]) => {
        const before = memory && Object.freeze({ ...memory });
        const next = callSignals.linger(before, now, held);
        if (before && JSON.stringify(before) !== JSON.stringify(memory)) throw new Error("the state given was changed");
        memory = next;
        return next.left;
      });
    };
    return {
      free: run([[1000, false], [5000, false], [9000, false]]),
      // Held from 3 s to 7 s: those four seconds do not count.
      held: run([[0, false], [3000, true], [7000, false], [11_999, false], [12_000, false]]),
      // A clock that went back counts nothing.
      back: run([[5000, false], [1000, false]]),
      linger: callSignals.LINGER,
    };
  });
  expect(out.linger).toBe(8000);
  expect(out.free).toEqual([8000, 4000, 0]);
  expect(out.held).toEqual([8000, 5000, 5000, 1, 0]);
  expect(out.back).toEqual([8000, 8000]);
});
