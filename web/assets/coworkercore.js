"use strict";
// People › Coworker's pure decisions: when the tab shows, the Master's filters and counts, the sentences before a change and where it pauses.
//
// No page, no clock, no request: coworkermanage.js paints what these say and
// tests/browser/coworker-outbox-core.spec.js checks them on their own. A
// `view` is GET /coworker/agents as the server answers it.
const coworkerCore = (() => {
  // How many agents with no coworker a person sees before "Show all".
  const ASKABLE_SHOWN = 2;
  const list = value => (Array.isArray(value) ? value : []);
  const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

  // The tab is there for the Master, and for a person with something to
  // do in it: an agent they approve (and so its waiting messages), an entry
  // or a coworker request to answer. Whatever the switch says.
  function tabShown(view, master) {
    if (!view) return false;
    return master || list(view.agents).length > 0 || list(view.requests).length > 0
      || list(view.coworker_requests).length > 0;
  }

  // The Master's three lists and their counts: Mine (agents whose coworker
  // they are by an accept), No coworker, Everyone's (every person's agents).
  function filters(view) {
    const everyone = list(view?.everyone).reduce((n, group) => n + list(group.agents).length, 0);
    return [
      { id: "mine", label: "Mine", count: list(view?.agents).length },
      { id: "none", label: "No coworker", count: list(view?.unclaimed).length },
      { id: "everyone", label: "Everyone's", count: everyone },
    ];
  }
  // The list the Master sees first: the agents with no coworker while there
  // are any, else everyone's.
  function firstFilter(view) {
    return list(view?.unclaimed).length ? "none" : "everyone";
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

  // What a Change in Everyone's does, said under the card while another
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

  return { ASKABLE_SHOWN, tabShown, filters, firstFilter, names, pausedFor, seatsLine, assignSentences, changeSentence, askableShown };
})();
