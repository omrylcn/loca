"use strict";
// The microphone's addressees are ordinary, visible mentions in the draft.
// Retain only the prefix we inserted verbatim; never rewrite someone's prose.
//
// Nobody is addressed unless the person chose it in the panel. The choice is
// kept for that person in that loca, on this device (locaSpeechMemory in
// speech.js), by principal id: a later namesake is not addressed, and someone
// chosen who is not in the loca adds no mention until they are back.
//
// Mentions are written only when the person picks them here or dictation
// starts, never later by a change of who is at the table: a roster change can
// only take back a generated mention whose person left or changed name. A
// draft the composer runs as a command (@goal, @lead) gets none: decided when
// dictation starts and again at Send, never while the person types.
(function wireVoiceRecipients() {
  const field = $("voiceRecipients"), list = $("voiceRecipientList"), input = $("msg");
  const all = $("voiceAll"), note = $("voiceRecipientNote");
  if (!field || !list || !input || !all || !note) return;
  const CHOICES_KEY = "loca-speech-choices";
  const memory = () => window.locaSpeechMemory;
  // chosen: principal id -> the name this page last saw for it (only labels
  // someone away; never stored, never addresses). managed: the prefix in the
  // draft we wrote; owned: the [id, name] pairs in it ("all" for everyone).
  let chosen = new Map(), everyone = false, managed = "", owned = [];
  let scope = "", fingerprint = "", bookmark = null, reviewPending = false;
  function rememberSelection() {
    // Chromium can reset a blurred textarea's native selection after a
    // programmatic prefix edit. Keep the user's caret across panel clicks.
    if (!bookmark || bookmark.value !== input.value || document.activeElement === input) {
      bookmark = { value: input.value, start: input.selectionStart, end: input.selectionEnd };
    }
    return bookmark;
  }
  function currentScope() {
    return JSON.stringify([state.buildingGen, state.server, state.room, state.principalId, state.name]);
  }
  function members() {
    return (state.members || []).filter(m => m.principal_id && m.name !== state.name
      && /^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(m.name));
  }
  const present = id => members().find(m => m.principal_id === id);
  function allAllowed() { return !isDm(state.room) && (!isLobbyRoom(state.room) || isAdmin()); }
  // What api.js sendFrom runs as a command rather than posting: a mention in
  // front would turn it into ordinary chat. The composer reads no slash
  // commands from text (/stop is its own button), so "/..." is prose.
  function isCommand(text) {
    const t = text.trim();
    return !!parseGoalCommand(t) || !!parseLeadCommand(t);
  }
  // The name of someone away, from what this page already knows by id.
  function knownName(id) {
    for (const [list, key] of [[state.people, "principal_id"], [state.ranks, "principal_id"], [state.profilesList, "id"]]) {
      const found = Array.isArray(list) ? list.find(p => p[key] === id) : null;
      if (typeof found?.name === "string" && found.name) return found.name;
    }
    return chosen.get(id) || "";
  }
  // The mentions the choice puts in a draft now: [id, name] pairs.
  function wanted() {
    if (isDm(state.room)) return [];
    if (everyone) return allAllowed() ? [["all", "all"]] : [];
    return Array.from(chosen.keys(), id => present(id)).filter(Boolean).map(m => [m.principal_id, m.name]);
  }
  const stillValid = ([id, name]) => id === "all" ? everyone && allAllowed() : present(id)?.name === name;
  function useSaved(saved) {
    everyone = !!saved?.everyone;
    chosen = new Map((saved?.mentions || []).map(id => [id, present(id)?.name || chosen.get(id) || ""]));
  }
  // Another tab may have changed the choice since this one read it.
  function sync() {
    const saved = memory()?.peek(state.server, state.principalId, state.room);
    if (saved) useSaved(saved);
    return !!saved;
  }
  function keep() {
    memory()?.keepChoice(state.server, state.principalId, state.room, { everyone, mentions: chosen.keys() });
  }
  // Replace the first `oldLength` characters (our prefix) with `prefix`.
  function writePrefix(prefix, oldLength) {
    const { start, end } = rememberSelection();
    input.setRangeText(prefix, 0, oldLength, "preserve");
    const delta = prefix.length - oldLength;
    input.setSelectionRange(Math.max(prefix.length, start + delta), Math.max(prefix.length, end + delta));
    bookmark = { value: input.value, start: input.selectionStart, end: input.selectionEnd };
    input.dispatchEvent(new Event("input", { bubbles: true }));
    autoGrow();
  }
  const prefixOf = pairs => pairs.length ? pairs.map(([, name]) => `@${name}`).join(" ") + " " : "";
  function apply() {
    const oldLength = managed && input.value.startsWith(managed) ? managed.length : 0;
    const rest = input.value.slice(oldLength);
    const command = isCommand(rest), now = command ? [] : wanted();
    const named = new Set(mentionedNames(rest));
    const pairs = now.filter(([, name]) => !named.has(name.toLowerCase()));
    const prefix = prefixOf(pairs);
    rememberSelection();
    if (now.length) {
      // A restored scalar target must not silently broaden the chosen mentions.
      $("target").value = "";
      $("target").dispatchEvent(new Event("change", { bubbles: true }));
    }
    managed = prefix; owned = pairs;
    if (input.value !== prefix + rest) writePrefix(prefix, oldLength);
  }
  // Take back generated mentions whose person left or changed name. Adds
  // nothing. True when the draft changed.
  function prune() {
    if (!managed || !input.value.startsWith(managed)) return false;
    const keepPairs = owned.filter(stillValid);
    if (keepPairs.length === owned.length) return false;
    const old = managed.length;
    managed = prefixOf(keepPairs); owned = keepPairs;
    writePrefix(managed, old);
    return true;
  }
  // At Send: a prefix in front of what turned out to be a command goes.
  function settleCommand() {
    if (!managed || !input.value.startsWith(managed) || !isCommand(input.value.slice(managed.length))) return;
    const old = managed.length;
    managed = ""; owned = [];
    writePrefix("", old);
  }
  // The draft was sent, or put back after a failed send: its prefix is no
  // longer ours to keep in step, so a later edit never strips a mention
  // that belongs to that message. The next dictation adds the chosen
  // mentions again, but not those the draft already names.
  function forgetDraft() {
    managed = ""; owned = []; fingerprint = ""; bookmark = null; reviewPending = false;
  }
  function reset() {
    const prefix = managed;
    managed = "";
    if (prefix && input.value.startsWith(prefix)) {
      const { start, end } = rememberSelection();
      input.setRangeText("", 0, prefix.length, "preserve");
      input.setSelectionRange(Math.max(0, start - prefix.length), Math.max(0, end - prefix.length));
      input.dispatchEvent(new Event("input", { bubbles: true }));
      autoGrow();
    }
    // A change of loca or person: the next refresh brings back the choice
    // remembered for the new one.
    chosen = new Map(); everyone = false;
    forgetDraft(); scope = "";
    all.checked = false; list.innerHTML = "";
  }
  function row(id, label, checked, away) {
    const item = document.createElement("label");
    const check = document.createElement("input");
    check.type = "checkbox"; check.value = id; check.checked = checked;
    const text = document.createElement("span");
    text.textContent = label;
    item.append(check, text);
    if (away) item.classList.add("away");
    list.appendChild(item);
  }
  function refresh() {
    const now = currentScope();
    if (scope !== now) { reset(); scope = now; useSaved(memory()?.choice(state.server, state.principalId, state.room)); }
    const people = members();
    const next = JSON.stringify([now, people.map(m => [m.principal_id, m.name, m.full_name]), allAllowed()]);
    if (next === fingerprint) return;
    fingerprint = next;
    field.classList.toggle("hidden", isDm(state.room));
    if (isDm(state.room)) { chosen.clear(); everyone = false; return; }
    if (prune()) {
      // The observer may run well before Send. Keep the review stop until
      // Send explicitly acknowledges it, even after the prefix is gone.
      reviewPending = true;
      document.dispatchEvent(new Event("voice-recipients-change"));
    }
    // A remembered @all where it is not allowed stays shown, and can be
    // unticked; it adds no mention.
    all.checked = everyone; all.disabled = !allAllowed() && !everyone;
    note.textContent = (reviewPending ? "Recipients changed. Review the draft before sending." : allAllowed()
      ? "Added mentions are visible in your message. Existing mentions and replies still apply."
      : "Only the Master or a Smaster can ask everyone in the Lobby.")
      + " Dictation adds them; a message you only type gets none.";
    list.innerHTML = "";
    for (const person of people) {
      row(person.principal_id, `${person.full_name ? person.full_name + " · " : ""}@${person.name}`,
        !everyone && chosen.has(person.principal_id), false);
    }
    // Chosen but not here: shown so they can be unticked.
    for (const id of chosen.keys()) {
      if (everyone || people.some(m => m.principal_id === id)) continue;
      const name = knownName(id);
      row(id, name ? `@${name} · away` : "a member who is away", true, true);
    }
    if (!list.children.length) list.textContent = "No other participants available.";
  }
  function changed() {
    document.dispatchEvent(new Event("voice-recipients-change"));
    apply(); fingerprint = ""; refresh();
  }
  list.addEventListener("change", event => {
    const check = event.target.closest('input[type="checkbox"]');
    if (!check) return;
    const id = check.value, person = present(id);
    if (!person && (check.checked || !chosen.has(id))) { fingerprint = ""; refresh(); return; }
    sync();
    everyone = false;
    if (check.checked) chosen.set(id, person.name); else chosen.delete(id);
    keep(); changed();
  });
  all.addEventListener("change", () => {
    sync();
    everyone = all.checked && allAllowed(); chosen.clear(); keep(); changed();
  });
  window.locaVoiceRecipients = {
    refresh, reset, forgetDraft, apply, rememberSelection,
    // Send's check: false when the recipients changed under the draft, which
    // the person reviews first. A prefix in front of a command goes first.
    readyToSend() {
      settleCommand();
      const before = input.value;
      refresh();
      const pending = reviewPending;
      reviewPending = false; fingerprint = "";
      return input.value === before && !pending;
    },
    snapshot: () => ({ scope: currentScope(), owned: owned.slice() }),
    valid: saved => !!saved && saved.scope === currentScope() && saved.owned.every(stillValid),
  };
  for (const type of ["select", "keyup", "mouseup", "focus", "input"]) {
    input.addEventListener(type, () => { if (document.activeElement === input) rememberSelection(); });
  }
  input.addEventListener("input", () => {
    if (managed && !input.value.startsWith(managed)) { managed = ""; owned = []; }
  });
  // A choice changed in another tab shows here at once.
  window.addEventListener("storage", event => {
    if (event.key !== null && event.key !== CHOICES_KEY) return;
    if (!scope || scope !== currentScope() || !sync()) return;
    fingerprint = "";
    if (!$("voicePanel").classList.contains("hidden")) refresh();
  });
  // Roster changes redraw only while the panel is open; reset hooks handle
  // a change of room/identity even when it is closed.
  new MutationObserver(() => {
    if (!$("voicePanel").classList.contains("hidden")) refresh();
  }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["class"] });
})();
