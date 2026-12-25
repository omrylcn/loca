"use strict";
// The Outbox model's pure decisions: the server's choices as options, a held message's verdict, a released message's mark, Settings lines.
//
// No page, no clock, no request: outboxpolicy.js, outboxmarks.js and
// buildingoutbox.js paint what these say, and
// tests/browser/coworker-outbox-core.spec.js checks them on their own. The
// words are the contract's (docs/protocol.md, "Outbox model"). What an
// approver may choose, the rule limits and the pause come from the server's
// answers; nothing here ranks a policy.
const outboxCore = (() => {
  const CHECKS = [
    { value: "me", label: "I check every message", short: "you check every message" },
    { value: "advise", label: "The model checks first; I decide", short: "the model checks first; you decide" },
    { value: "send", label: "The model sends what passes; I check the rest", short: "the model sends what passes; you check the rest" },
  ];
  const KINDS = [
    { value: "decision", label: "Decision model (System One)" },
    { value: "chat", label: "Chat model" },
  ];
  // When GET /outbox is read again: outbox.js's, where its loop is.
  const { POLL_MS, LIST_MS, pollWanted, pollEvery } = OUTBOX_READ;
  const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  const list = value => (Array.isArray(value) ? value : []);
  const NUMBERS = ["", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];

  // A policy as the server names it, from its list of every policy
  // (`every_policy`: value, label, says); its word while that list is not read.
  function policyChoice(policy, every) {
    return list(every).find(p => p?.value === policy) || { value: policy, label: String(policy || ""), says: "" };
  }
  function policyLabel(policy, every) { return policyChoice(policy, every).label; }
  function checkOf(check) { return CHECKS.find(c => c.value === check) || CHECKS[0]; }

  // The options of a select: the ones the server allows (`allowed`, in its
  // order), and the one that holds now when it is not among them, so the
  // select shows what holds.
  function options(all, allowed, current) {
    const words = list(allowed);
    return all.filter(o => words.includes(o.value) || o.value === current);
  }
  // The policies the server allows (its choices), and the one that holds
  // now when it is not among them, named from every policy: in the order of
  // every policy, least strict first.
  function policyOptions(allowed, current, every) {
    const shown = list(allowed).filter(p => p?.value);
    if (!current || shown.some(p => p.value === current)) return shown;
    const rank = p => list(every).findIndex(e => e?.value === p.value);
    return [...shown, policyChoice(current, every)].sort((a, b) => rank(a) - rank(b));
  }
  function checkOptions(allowed, current) { return options(CHECKS, allowed, current); }
  // A free agent's messages are never held: its check step has nothing to
  // check, so its select is shown, kept and not changed.
  function checkOff(policy) { return policy === "free"; }
  // Where a check sends the words, said where a person chooses one:
  // nothing while there is no model.
  function onlineLine(building) {
    if (!building?.model_on) return "";
    return building.online_host
      ? `Online: held messages and the rules are sent to ${building.online_host} to be checked.`
      : "On this machine: held messages are checked here and go nowhere else.";
  }

  // "0.4 s".
  function seconds(ms) {
    return `${(Math.max(0, Number(ms) || 0) / 1000).toFixed(1)} s`;
  }

  // What a held message's verdict says: `tone` for its look, `text` in
  // bold, `small` beside it, `again` when Check again is offered (the
  // server's `again`), `files` when its files were not checked. Null when
  // there is nothing to say.
  function verdict(judge, check) {
    const said = verdictWords(judge, check);
    if (!said || !judge) return said;
    return { ...said, again: judge.again === true, files: judge.files_unchecked === true ? "files not checked" : "" };
  }
  function verdictWords(judge, check) {
    if (!judge) {
      return check === "advise" || check === "send" ? { tone: "none", text: "Not checked.", small: "", again: false } : null;
    }
    const rules = Array.isArray(judge.rules) ? judge.rules : [];
    const lowest = rules.reduce((low, r) => (!low || Number(r.kept) < Number(low.kept) ? r : low), null);
    const about = [judge.model || "", judge.ms ? seconds(judge.ms) : ""].filter(Boolean).join(" · ");
    const kept = lowest ? `kept: ${Number(lowest.kept)}%` : "";
    switch (judge.state) {
      case "queued":
        return { tone: "none", text: "The model is checking it…", small: "", again: false };
      case "pass":
        return { tone: "pass", text: rules.length > 1 ? `The model passes it: keeps all ${rules.length} rules.` : rules.length ? "The model passes it: keeps the rule." : "The model passes it.", small: about, again: false };
      case "hold":
        return { tone: "hold", text: lowest ? `The model left it for you: it may break "${lowest.text}"` : "The model left it for you.",
          small: [kept, about].filter(Boolean).join(" · "), again: false };
      case "unsure":
        return { tone: "hold", text: lowest ? `The model is unsure: it may break "${lowest.text}"` : "The model is unsure.",
          small: [kept, about].filter(Boolean).join(" · "), again: false };
      case "error":
        return { tone: "bad", text: `Not checked: ${judge.reason || "the model did not answer"}`, small: "", again: false };
      case "skipped":
        return { tone: "none", text: `Not checked: ${judge.reason || "the model was not asked"}`, small: "", again: false };
      default:
        return null;
    }
  }

  // The mark beside a released message's time: who let it out and how.
  function mark(m) {
    if (!m?.checked_by) return null;
    const by = m.checked_by;
    if (m.checked_model) {
      return { text: `checked by a model · for @${by}`, title: `A model (${m.checked_model}) checked it and sent it for @${by}` };
    }
    const edited = m.checked_edited ? " · edited" : "";
    if (m.checked_advised) {
      return { text: `checked by @${by} · model advised${edited}`, title: `@${by} sent it after a model's verdict${m.checked_edited ? ", edited" : ""}` };
    }
    return { text: `checked by @${by}${edited}`, title: m.checked_edited ? `Held for approval; @${by} edited and sent it` : `Held for approval; @${by} sent it as written` };
  }

  // What a policy does, said to the agent's approver; the server's sentence
  // (`says`) tells it to anyone.
  function saysToApprover(choice) {
    if (choice?.value === "outside") return "Its messages wait for you, except in your Birebir with it and in your My loca.";
    if (choice?.value === "always") return "Every message it writes waits for you, even in your Birebir with it and in your My loca.";
    return choice?.says || "";
  }

  // An agent's card, read-only: its policy and what it does (the server's
  // `choice`), and for its approver how it is checked and its rules (only
  // the approver reads those).
  function cardLine(view, buildingRules) {
    const choice = view?.choice || policyChoice(view?.policy, []);
    if (!view?.check) return { policy: choice.label, says: choice.says, check: "", rules: "" };
    const own = Array.isArray(view.rules) ? view.rules.length : 0;
    const building = Number(buildingRules) || 0;
    const rules = own && building ? `Its ${plural(own, "rule")} and the Building's ${building}.`
      : own ? `Its ${plural(own, "rule")}.` : building ? `The Building's ${plural(building, "rule")}.` : "";
    return { policy: choice.label, says: choice.says, check: checkOf(view.check).short, rules };
  }

  // ---- Building › Settings › Outbox ------------------------------------------

  function day(ms) {
    return new Date(ms).toLocaleDateString([], { day: "numeric", month: "short" });
  }
  function clock(ms) {
    return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }
  // Where the key stands, without the key.
  function keyLine(s, me) {
    if (s?.key_state === "enter_again") return "The saved key cannot be read on this server: enter it again.";
    if (!s?.key_set) return "";
    const by = s.key_saved_by && s.key_saved_by !== me ? s.key_saved_by : "you";
    return s.key_saved_at ? `Saved on ${day(s.key_saved_at)} by ${by}` : "Saved";
  }
  // The line beside Test: a pause first, else the last test.
  function testLine(s, tested) {
    if (s?.paused_until) {
      const n = Number(s.pause_after);
      const failed = n > 1 ? `${NUMBERS[n] || n} checks` : n === 1 ? "a check" : "checks";
      return { tone: "bad", text: `Paused: ${failed} in a row failed. Held messages wait for people. Tries again at ${clock(s.paused_until)}${s.key_set ? "; replacing the key tries again now" : ""}.` };
    }
    const t = tested || s?.tested;
    if (!t) return { tone: "", text: "" };
    if (t.ok === false) return { tone: "bad", text: `Not answered: ${t.error || "the last test failed"}.` };
    const checked = t.rules_checked ? `: ${plural(t.rules_checked, "rule")} checked on a sample message` : "";
    return { tone: "ok", text: `Answered in ${seconds(t.ms)}${checked}.` };
  }
  function onlineSettingsLine(s) {
    if (s?.online_host) return { online: true, host: s.online_host };
    return s?.address ? { online: false, host: "" } : null;
  }
  function last24(l) {
    if (!l) return "";
    const sent = l.sent_by_model ? ` · ${l.sent_by_model} sent by the model` : "";
    return `${l.checked} checked · ${l.passed} passed · ${l.left_for_people} left for people · ${l.not_answered} not answered${sent}. Average ${seconds(l.average_ms)}.`;
  }

  return { CHECKS, KINDS, POLL_MS, LIST_MS, policyChoice, policyLabel, checkOf, policyOptions, checkOptions, checkOff,
    onlineLine, seconds, verdict, pollWanted, pollEvery, mark, saysToApprover, cardLine, keyLine, testLine, onlineSettingsLine, last24 };
})();
