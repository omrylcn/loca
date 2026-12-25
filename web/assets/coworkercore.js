"use strict";
// Building › Coworker's pure decisions: when the tab shows, the Master's filters, the sentences before a change, an agent's locas and levels.
//
// No page, no clock, no request: coworkermanage.js and agentlocas.js paint what these say and
// tests/browser/coworker-outbox-core.spec.js checks them on their own. A
// `view` is GET /coworker/agents as the server answers it.
const coworkerCore = (() => {
  // How many agents with no coworker a person sees before "Show all".
  const ASKABLE_SHOWN = 2;
  const list = value => (Array.isArray(value) ? value : []);
  const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

  // The tab is there while the coworker rules are on, for the Master and for a
  // person with something to do in it: an agent they approve (and so its
  // waiting messages), an entry or a coworker request to answer. Off, only
  // while `waiting` messages held before still wait for this person's answer.
  function tabShown(view, master, waiting = 0) {
    if (!view) return false;
    if (view.rules_on !== true) return waiting > 0;
    return master || list(view.agents).length > 0 || list(view.requests).length > 0
      || list(view.coworker_requests).length > 0;
  }

  // The Master's three lists and their counts, said as the relation, never as
  // whose the agents are: those the Master works with (by an accept), those
  // with no coworker, those that work with others.
  function filters(view) {
    const everyone = list(view?.everyone).reduce((n, group) => n + list(group.agents).length, 0);
    return [
      { id: "mine", label: "Works with me", count: list(view?.agents).length },
      { id: "none", label: "No coworker", count: list(view?.unclaimed).length },
      { id: "everyone", label: "Works with others", count: everyone },
    ];
  }
  // The list the Master sees first: the agents with no coworker while there
  // are any, else everyone's.
  function firstFilter(view) {
    return list(view?.unclaimed).length ? "none" : "everyone";
  }

  // Where agent `id` is in `view`: the agent, the list that holds it
  // ("mine", "none" or "everyone", as `filters` names them; a person's are
  // "mine"), and its coworker when it is someone else's; null in none.
  function where(view, id) {
    const of = agents => list(agents).find(a => a?.id === id);
    if (of(view?.agents)) return { agent: of(view.agents), list: "mine" };
    if (of(view?.unclaimed)) return { agent: of(view.unclaimed), list: "none" };
    const group = list(view?.everyone).find(g => of(g?.agents));
    return group ? { agent: of(group.agents), list: "everyone", coworker: group.coworker || {} } : null;
  }

  // "a", "a and b", "a, b and c".
  function listed(words) {
    return words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`;
  }
  // "@a", "@a and @b", "@a, @b and @c".
  function names(people) {
    return listed(people.map(name => `@${name}`));
  }

  // Where each of `agents` would be paused if the person `principal`
  // became its coworker: the server's `paused_with` (the coworker rules
  // on), as [{agent, floors}], only the agents with such floors.
  function pausedFor(agents, principal) {
    return list(agents).map(a => ({
      agent: String(a?.name || ""),
      floors: list(list(a?.paused_with).find(p => p?.principal_id === principal)?.floors).map(String),
    })).filter(p => p.floors.length);
  }
  // What a change does to seats: where an agent will be paused (it stays a
  // member there), else that seats stay where they are.
  function seatsLine(paused, person) {
    if (!list(paused).length) return "Seats stay where they are.";
    return paused.map(p => `@${p.agent} will be paused on the ${p.floors.length === 1 ? "floor" : "floors"} ` +
      `${listed(p.floors)}, where @${person} is not; it stays a member.`).join(" ");
  }

  // What a Set (one agent, or several after the confirm) does, said before
  // it is done; `paused` is `pausedFor` of the agents for that person.
  // `outbox`: whether the Outbox works here (off, it is not spoken of).
  function assignSentences(agents, person, paused = [], outbox = true) {
    const told = agents.length === 1 ? `@${person} and @${agents[0]} are told.`
      : agents.length === 2 ? `@${person} and both agents are told.`
        : `@${person} and the ${agents.length} agents are told.`;
    return {
      head: `@${person} becomes the coworker of ${names(agents)}.`,
      lines: [
        ...(outbox ? [`${agents.length === 1 ? "The agent's" : "Each agent's"} Outbox keeps its policy, check step and rules; what waits for you now waits for @${person}.`] : []),
        `${told} ${seatsLine(paused, person)}`,
      ],
    };
  }

  // What a Change under Works with others does, said under the card while another
  // person is chosen. Pass seats exist only while the coworker rules are on;
  // `paused` is `pausedFor` of the agent for the new person.
  // `waiting` and `rules` are counts its approver reads; for another
  // person's agent the Master reads neither, and the sentence says the parts.
  function changeSentence({ agent, from, to, waiting, rules, rulesOn = false, paused = [] }) {
    // Off with the rules, there is no Outbox to speak of.
    if (!rulesOn) return `Changing to @${to}: @${from}, @${to} and @${agent} are told; seats stay where they are.`;
    const known = Number.isFinite(waiting) && Number.isFinite(rules);
    const outbox = !known ? "its Outbox (policy, check step and rules)"
      : `its Outbox (policy, check step, ${rules ? plural(rules, "rule") : "no rules"})`;
    const goes = !known ? `its waiting messages and ${outbox} go`
      : waiting ? `its ${plural(waiting, "waiting message")} and ${outbox} go` : `${outbox} goes`;
    const floors = list(paused).flatMap(p => p.floors);
    const seats = floors.length ? `; seats @${from}'s pass gave end, and it will be paused on the ${floors.length === 1 ? "floor" : "floors"} ` +
        `${listed(floors)}, where @${to} is not (it stays a member)`
        : `; seats @${from}'s pass gave end, other seats stay`;
    return `Changing to @${to}: ${goes} with it to @${to}; @${from}, @${to} and @${agent} are told${seats}.`;
  }

  // The agents with no coworker a person sees: the first few, unless all.
  function askableShown(askable, all) {
    const every = list(askable);
    const shown = all ? every : every.slice(0, ASKABLE_SHOWN);
    return { shown, more: every.length - shown.length };
  }

  // ---- An agent's Outbox per loca (agentlocas.js) ------------------------

  // The four levels of one loca, in plain words, the least strict first.
  const LEVELS = [
    { value: "free", label: "Free" },
    { value: "me", label: "I check" },
    { value: "advise", label: "Model advises me" },
    { value: "send", label: "Model sends what passes" },
  ];
  function levelLabel(level) { return LEVELS.find(l => l.value === level)?.label || String(level || ""); }
  // The levels a select offers: the ones the server allows (`allowed`),
  // and the one chosen (`current`) when it is not among them.
  function levelOptions(allowed, current) {
    const words = list(allowed);
    return LEVELS.filter(l => words.includes(l.value) || l.value === current);
  }
  // An agent's default in words, from its Outbox as the tab's list gives it:
  // the approver reads its policy and check step, in their own words; anyone
  // else (the Master beside its coworker) that its coworker checks.
  function defaultWords(outbox) {
    if (!outbox?.policy) return "";
    if (outbox.policy === "free") return "Free";
    if (!outbox.check) return outbox.policy === "outside" ? "its coworker checks, outside their own places" : "its coworker checks";
    const check = levelLabel(outbox.check);
    return outbox.policy === "outside" ? `${check}, outside our places` : check;
  }
  // What a loca's level is, under its name: who chose it when (`when`, in
  // words) and what holds in its place where it cannot, that its approver
  // keeps the default there, that the default holds until they choose, or
  // that it simply does (their own places, the Lobby).
  function levelSays(row, when) {
    const by = `@${row.set_by || "someone"}${when ? ` · ${when}` : ""}`;
    if (row.chosen) return `set by ${by}${row.in_force !== row.level ? ` · now: ${levelLabel(row.in_force)}` : ""}`;
    if (row.kept_default) return `follows the default · kept by ${by}`;
    return row.to_choose ? "the default holds until you choose" : "default";
  }
  // How an agent's locas stand: those it is in that ask its approver, and
  // the free ones.
  function locaSummary(locas) {
    const here = list(locas).filter(l => l?.present);
    const free = here.filter(l => l.in_force === "free").length;
    return { ask: here.length - free, free, count: here.length };
  }
  // Rows (each with `kind`: ground, floor, private or hidden, and a floor
  // `{id, name}` for a floor's) in groups: the Ground floor, each floor by
  // name, Birebirs and My loca, then the locas the viewer cannot see
  // (`beside`: its coworker, for the Master beside them).
  function locaGroups(rows, beside = "") {
    const groups = new Map();
    const order = { ground: 0, floor: 1, private: 2, hidden: 3 };
    const named = { ground: "Ground floor", private: "Birebirs and My loca", hidden: `Locas ${beside ? `@${beside}` : "you"} cannot see` };
    for (const row of list(rows)) {
      const kind = order[row?.kind] === undefined ? "ground" : row.kind;
      const key = kind === "floor" ? `floor:${row.floor?.id || ""}` : kind;
      if (!groups.has(key)) {
        groups.set(key, { key, kind, floor: kind === "floor" ? row.floor : null, name: kind === "floor" ? String(row.floor?.name || "A floor") : named[kind], rows: [] });
      }
      groups.get(key).rows.push(row);
    }
    return [...groups.values()].sort((a, b) => order[a.kind] - order[b.kind] || a.name.localeCompare(b.name));
  }

  return { ASKABLE_SHOWN, tabShown, filters, firstFilter, where, names, pausedFor, seatsLine, assignSentences, changeSentence, askableShown,
    LEVELS, levelLabel, levelOptions, defaultWords, levelSays, locaSummary, locaGroups };
})();
