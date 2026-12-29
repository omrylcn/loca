// The pure parts of Building › Coworker and the Outbox model (coworkerCore in
// web/assets/coworkercore.js, outboxCore in web/assets/outboxcore.js), with
// no page state and no server: when the tab shows, the Master's counts, the
// sentences before a change, what an approver may choose, a held message's
// verdict, a released message's mark, when the Outbox is read again, the
// lines of Settings › Outbox, and an agent's locas in its window.
const { test, expect } = require("./support/suite")(__filename);

test.beforeEach(async ({ page }) => { await page.goto("/"); });

test("the tab shows for the Master and for a person with an agent or a request, while the rules are on; off, only while a message still waits for them", async ({ page }) => {
  const out = await page.evaluate(() => {
    const empty = { rules_on: true, agents: [], requests: [], coworker_requests: [], askable: [] };
    const one = [{ id: "pr_a", name: "atlas" }];
    return [
      coworkerCore.tabShown(null, true),
      coworkerCore.tabShown(empty, true),
      coworkerCore.tabShown(empty, false),
      coworkerCore.tabShown({ ...empty, agents: one }, false),
      coworkerCore.tabShown({ ...empty, requests: one }, false),
      coworkerCore.tabShown({ ...empty, coworker_requests: one }, false),
      coworkerCore.tabShown({ ...empty, askable: one }, false),
      ...[[true, 0], [false, 0], [true, 1], [false, 2]].map(([master, waiting]) =>
        coworkerCore.tabShown({ ...empty, rules_on: false, agents: one, requests: one, coworker_requests: one }, master, waiting)),
    ];
  });
  expect(out).toEqual([false, true, false, true, true, true, false, false, false, true, true]);
});

test("the Master's filters count their own lists, and No coworker comes first while it lists any", async ({ page }) => {
  const out = await page.evaluate(() => {
    const view = { agents: [], unclaimed: [{ id: 1 }, { id: 2 }], everyone: [{ agents: [{ id: 3 }, { id: 4 }] }, { agents: [{ id: 5 }] }] };
    return {
      filters: coworkerCore.filters(view).map(f => `${f.label} (${f.count})`),
      first: coworkerCore.firstFilter(view),
      firstNone: coworkerCore.firstFilter({ ...view, unclaimed: [] }),
      cardIn: [6, 2, 5, 9].map(id => coworkerCore.where({ ...view, agents: [{ id: 6 }] }, id)?.list ?? null).concat(coworkerCore.where(null, 1)),
    };
  });
  expect(out.filters).toEqual(["Works with me (0)", "No coworker (2)", "Works with others (3)"]);
  expect(out.first).toBe("none");
  expect(out.firstNone).toBe("everyone");
  expect(out.cardIn).toEqual(["mine", "none", "everyone", null, null]);
});

test("a change says what goes with the agent before it is done, and where it will be paused", async ({ page }) => {
  const out = await page.evaluate(() => {
    const agents = [
      { name: "build-bot", paused_with: [{ principal_id: "pr_ada", floors: ["Harbour", "Vault"] }, { principal_id: "pr_k", floors: ["Shelf"] }] },
      { name: "docs-bot", paused_with: [] },
    ];
    const paused = coworkerCore.pausedFor(agents, "pr_ada");
    return [
      coworkerCore.assignSentences(["build-bot", "docs-bot"], "ada"),
      coworkerCore.assignSentences(["build-bot"], "ada"),
      coworkerCore.changeSentence({ agent: "atlas-dev", from: "ada", to: "mert", waiting: 1, rules: 2, rulesOn: true }),
      coworkerCore.changeSentence({ agent: "atlas-dev", from: "ada", to: "mert", waiting: 0, rules: 0, rulesOn: false }),
      coworkerCore.names(["a", "b", "c"]),
      paused,
      coworkerCore.assignSentences(["build-bot", "docs-bot"], "ada", paused).lines[1],
      coworkerCore.changeSentence({ agent: "build-bot", from: "kerem", to: "ada", waiting: 0, rules: 0, rulesOn: true, paused }),
      coworkerCore.pausedFor(agents, "pr_nobody"),
      coworkerCore.changeSentence({ agent: "atlas-dev", from: "ada", to: "mert", rulesOn: true }),
    ];
  });
  expect(out[0]).toEqual({
    head: "@ada becomes the coworker of @build-bot and @docs-bot.",
    lines: [
      "Each agent's Outbox keeps its policy, check step and rules; what waits for you now waits for @ada.",
      "@ada and both agents are told. Seats stay where they are.",
    ],
  });
  expect(out[1].lines[1]).toBe("@ada and @build-bot are told. Seats stay where they are.");
  expect(out[2]).toBe("Changing to @mert: its 1 waiting message and its Outbox (policy, check step, 2 rules) go with it to @mert; "
    + "@ada, @mert and @atlas-dev are told; seats @ada's pass gave end, other seats stay.");
  // The rules off: the Outbox is off with them, and is not named.
  expect(out[3]).toBe("Changing to @mert: @ada, @mert and @atlas-dev are told; seats stay where they are.");
  expect(out[4]).toBe("@a, @b and @c");
  expect(out[5]).toEqual([{ agent: "build-bot", floors: ["Harbour", "Vault"] }]);
  expect(out[6]).toBe("@ada and both agents are told. @build-bot will be paused on the floors Harbour and Vault, where @ada is not; it stays a member.");
  expect(out[7]).toBe("Changing to @ada: its Outbox (policy, check step, no rules) goes with it to @ada; @kerem, @ada and @build-bot are told; "
    + "seats @kerem's pass gave end, and it will be paused on the floors Harbour and Vault, where @ada is not (it stays a member).");
  expect(out[8]).toEqual([]);
  // Another person's agent: the Master reads no counts, and says the parts.
  expect(out[9]).toBe("Changing to @mert: its waiting messages and its Outbox (policy, check step and rules) go with it to @mert; "
    + "@ada, @mert and @atlas-dev are told; seats @ada's pass gave end, other seats stay.");
});

