"use strict";
// The microphone's addressees are ordinary, visible mentions in the draft.
// Retain only the prefix we inserted verbatim; never rewrite someone's prose.
(function wireVoiceRecipients() {
  const field = $("voiceRecipients"), list = $("voiceRecipientList"), input = $("msg");
  const all = $("voiceAll"), note = $("voiceRecipientNote");
  if (!field || !list || !input || !all || !note) return;
  const selected = new Map();
  let scope = "", fingerprint = "", managed = "", everyone = false;
  let bookmark = null, reviewPending = false;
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
  function allAllowed() { return !isDm(state.room) && (!isLobbyRoom(state.room) || isAdmin()); }
  function apply() {
    const oldLength = managed && input.value.startsWith(managed) ? managed.length : 0;
    const rest = input.value.slice(oldLength);
    const named = new Set(namedInWords(rest).map(n => n.toLowerCase()));
    const names = everyone ? ["all"] : Array.from(selected.values());
    const missing = names.filter(n => !named.has(n.toLowerCase()));
    const prefix = missing.length ? missing.map(n => `@${n}`).join(" ") + " " : "";
    const { start, end } = rememberSelection();
    if (everyone || selected.size) {
      // A restored scalar target must not silently broaden the chosen mentions.
      $("target").value = "";
      $("target").dispatchEvent(new Event("change", { bubbles: true }));
    }
    managed = prefix;
    if (input.value === prefix + rest) return;
    input.setRangeText(prefix, 0, oldLength, "preserve");
    const delta = prefix.length - oldLength;
    input.setSelectionRange(Math.max(prefix.length, start + delta), Math.max(prefix.length, end + delta));
    bookmark = { value: input.value, start: input.selectionStart, end: input.selectionEnd };
    input.dispatchEvent(new Event("input", { bubbles: true }));
    autoGrow();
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
    selected.clear(); everyone = false; managed = ""; scope = ""; fingerprint = ""; bookmark = null; reviewPending = false;
    all.checked = false; list.innerHTML = "";
  }
  function refresh() {
    const now = currentScope();
    if (scope !== now) { reset(); scope = now; }
    const people = members();
    const next = JSON.stringify([now, people.map(m => [m.principal_id, m.name, m.full_name]), allAllowed()]);
    if (next === fingerprint) return;
    fingerprint = next;
    field.classList.toggle("hidden", isDm(state.room));
    if (isDm(state.room)) { selected.clear(); everyone = false; return; }
    let removed = false;
    for (const [id, name] of selected) {
      if (!people.some(m => m.principal_id === id && m.name === name)) { selected.delete(id); removed = true; }
    }
    if (!allAllowed() && everyone) { everyone = false; removed = true; }
    if (removed) {
      // The observer may run well before Send. Keep the review stop until
      // Send explicitly acknowledges it, even after the prefix is gone.
      reviewPending = true;
      document.dispatchEvent(new Event("voice-recipients-change"));
      apply();
    }
    all.disabled = !allAllowed(); all.checked = everyone;
    note.textContent = reviewPending ? "Recipients changed. Review the draft before sending." : allAllowed()
      ? "Added mentions are visible in your message. Existing mentions and replies still apply."
      : "Only the Master or a Smaster can ask everyone in the Lobby.";
    list.innerHTML = "";
    for (const person of people) {
      const label = document.createElement("label");
      const check = document.createElement("input");
      check.type = "checkbox"; check.value = person.principal_id;
      check.checked = selected.has(person.principal_id);
      const text = document.createElement("span");
      text.textContent = `${person.full_name ? person.full_name + " · " : ""}@${person.name}`;
      label.append(check, text); list.appendChild(label);
    }
    if (!people.length) list.textContent = "No other participants available.";
  }
  function changed() {
    document.dispatchEvent(new Event("voice-recipients-change"));
    apply(); fingerprint = ""; refresh();
  }
  list.addEventListener("change", event => {
    const check = event.target.closest('input[type="checkbox"]');
    if (!check) return;
    const person = members().find(m => m.principal_id === check.value);
    if (!person) { refresh(); return; }
    everyone = false;
    if (check.checked) selected.set(person.principal_id, person.name); else selected.delete(person.principal_id);
    changed();
  });
  all.addEventListener("change", () => {
    everyone = all.checked && allAllowed(); selected.clear(); changed();
  });
  window.locaVoiceRecipients = {
    refresh, reset, apply, rememberSelection,
    takeReview() { const pending = reviewPending; reviewPending = false; fingerprint = ""; return pending; },
    snapshot: () => ({ scope: currentScope(), everyone, selected: Array.from(selected) }),
    valid: saved => !!saved && saved.scope === currentScope()
      && (!saved.everyone || allAllowed())
      && saved.selected.every(([id, name]) => members().some(m => m.principal_id === id && m.name === name)),
  };
  for (const type of ["select", "keyup", "mouseup", "focus", "input"]) {
    input.addEventListener(type, () => { if (document.activeElement === input) rememberSelection(); });
  }
  input.addEventListener("input", () => {
    if (managed && !input.value.startsWith(managed)) managed = "";
  });
  // Roster changes redraw only while the panel is open; reset hooks handle
  // a change of room/identity even when it is closed.
  new MutationObserver(() => {
    if (!$("voicePanel").classList.contains("hidden")) refresh();
  }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["class"] });
})();
