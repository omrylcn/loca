// The Meeting over real WebRTC, with no server and no media process: a tiny
// forwarder in the page stands in for media. For every seat it makes media's
// offer (one line it receives the person's microphone on, eleven it sends
// the others on) and forwards each microphone to every other seat on the
// slot the contract's mapping names. The page's own person joins through
// meeting.js with Chromium's fake microphone; the others are peer
// connections in the same page, each sending a tone of its own pitch. The
// spec listens to what meeting.js plays for each person and checks the
// pitch: the right person on the right slot; and that the speaking ring
// follows whoever sends sound.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel } = require("./support/meeting");

test.use({
  launchOptions: {
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH } : {}),
    args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required",
      "--disable-features=WebRtcHideLocalIpsWithMdns"],
  },
});

// The forwarder and the people who are not the page's own, in the page.
async function installLoop(page) {
  await page.addInitScript(() => {
    // Every Audio the page makes, to see which one plays whom.
    const Real = window.Audio;
    window.loopAudios = [];
    window.Audio = function Audio(...args) { const el = new Real(...args); loopAudios.push(el); return el; };
    window.loop = (() => {
      const seats = new Map(), tones = new Map();
      let audio = null;
      const context = () => { audio ||= new AudioContext(); audio.resume(); return audio; };
      const gathered = pc => (pc.iceGatheringState === "complete" ? Promise.resolve()
        : new Promise(resolve => pc.addEventListener("icegatheringstatechange", () => { if (pc.iceGatheringState === "complete") resolve(); })));
      function forward() {
        for (const [from, sender] of seats) {
          if (!sender.mic) continue;
          for (const [to, receiver] of seats) {
            if (to === from) continue;
            const slot = receiver.slots[meetingCore.slotOf(from, to)];
            if (slot.sender.track !== sender.mic) slot.sender.replaceTrack(sender.mic);
          }
        }
      }
      // Media's offer for a seat, with its candidates in it (no trickle).
      async function offer(seat) {
        const pc = new RTCPeerConnection();
        const entry = { pc, mic: null, slots: [] };
        pc.addTransceiver("audio", { direction: "recvonly" });
        for (let i = 0; i < 11; i++) entry.slots.push(pc.addTransceiver("audio", { direction: "sendonly" }));
        pc.ontrack = event => { entry.mic = event.track; forward(); };
        seats.set(seat, entry);
        await pc.setLocalDescription(await pc.createOffer());
        await gathered(pc);
        return pc.localDescription.sdp;
      }
      async function answer(seat, sdp) { await seats.get(seat).pc.setRemoteDescription({ type: "answer", sdp }); }
      // Someone else at the table, sending a tone of `pitch` Hz, silent until say(seat, true).
      async function person(seat, pitch) {
        const ctx = context(), osc = ctx.createOscillator(), gain = ctx.createGain(), out = ctx.createMediaStreamDestination();
        osc.frequency.value = pitch; gain.gain.value = 0;
        osc.connect(gain).connect(out); osc.start();
        tones.set(seat, gain);
        const sdp = await offer(seat);
        const pc = new RTCPeerConnection();
        await pc.setRemoteDescription({ type: "offer", sdp });
        const up = pc.getTransceivers().find(t => t.mid === "0");
        up.direction = "sendonly";
        await up.sender.replaceTrack(out.stream.getAudioTracks()[0]);
        await pc.setLocalDescription(await pc.createAnswer());
        await answer(seat, pc.localDescription.sdp);
        seats.get(seat).person = pc;
      }
      function say(seat, on) { tones.get(seat).gain.value = on ? 0.6 : 0; }
      // The loudest pitch in what a stream plays, in Hz, or 0 in silence.
      async function pitch(stream) {
        if (!stream) return -1;
        const ctx = context(), source = ctx.createMediaStreamSource(stream), analyser = ctx.createAnalyser();
        analyser.fftSize = 8192; source.connect(analyser);
        await new Promise(resolve => setTimeout(resolve, 300));
        const bins = new Float32Array(analyser.frequencyBinCount);
        analyser.getFloatFrequencyData(bins);
        source.disconnect();
        let best = 0;
        for (let i = 1; i < bins.length; i++) if (bins[i] > bins[best]) best = i;
        return bins[best] < -70 ? 0 : Math.round(best * ctx.sampleRate / analyser.fftSize);
      }
      const connected = seat => seats.get(seat)?.pc.connectionState === "connected";
      // Audio packets media received from a seat's microphone in `ms`, and the loudest level heard then.
      async function received(seat, ms) {
        const pc = seats.get(seat).pc, rtp = async () => [...(await pc.getStats()).values()]
          .filter(r => r.type === "inbound-rtp" && r.kind === "audio").reduce((n, r) => n + (r.packetsReceived || 0), 0);
        const receiver = pc.getTransceivers().find(t => t.mid === "0").receiver;
        const before = await rtp();
        let loudest = 0;
        const until = performance.now() + ms;
        while (performance.now() < until) {
          for (const source of receiver.getSynchronizationSources()) if (performance.now() - source.timestamp < 200) loudest = Math.max(loudest, source.audioLevel || 0);
          await new Promise(resolve => setTimeout(resolve, 50));
        }
        return { packets: (await rtp()) - before, loudest };
      }
      const mediaHears = seat => !!seats.get(seat)?.mic;
      return { offer, answer, person, say, pitch, connected, mediaHears, received };
    })();
  });
}
// The page's own person joins on `seat`; `others`: [seat, id, name, pitch].
async function meetingOf(page, request, seat, others) {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await installLoop(page);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  const people = [[me.name, me.id, seat], ...others.map(([at, id, name]) => [name, id, at])].sort((a, b) => a[2] - b[2]);
  const roster = { t: "meeting_roster", room: s.room, rev: 1, started_at: Date.now(), started_by_rank: 1,
    people: people.map(([name, principal_id, at]) => ({ principal_id, name, seat: at, state: "connected", muted: false })) };
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: others.length, started_at: Date.now(), full: false }] });
  signal.send(roster);
  for (const [at, , , tone] of others) await page.evaluate(([at, tone]) => loop.person(at, tone), [at, tone]);
  await page.locator("#meetingStrip").getByRole("button", { name: "Join" }).click();
  await expect.poll(() => signal.sent("meeting_join").length).toBe(1);
  signal.send({ t: "meeting_joined", room: s.room, conn: signal.last("meeting_join").conn, seat });
  signal.send({ ...roster, rev: 2 });
  const sdp = await page.evaluate(at => loop.offer(at), seat);
  signal.send({ t: "meeting_offer", room: s.room, n: 1, sdp });
  await expect.poll(() => signal.sent("meeting_answer").length).toBe(1);
  await page.evaluate(([at, answer]) => loop.answer(at, answer), [seat, signal.last("meeting_answer").sdp]);
  await expect(page.locator("#meetingPanel")).toHaveAttribute("data-phase", "connected", { timeout: 20000 });
  for (const [at] of others) await expect.poll(() => page.evaluate(at => loop.connected(at), at), { timeout: 20000 }).toBe(true);
  // Media hears the page's own microphone (Chromium's fake one), and its face lights with the beeps.
  await expect.poll(() => page.evaluate(at => loop.mediaHears(at), seat)).toBe(true);
  await expect(page.locator(`#meetingPanel [data-person="${me.id}"]`)).toHaveClass(/speaking/, { timeout: 15000 });
  return { s, me, signal };
}
const pitchOf = (page, id) => page.evaluate(async id => loop.pitch(locaMeeting.streamOf(id)), id);
// Who of the others lights (Chromium's fake microphone beeps: the page's own face lights too).
const speaking = page => page.locator("#meetingPanel .meeting-tile.speaking:not(.you)").evaluateAll(els => els.map(e => e.dataset.person));