test("a person sees the first two agents with no coworker, then all of them", async ({ page }) => {
  const out = await page.evaluate(() => {
    const askable = [1, 2, 3, 4, 5].map(id => ({ id }));
    return [coworkerCore.askableShown(askable, false), coworkerCore.askableShown(askable, true)].map(x => [x.shown.length, x.more]);
  });
  expect(out).toEqual([[2, 3], [5, 0]]);
});

test("an approver is offered what the server allows, named by the server, and what holds now", async ({ page }) => {
  const out = await page.evaluate(() => {
    const every = [
      { value: "free", label: "Send freely", says: "Its messages go out at once, wherever it writes." },
      { value: "outside", label: "Ask me outside our places", says: "Its messages wait…" },
      { value: "always", label: "Ask me always", says: "Every message waits…" },
    ];
    const pick = words => every.filter(p => words.includes(p.value));
    return {
    all: outboxCore.policyOptions(every, "free", every).map(p => p.label),
    outside: outboxCore.policyOptions(pick(["outside", "always"]), "always", every).map(p => p.value),
    held: outboxCore.policyOptions(pick(["always"]), "outside", every).map(p => p.label),
    unread: outboxCore.policyChoice("always", []).label,
    noSend: outboxCore.checkOptions(["me", "advise"], "me").map(c => c.value),
    send: outboxCore.checkOptions(["me", "advise", "send"], "me").map(c => c.value),
    kept: outboxCore.checkOptions(["me", "advise"], "send").map(c => c.value),
    off: [outboxCore.checkOff("free"), outboxCore.checkOff("outside")],
    online: outboxCore.onlineLine({ model_on: true, online_host: "openrouter.ai" }),
    local: outboxCore.onlineLine({ model_on: true, online_host: null }),
    none: outboxCore.onlineLine({ model_on: false, online_host: "openrouter.ai" }),
    };
  });
  // The option labels say what each policy does.
  expect(out.all).toEqual(["Send freely", "Ask me outside our places", "Ask me always"]);
  expect(out.outside).toEqual(["outside", "always"]);
  // The policy that holds, though not a choice now, keeps its rank.
  expect(out.held).toEqual(["Ask me outside our places", "Ask me always"]);
  expect(out.unread).toBe("always");
  expect(out.noSend).toEqual(["me", "advise"]);
  expect(out.send).toEqual(["me", "advise", "send"]);
  expect(out.kept).toEqual(["me", "advise", "send"]);
  expect(out.off).toEqual([true, false]);
  expect(out.online).toBe("Online: held messages and the rules are sent to openrouter.ai to be checked.");
  expect(out.local).toBe("On this machine: held messages are checked here and go nowhere else.");
  expect(out.none).toBe("");
});

test("a verdict names the rule it may break, in whole percents, says files were not checked, and offers Check again where the server says", async ({ page }) => {
  const out = await page.evaluate(() => {
    const rules = [{ text: "No promises of dates or prices.", kept: 4 }, { text: "No keys, passwords or tokens.", kept: 97 }];
    const v = (judge, check = "advise") => outboxCore.verdict(judge, check);
    return {
      none: v(null, "me"),
      notChecked: v(null, "send"),
      queued: v({ state: "queued", rules: [] }),
      pass: v({ state: "pass", rules: [{ text: "a", kept: 97 }, { text: "b", kept: 95 }], model: "liquid/d1.3", ms: 400 }),
      files: v({ state: "pass", files_unchecked: true, rules: [{ text: "a", kept: 97 }], model: "m", ms: 100 }),
      noRules: v({ state: "skipped", reason: "there are no rules to check", again: true, rules: [] }),
      hold: v({ state: "hold", rules, model: "liquid/d1.3", ms: 600 }),
      unsure: v({ state: "unsure", rules: [{ text: "Polite.", kept: 70 }], model: "m", ms: 1000 }),
      changed: v({ state: "hold", rules: [], model: "m", ms: 500 }),
      error: v({ state: "error", reason: "the model answered HTTP 500", again: true, rules: [] }),
      skipped: v({ state: "skipped", reason: "a Birebir is never sent to a model", rules: [] }),
    };
  });
  expect(out.none).toBeNull();
  expect(out.notChecked).toEqual({ tone: "none", text: "Not checked.", small: "", again: false });
  expect(out.queued.text).toBe("The model is checking it…");
  expect(out.pass).toEqual({ tone: "pass", text: "The model passes it: keeps all 2 rules.", small: "liquid/d1.3 · 0.4 s", again: false, files: "" });
  expect(out.files.files).toBe("files not checked");
  expect(out.noRules.again).toBe(true);
  expect(out.hold).toEqual({ tone: "hold", text: "The model left it for you: it may break \"No promises of dates or prices.\"",
    small: "kept: 4% · liquid/d1.3 · 0.6 s", again: false, files: "" });
  expect(out.unsure.text).toBe("The model is unsure: it may break \"Polite.\"");
  expect(out.unsure.small).toBe("kept: 70% · m · 1.0 s");
  expect(out.changed.text).toBe("The model left it for you.");
  expect(out.error).toEqual({ tone: "bad", text: "Not checked: the model answered HTTP 500", small: "", again: true, files: "" });
  expect(out.skipped.text).toBe("Not checked: a Birebir is never sent to a model");
  expect(out.skipped.again).toBe(false);
});

test("the Outbox is read again only while a verdict is coming and the list is on screen", async ({ page }) => {
  const out = await page.evaluate(() => {
    const queued = [{ judge: { state: "pass" } }, { judge: { state: "queued" } }];
    const settled = [{ judge: { state: "pass" } }, { judge: null }];
    return [
      outboxCore.pollWanted(queued, true, false),
      outboxCore.pollWanted(settled, true, false),
      outboxCore.pollWanted(queued, false, false),
      outboxCore.pollWanted(queued, true, true),
      outboxCore.pollWanted([], true, false),
      outboxCore.pollEvery(queued, true, false),
      outboxCore.pollEvery(settled, true, false),
    ];
  });
  expect(out).toEqual([true, false, false, false, false, 2000, 15000]);
});

test("a released message says who let it out and how", async ({ page }) => {
  const out = await page.evaluate(() => [
    outboxCore.mark({}),
    outboxCore.mark({ checked_by: "kerem", checked_model: "liquid/d1.3" }).text,
    outboxCore.mark({ checked_by: "ada", checked_advised: true }).text,
    outboxCore.mark({ checked_by: "ada", checked_advised: true, checked_edited: true }).text,
    outboxCore.mark({ checked_by: "ada", checked_edited: true }).text,
    outboxCore.mark({ checked_by: "ada" }).text,
  ]);
  expect(out).toEqual([null, "checked by a model · for @kerem", "checked by @ada · model advised",
    "checked by @ada · model advised · edited", "checked by @ada · edited", "checked by @ada"]);
});