test("two at the table: the other person's voice plays on their slot, and their face lights while they speak", async ({ page, request }) => {
  test.setTimeout(60000);
  // The page's person in seat 2, the other in seat 1: slot 0.
  await meetingOf(page, request, 2, [[1, "p-kerem", "kerem", 440]]);
  await page.evaluate(() => loop.say(1, true));
  await expect.poll(() => pitchOf(page, "p-kerem"), { timeout: 15000 }).toBeGreaterThan(400);
  expect(Math.abs(await pitchOf(page, "p-kerem") - 440)).toBeLessThan(25);
  await expect.poll(() => speaking(page), { timeout: 10000 }).toEqual(["p-kerem"]);
  await page.evaluate(() => loop.say(1, false));
  await expect.poll(() => speaking(page), { timeout: 10000 }).toEqual([]);
});

test("three at the table: each voice on its own slot by the seat mapping, and the ring follows who speaks", async ({ page, request }) => {
  test.setTimeout(90000);
  // The page's person in seat 2: seat 1 on slot 0, seat 3 on slot 1.
  await meetingOf(page, request, 2, [[1, "p-kerem", "kerem", 440], [3, "p-lale", "lale", 1320]]);
  await page.evaluate(() => { loop.say(1, true); loop.say(3, true); });
  await expect.poll(async () => Math.abs(await pitchOf(page, "p-kerem") - 440) < 25, { timeout: 15000 }).toBe(true);
  await expect.poll(async () => Math.abs(await pitchOf(page, "p-lale") - 1320) < 25, { timeout: 15000 }).toBe(true);
  await page.evaluate(() => loop.say(1, false));
  await expect.poll(() => speaking(page), { timeout: 10000 }).toEqual(["p-lale"]);
  await page.evaluate(() => { loop.say(3, false); loop.say(1, true); });
  await expect.poll(() => speaking(page), { timeout: 10000 }).toEqual(["p-kerem"]);
  // Silenced for this person only: its slot plays nothing here.
  await page.locator('#meetingPanel [data-person="p-kerem"]').getByRole("button", { name: "Actions for @kerem" }).click();
  await page.getByRole("menuitem", { name: "Silence for me" }).click();
  const muted = id => page.evaluate(id => loopAudios.find(a => a.srcObject === locaMeeting.streamOf(id))?.muted, id);
  await expect.poll(() => muted("p-kerem")).toBe(true);
  expect(await muted("p-lale")).toBe(false);
});

test("muted, the seat sends no packet at all, however long; unmuted, its voice is heard again at once", async ({ page, request }) => {
  test.setTimeout(90000);
  const { s } = await meetingOf(page, request, 2, [[1, "p-kerem", "kerem", 440]]);
  // Chromium's fake microphone: packets flow to media.
  await expect.poll(() => page.evaluate(() => loop.received(2, 1000).then(r => r.packets)), { timeout: 10000 }).toBeGreaterThan(10);
  await page.locator("#meetingPanel").getByRole("button", { name: "Mute microphone" }).click();
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().panel.muted)).toBe(true);
  // A second for what was in flight, then a long mute: not one packet, not even silence.
  await expect.poll(() => page.evaluate(() => loop.received(2, 1000).then(r => r.packets)), { timeout: 10000 }).toBe(0);
  expect((await page.evaluate(() => loop.received(2, 4000))).packets).toBe(0);
  await page.locator("#meetingPanel").getByRole("button", { name: "Unmute microphone" }).click();
  const back = await page.evaluate(() => loop.received(2, 3000));
  expect(back.packets).toBeGreaterThan(20);
  expect(back.loudest).toBeGreaterThan(0.01);
  expect(s.room).toBeTruthy();
});