test("the card's line, and Settings › Outbox's lines, say where things stand without the key", async ({ page }) => {
  const out = await page.evaluate(() => {
    const at = new Date(2026, 11, 21, 14, 35).getTime();
    return {
      card: outboxCore.cardLine({ policy: "outside", choice: { value: "outside", label: "Ask me outside our places", says: "Waits." }, check: "advise", rules: ["a", "b"] }, 3),
      cardNone: outboxCore.cardLine({ policy: "free", choice: { value: "free", label: "Send freely", says: "Goes." }, check: "me", rules: [] }, 0),
      cardPolicy: outboxCore.cardLine({ policy: "always", choice: { value: "always", label: "Ask me always", says: "Always waits." } }, 3),
      key: outboxCore.keyLine({ key_set: true, key_saved_at: at, key_saved_by: "Master" }, "Master"),
      keyOther: outboxCore.keyLine({ key_set: true, key_saved_at: at, key_saved_by: "deniz" }, "Master"),
      again: outboxCore.keyLine({ key_set: true, key_state: "enter_again" }, "Master"),
      none: outboxCore.keyLine({ key_set: false }, "Master"),
      tested: outboxCore.testLine({}, { ok: true, ms: 412, rules_checked: 3 }),
      failed: outboxCore.testLine({}, { ok: false, ms: 8003, error: "the model did not answer in 8 s" }),
      paused: outboxCore.testLine({ paused_until: at, key_set: true, pause_after: 3 }, null).text,
      day: new Date(at).toLocaleDateString([], { day: "numeric", month: "short" }),
      clock: new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }),
      last: outboxCore.last24({ checked: 41, passed: 33, left_for_people: 8, not_answered: 0, sent_by_model: 0, average_ms: 500 }),
    };
  });
  expect(out.card).toEqual({ policy: "Ask me outside our places", says: "Waits.", check: "the model checks first; you decide", rules: "Its 2 rules and the Building's 3." });
  expect(out.cardNone.rules).toBe("");
  expect(out.cardPolicy).toEqual({ policy: "Ask me always", says: "Always waits.", check: "", rules: "" });
  expect(out.key).toBe(`Saved on ${out.day} by you`);
  expect(out.keyOther).toBe(`Saved on ${out.day} by deniz`);
  expect(out.again).toBe("The saved key cannot be read on this server: enter it again.");
  expect(out.none).toBe("");
  expect(out.tested).toEqual({ tone: "ok", text: "Answered in 0.4 s: 3 rules checked on a sample message." });
  expect(out.failed).toEqual({ tone: "bad", text: "Not answered: the model did not answer in 8 s." });
  expect(out.paused).toBe(`Paused: three checks in a row failed. Held messages wait for people. Tries again at ${out.clock}; replacing the key tries again now.`);
  expect(out.last).toBe("41 checked · 33 passed · 8 left for people · 0 not answered. Average 0.5 s.");
});

test("an agent's locas: levels in words, its default, what is to choose, the counts and the groups by floor", async ({ page }) => {
  const out = await page.evaluate(() => {
    const c = coworkerCore;
    const rows = [
      { name: "z", kind: "floor", floor: { id: "g2", name: "South" }, present: true, chosen: false, in_force: "me" },
      { name: "y", kind: "hidden", present: true, chosen: true, in_force: "free" },
      { name: "x", kind: "private", present: true, chosen: false, to_choose: false, in_force: "free" },
      { name: "w", kind: "floor", floor: { id: "g1", name: "North" }, present: false, chosen: true, in_force: "advise" },
      { name: "v", kind: "ground", present: true, chosen: true, in_force: "send" },
    ];
    return {
      labels: c.LEVELS.map(l => c.levelLabel(l.value)),
      unknown: c.levelLabel("later"),
      options: c.levelOptions(["free", "me"], "advise").map(o => o.value),
      words: [c.defaultWords({ policy: "free", check: "me" }), c.defaultWords({ policy: "always", check: "advise" }),
        c.defaultWords({ policy: "outside", check: "me" }), c.defaultWords({ policy: "always", choice: { label: "Ask me always" } }),
        c.defaultWords({ policy: "outside", choice: { label: "Ask me outside our places" } }), c.defaultWords(null)],
      says: [{ chosen: true, level: "me", in_force: "me", set_by: "ada" }, { chosen: true, level: "send", in_force: "advise", set_by: "ada" },
        { kept_default: true, set_by: "ada", in_force: "free" }, { to_choose: true, in_force: "free" }, { in_force: "free" }]
        .map(row => c.levelSays(row, row.set_by ? "24 Dec, 10:00" : "")),
      summary: c.locaSummary(rows),
      groups: c.locaGroups(rows).map(g => `${g.name}: ${g.rows.map(r => r.name).join("")}`),
    };
  });
  expect(out.labels).toEqual(["Free", "I check", "Model advises me", "Model sends what passes"]);
  expect(out.unknown).toBe("later");
  expect(out.options).toEqual(["free", "me", "advise"]);
  expect(out.words).toEqual(["Free", "Model advises me", "I check, outside our places",
    "its coworker checks", "its coworker checks, outside their own places", ""]);
  expect(out.says).toEqual(["set by @ada · 24 Dec, 10:00", "set by @ada · 24 Dec, 10:00 · now: Model advises me",
    "follows the default · kept by @ada · 24 Dec, 10:00", "the default holds until you choose", "default"]);
  expect(out.summary).toEqual({ ask: 2, free: 2, count: 4 });
  expect(out.groups).toEqual(["Ground floor: v", "North: w", "South: z", "Birebirs and My loca: x", "Locas you cannot see: y"]);
});
