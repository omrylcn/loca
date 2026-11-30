"use strict";
// The Loca Wiki tab: reading and editing pages and the Wiki settings, with
// snapshots kept to one room/context. Rendering uses textContent:
// wiki prose and source-linked quotations are data, never executable markup.
let wikiFetchSequence = 0;
let wikiSnapshot = null;
let wikiPageSlug = "overview";
let wikiEditDraft = null;
let wikiActionBusy = false;
let wikiShareOperation = null;
let wikiUpdateOperation = null;

function wikiEditIdentity() {
  return { server: serverBase(), session: state.session, name: state.name, principal: state.principalId };
}

function wikiEditIdentityMatches(draft) {
  const current = wikiEditIdentity();
  return draft && Object.keys(current).every(key => current[key] === draft.identity[key]);
}

function stashWikiPageDraft() {
  if (wikiEditDraft && !$("wikiPageEdit").classList.contains("hidden")) {
    wikiEditDraft.title = $("wikiPageTitle").value;
    wikiEditDraft.body = $("wikiPageBody").value;
  }
}

function resetWikiForRoom() {
  stashWikiPageDraft();
  $("wikiPageEdit").classList.add("hidden");
  $("wikiPageTitle").value = ""; $("wikiPageBody").value = "";
  ++wikiFetchSequence; // Invalidate in-flight reads, including same-room reconnects.
  wikiSnapshot = null;
  wikiPageSlug = "overview";
  $("wikiPages").replaceChildren();
  $("wikiIndex").replaceChildren();
  $("wikiStatus").textContent = state.room ? "Loading wiki…" : "Select a loca.";
  $("wikiEditor").disabled = false;
  toggleWikiSettings(false);
  toggleWikiCompose(null);
  wikiShareOperation = null; wikiUpdateOperation = null;
  $("wikiShareStatus").textContent = ""; $("wikiUpdateStatus").textContent = "";
  $("wikiUpdateText").value = "";
  renderWikiEditor();
}

function toggleWikiCompose(panel) {
  if (!isLocaOperator() || wikiSnapshot?.room !== state.room) panel = null;
  for (const [form, control] of [["wikiShare", "wikiSendPage"], ["wikiUpdate", "wikiRequestUpdate"]]) {
    $(form).classList.toggle("hidden", panel !== form);
    $(control).setAttribute("aria-expanded", String(panel === form));
  }
  if (panel) { toggleWikiSettings(false); $(panel === "wikiShare" ? "wikiShareTarget" : "wikiUpdateText").focus(); }
}

function toggleWikiSettings(open = $("wikiConfig").classList.contains("hidden")) {
  open = open && isLocaOperator();
  if (open) toggleWikiCompose(null);
  $("wikiConfig").classList.toggle("hidden", !open);
  $("wikiSettingsToggle").setAttribute("aria-expanded", String(open));
  if (open) $("wikiSettingsClose").focus();
}

function renderWikiEditor() {
  const allowed = isLocaOperator() && !!state.room;
  $("wikiEditorControl").classList.toggle("hidden", !allowed);
  $("wikiSettingsToggle").classList.toggle("hidden", !allowed);
  $("wikiEditPage").classList.toggle("hidden", !allowed || !wikiSnapshot);
  $("wikiSendPage").classList.toggle("hidden", !allowed || !wikiSnapshot);
  $("wikiRequestUpdate").classList.toggle("hidden", !allowed || !wikiSnapshot);
  $("wikiRequestUpdate").disabled = !wikiSnapshot?.editor_name;
  if (!wikiEditIdentityMatches(wikiEditDraft)) wikiEditDraft = null;
  if (!allowed || !wikiEditDraft || wikiEditDraft.room !== state.room) {
    $("wikiPageEdit").classList.add("hidden");
    $("wikiPageTitle").value = ""; $("wikiPageBody").value = "";
  }
  if (!allowed) { toggleWikiSettings(false); toggleWikiCompose(null); }
  const current = wikiSnapshot?.room === state.room ? wikiSnapshot.editor_name || "" : "";
  const members = [...(state.members || []), ...(state.seatedAway || [])];
  const names = [...new Set(members.filter(m => (m.type || m.kind) === "agent").map(m => m.name))].sort((a, b) => a.localeCompare(b));
  if (current && !names.includes(current)) names.push(current);
  const select = $("wikiEditor");
  select.replaceChildren(new Option(current ? "Choose another editor" : "Not assigned", ""));
  if (current) select.options[0].disabled = true;
  for (const name of names) select.add(new Option(name, name));
  select.value = current;
  const recipient = $("wikiShareTarget"), previous = recipient.value;
  recipient.replaceChildren(new Option("Choose a room agent", ""));
  for (const name of names) recipient.add(new Option(name, name));
  if (names.includes(previous)) recipient.value = previous;
  $("wikiUpdateEditor").textContent = current || "the editor (not assigned)";
  // Everyone reads who keeps these pages; those who run the loca also pick
  // the editor in the control above the page.
  $("wikiEditorName").innerHTML = current
    ? `Editor: <span class="pagestar" aria-hidden="true">*</span> ${esc(current)}` : "";
}

function renderWikiPages() {
  $("wikiPages").replaceChildren(); $("wikiIndex").replaceChildren();
  if (wikiSnapshot && wikiSnapshot.room !== state.room) return;
  const pages = [...(wikiSnapshot?.pages || [])].sort((a, b) => {
    const order = { overview: 0, working: 1 };
    return (order[a.slug] ?? 2) - (order[b.slug] ?? 2) || a.title.localeCompare(b.title);
  });
  if (!pages.some(p => p.slug === wikiPageSlug)) wikiPageSlug = pages[0]?.slug || "overview";
  const empty = !pages.some(p => p.body.trim());
  if (empty) {
    const box = document.createElement("div"); box.className = "wikiempty";
    const glyph = document.createElement("span"); glyph.className = "wikiemptyglyph"; glyph.textContent = "◇";
    const title = document.createElement("h3"); title.textContent = "A shared place for what matters.";
    const description = document.createElement("p");
    description.textContent = wikiSnapshot ? "Your editor is assigned. No published content yet." : "This loca's wiki has not been prepared yet.";
    box.append(glyph, title, description);
    if (!wikiSnapshot && isLocaOperator()) {
      const button = document.createElement("button"); button.className = "wikiprimary"; button.textContent = "Choose an editor";
      button.onclick = () => $("wikiEditor").focus(); box.append(button);
    }
    $("wikiPages").append(box);
  }
  for (const page of pages) {
    const link = document.createElement("button"); link.type = "button"; link.textContent = page.title;
    link.className = page.slug === wikiPageSlug ? "active" : "";
    link.setAttribute("aria-current", page.slug === wikiPageSlug ? "page" : "false");
    link.onclick = () => { stashWikiPageDraft(); $("wikiPageEdit").classList.add("hidden"); toggleWikiCompose(null); wikiPageSlug = page.slug; renderWikiPages(); }; $("wikiIndex").append(link);
    if (page.slug !== wikiPageSlug || empty) continue;
    const section = document.createElement("article"); section.className = "wikidocument";
    const head = document.createElement("div"); head.className = "wikidochead";
    const heading = document.createElement("h1"); heading.textContent = page.title;
    const meta = document.createElement("span"); meta.className = "wikidocmeta";
    const from = page.sources.length ? ` · from ${page.sources.length} message${page.sources.length === 1 ? "" : "s"}` : "";
    meta.textContent = page.revision ? `revision ${page.revision}${from}` : from.slice(3);
    head.append(heading);
    if (meta.textContent) head.append(meta);
    const body = document.createElement("div"); body.className = "markdown wikibody";
    body.innerHTML = renderMarkdown(page.body || "No content yet."); section.append(head, body);
    if (page.sources.length) {
      const sources = document.createElement("footer"); sources.className = "wikisources"; sources.append("Source messages ");
      for (const id of page.sources) {
        const button = document.createElement("button"); button.textContent = `#${id}`;
        button.onclick = () => { switchTab("chat"); gotoMsg(id); }; sources.append(button);
      }
      section.append(sources);
    }
    $("wikiPages").append(section);
  }
}

function beginWikiPageEdit() {
  if (!isLocaOperator() || wikiSnapshot?.room !== state.room) return;
  toggleWikiCompose(null);
  stashWikiPageDraft();
  if (wikiEditDraft && wikiEditIdentityMatches(wikiEditDraft) &&
      (wikiEditDraft.room !== state.room || wikiEditDraft.slug !== wikiPageSlug)) {
    $("wikiStatus").textContent = "A draft is still open. Return to its page and save or discard it first.";
    return;
  }
  const page = wikiSnapshot.pages.find(value => value.slug === wikiPageSlug);
  if (!page) return;
  if (!wikiEditDraft) wikiEditDraft = { identity: wikiEditIdentity(), room: state.room,
    slug: page.slug, revision: wikiSnapshot.revision, title: page.title, body: page.body,
    original: { title: page.title, body: page.body, revision: page.revision, sources: [...page.sources] } };
  wikiEditDraft.context = state.locaContext;
  $("wikiPageTitle").value = wikiEditDraft.title;
  $("wikiPageBody").value = wikiEditDraft.body;
  $("wikiEditStatus").textContent = `Draft based on revision ${wikiEditDraft.revision}.`;
  $("wikiPageEdit").classList.remove("hidden");
  $("wikiPageBody").focus();
}

function cancelWikiPageEdit() {
  wikiEditDraft = null;
  $("wikiPageEdit").classList.add("hidden");
  $("wikiPageTitle").value = ""; $("wikiPageBody").value = "";
}

async function saveWikiPageEdit() {
  stashWikiPageDraft();
  const draft = wikiEditDraft;
  const current = () => wikiEditDraft === draft && wikiEditIdentityMatches(draft) &&
    draft.room === state.room && draft.context === state.locaContext && isLocaOperator();
  if (!current() || $("wikiPageSave").disabled) return;
  const title = draft.title, body = draft.body;
  const changesContent = title !== draft.original.title || body !== draft.original.body || draft.original.sources.length !== 0;
  if (!title.trim() || new TextEncoder().encode(title).length > 256 || new TextEncoder().encode(body).length > 32768) {
    $("wikiEditStatus").textContent = "Use a title up to 256 bytes and a page up to 32 KiB. Your draft is kept."; return;
  }
  $("wikiPageSave").disabled = true;
  $("wikiPageCancel").disabled = true;
  // Freeze the submitted values until verification; later typing must not be
  // mistaken for what was accepted by the server.
  $("wikiPageTitle").readOnly = true; $("wikiPageBody").readOnly = true;
  $("wikiEditStatus").textContent = "Saving and checking this page…";
  const url = `${draft.identity.server}/rooms/${encodeURIComponent(draft.room)}/wiki/pages/${encodeURIComponent(draft.slug)}`;
  try {
    const response = await fetch(url, { method: "PUT", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ expected_revision: draft.revision, title, body }) });
    if (!current()) return;
    if (response.status === 409) throw new Error("Wiki changed while you were editing. Your draft is kept; refresh and compare before saving again.");
    if (!response.ok) throw new Error(`Could not save (HTTP ${response.status}). Your draft is kept.`);
    const receipt = await response.json();
    if (!current()) return;
    if (receipt.room !== draft.room || receipt.slug !== draft.slug || !Number.isSafeInteger(receipt.revision) ||
        receipt.revision !== draft.revision + Number(changesContent)) throw new Error("Save receipt could not be verified. Your draft is kept.");
    const read = await fetch(url, { headers: adminHeaders() });
    if (!current()) return;
    if (!read.ok) throw new Error("Save was accepted but readback failed. Your draft is kept; do not blindly resend.");
    const saved = await read.json();
    if (!current()) return;
    const expectedPageRevision = changesContent ? receipt.revision : draft.original.revision;
    if (saved.room !== draft.room || saved.page?.slug !== draft.slug || saved.page.revision !== expectedPageRevision ||
        saved.page.title !== title || saved.page.body !== body || saved.page.sources?.length !== 0) {
      throw new Error("Save was accepted but the current page differs. Your draft is kept; refresh and compare.");
    }
    cancelWikiPageEdit();
    await fetchWiki();
    if (state.room === draft.room && state.locaContext === draft.context && wikiEditIdentityMatches(draft))
      $("wikiStatus").textContent = `Page saved and verified · revision ${receipt.revision}. Review progress was not changed.`;
  } catch (error) {
    if (current()) $("wikiEditStatus").textContent = String(error.message || error);
  } finally {
    $("wikiPageSave").disabled = false; $("wikiPageCancel").disabled = false;
    $("wikiPageTitle").readOnly = false; $("wikiPageBody").readOnly = false;
  }
}

async function fetchWiki() {
  if (!extensionOn("wiki")) return;
  const room = state.room, context = state.locaContext;
  const sequence = ++wikiFetchSequence;
  const current = () => room === state.room && context === state.locaContext && sequence === wikiFetchSequence;
  const gen = state.buildingGen;
  $("wikiPages").replaceChildren();
  $("wikiIndex").replaceChildren();
  if (wikiSnapshot?.room !== room) { wikiSnapshot = null; wikiPageSlug = "overview"; toggleWikiSettings(false); }
  renderWikiEditor();
  $("wikiStatus").textContent = "Loading wiki…";
  if (!room) { $("wikiStatus").textContent = "Select a loca."; return; }
  try {
    const response = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/wiki`, { headers: adminHeaders() });
    if (!current()) return;
    if (response.status === 404) {
      wikiSnapshot = null; $("wikiStatus").textContent = "Shared context · No published pages";
      renderWikiEditor(); renderWikiPages(); return;
    }
    if (!response.ok) throw new Error(await response.text() || `HTTP ${response.status}`);
    const wiki = await response.json();
    if (!current()) return;
    if (wiki.room !== room) throw new Error("Wiki response belongs to another loca.");
    $("wikiStatus").textContent = `Revision ${wiki.revision} · last review: ${wiki.reviewed_at ? fmtFull(wiki.reviewed_at) : "never"} · last edit: ${wiki.edited_at ? fmtFull(wiki.edited_at) : "never"} · reviewed through message ${wiki.reviewed_through}`;
    wikiSnapshot = wiki;
    $("wikiAutoEnabled").checked = !!wiki.enabled;
    $("wikiInterval").value = wiki.interval_messages;
    renderWikiEditor(); renderWikiPages();
  } catch (error) {
    if (current() && !buildingStale(gen)) $("wikiStatus").textContent = String(error.message || error);
  }
}

async function configureWiki() {
  if (!isLocaOperator()) return;
  const room = state.room, context = state.locaContext;
  const editor = $("wikiEditor").value, interval = wikiSnapshot?.interval_messages || 30;
  if (!editor) { renderWikiEditor(); return; }
  $("wikiEditor").disabled = true;
  const gen = state.buildingGen;
  try {
    const response = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/wiki/config`, {
      method: "PUT", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ editor, enabled: false, interval_messages: interval }),
    });
    if (room !== state.room || context !== state.locaContext) return;
    if (!response.ok) throw new Error(await response.text() || `HTTP ${response.status}`);
    await fetchWiki();
  } catch (error) {
    if (room === state.room && context === state.locaContext && !buildingStale(gen)) { renderWikiEditor(); $("wikiStatus").textContent = String(error.message || error); }
  } finally { $("wikiEditor").disabled = false; }
}

$("wikiEditPage").addEventListener("click", beginWikiPageEdit);
$("wikiPolicy").addEventListener("submit", async event => {
  event.preventDefault();
  if (!isLocaOperator() || wikiSnapshot?.room !== state.room) return;
  const room = state.room, context = state.locaContext, identity = wikiEditIdentity();
  const current = () => room === state.room && context === state.locaContext &&
    JSON.stringify(identity) === JSON.stringify(wikiEditIdentity()) && isLocaOperator();
  const interval = Number($("wikiInterval").value), enabled = $("wikiAutoEnabled").checked;
  if (!Number.isInteger(interval) || interval < 1 || interval > 1000) {
    $("wikiPolicyStatus").textContent = "Choose 1–1000 messages."; return;
  }
  $("wikiPolicySave").disabled = true;
  try {
    const response = await fetch(`${identity.server}/rooms/${encodeURIComponent(room)}/wiki/config`, {
      method: "PUT", headers: { ...adminHeaders(), "content-type": "application/json" },
      body: JSON.stringify({ editor: wikiSnapshot.editor_name, enabled, interval_messages: interval })
    });
    if (!current()) return;
    if (response.status === 409) throw new Error("Editor worker is not ready. Reconnect its native runtime, then save again.");
    if (!response.ok) throw new Error(`Could not save review settings (${response.status}).`);
    await fetchWiki();
    if (!current()) return;
    if (wikiSnapshot?.enabled !== enabled || wikiSnapshot?.interval_messages !== interval)
      throw new Error("Settings acceptance could not be verified. Refresh before retrying.");
    $("wikiPolicyStatus").textContent = enabled ? "Automatic review enabled and verified." : "Automatic review paused and verified.";
  } catch (error) { if (current()) $("wikiPolicyStatus").textContent = error.message; }
  finally { $("wikiPolicySave").disabled = false; }
});

$("wikiShare").addEventListener("submit", async event => {
  event.preventDefault();
  if (!isLocaOperator() || wikiSnapshot?.room !== state.room || wikiActionBusy) return;
  const slug = wikiPageSlug, page = wikiSnapshot.pages.find(p => p.slug === slug);
  const target = $("wikiShareTarget").value.trim();
  if (!target || !page?.body.trim() || !page.revision) { $("wikiShareStatus").textContent = "Choose an agent and a published page first."; return; }
  if (wikiEditDraft?.room === state.room && wikiEditDraft.slug === slug) {
    $("wikiShareStatus").textContent = "Save or discard this page's draft before sending the published page."; return;
  }
  const signature = JSON.stringify([wikiEditIdentity(), state.room, state.locaContext, slug, target, page.revision]);
  if (wikiShareOperation?.signature !== signature) wikiShareOperation = wikiNewOperation(signature, {
    kind: "announce", target: null,
    // A passive receipt must not contain mention tokens: even announcements
    // containing an exact @name can wake that identity.
    text: `Wiki page \`${slug}\` selected for ${target.replaceAll("@", "＠")}'s next turn. Model-context acceptance is not yet confirmed.`,
  });
  const operation = wikiShareOperation, current = () => wikiOperationCurrent(operation);
  if (operation.done) { $("wikiShareStatus").textContent = `Already sent · Chat #${operation.messageId}.`; return; }
  wikiActionBusy = true;
  $("wikiShareSend").disabled = true;
  $("wikiShareTarget").disabled = true;
  try {
    if (!operation.selected) {
      const response = await fetch(`${operation.identity.server}/rooms/${encodeURIComponent(operation.room)}/wiki/context/offer`, {
        method:"POST", headers:operation.headers, signal: AbortSignal.timeout(15000),
        body:JSON.stringify({target,slugs:[slug],reason:"operator selected this page"})
      });
      if (!current()) return;
      if (!response.ok) throw new Error(`Page selection failed (${response.status}); no Chat receipt sent.`);
      const receipt = await response.json();
      if (!current()) return;
      if (receipt.offered !== true) throw new Error("Selection receipt unavailable; no Chat receipt sent.");
      operation.selected = true;
    }
    await wikiPostOperation(operation);
    if (current()) $("wikiShareStatus").textContent = `Page ${slug} selected for @${target} · Chat #${operation.messageId}. Model-context acceptance is not yet confirmed.`;
  } catch(error) { if(current()) $("wikiShareStatus").textContent=error.message; }
  finally { wikiActionBusy = false; $("wikiShareSend").disabled=false; $("wikiShareTarget").disabled=false; }
});

function wikiNewOperation(signature, payload) {
  return { signature, room: state.room, context: state.locaContext, identity: wikiEditIdentity(),
    headers: adminHeaders({"content-type":"application/json"}),
    payload: { ...payload, sender: state.name, sender_type: "user",
      op_id: globalThis.crypto?.randomUUID?.() || `wiki-${Date.now()}-${Math.random().toString(16).slice(2)}` } };
}
function wikiOperationCurrent(operation) {
  return operation.room === state.room && operation.context === state.locaContext &&
    JSON.stringify(operation.identity) === JSON.stringify(wikiEditIdentity()) && isLocaOperator();
}
async function wikiPostOperation(operation) {
  let response;
  try {
    response = await fetch(`${operation.identity.server}/rooms/${encodeURIComponent(operation.room)}/messages`, {
      method: "POST", headers: operation.headers, body: JSON.stringify(operation.payload), signal: AbortSignal.timeout(15000),
    });
  } catch (_) {
    throw new Error(operation.selected ? "Page selected; Chat receipt is unconfirmed. Send again to check the same operation without duplicating it."
      : "Editor message is unconfirmed. Send again to check the same operation without duplicating it.");
  }
  if (!wikiOperationCurrent(operation)) return;
  if (!response.ok) throw new Error(operation.selected ? `Page selected, but Chat receipt failed (${response.status}). Send again to retry only the receipt.`
    : `Could not send to editor (${response.status}). Your message is kept.`);
  const message = await response.json().catch(() => null);
  if (!wikiOperationCurrent(operation)) return;
  if (!Number.isSafeInteger(message?.id) || message.id <= 0 || message.room !== operation.room ||
      message.text !== operation.payload.text || (message.kind || "say") !== operation.payload.kind ||
      (message.target || null) !== operation.payload.target) {
    throw new Error("Chat receipt could not be verified. Send again to check the same operation.");
  }
  operation.done = true; operation.messageId = message.id;
  onFrame({t:"msg", message}); // HTTP receipt appears now; later WS echo deduplicates by id.
}
$("wikiUpdate").addEventListener("submit", async event => {
  event.preventDefault();
  if (!isLocaOperator() || wikiSnapshot?.room !== state.room || wikiActionBusy) return;
  const editor = wikiSnapshot.editor_name, text = $("wikiUpdateText").value.trim(), slug = wikiPageSlug;
  if (!editor || !text) return;
  const signature = JSON.stringify([wikiEditIdentity(), state.room, state.locaContext, editor, slug, text]);
  if (wikiUpdateOperation?.signature !== signature) wikiUpdateOperation = wikiNewOperation(signature, {
    kind:"say", target:editor,
    text:`Wiki update request for page \`${slug}\`:\n${text}\n\nReview the relevant same-room sources using the isolated Wiki worker described in the Wiki skill contract; report the published revision or an explicit blocker.`,
  });
  const operation = wikiUpdateOperation, current = () => wikiOperationCurrent(operation);
  if (operation.done) { $("wikiUpdateStatus").textContent = `Already sent · Chat #${operation.messageId}.`; return; }
  wikiActionBusy = true; $("wikiUpdateSend").disabled = true; $("wikiUpdateText").readOnly = true;
  try {
    await wikiPostOperation(operation);
    if (current()) $("wikiUpdateStatus").textContent = `Request sent to @${editor} · Chat #${operation.messageId}. Publication is not yet confirmed.`;
  } catch(error) { if(current()) $("wikiUpdateStatus").textContent = error.message; }
  finally { wikiActionBusy = false; $("wikiUpdateSend").disabled = false; $("wikiUpdateText").readOnly = false; }
});
$("wikiSendPage").addEventListener("click", () => toggleWikiCompose($("wikiShare").classList.contains("hidden") ? "wikiShare" : null));
$("wikiRequestUpdate").addEventListener("click", () => toggleWikiCompose($("wikiUpdate").classList.contains("hidden") ? "wikiUpdate" : null));
$("wikiShareClose").addEventListener("click", () => toggleWikiCompose(null));
$("wikiUpdateClose").addEventListener("click", () => toggleWikiCompose(null));
$("wikiPageCancel").addEventListener("click", cancelWikiPageEdit);
$("wikiPageEdit").addEventListener("submit", event => { event.preventDefault(); saveWikiPageEdit(); });

$("wikiPanel").addEventListener("keydown", event => {
  if (event.key === "Escape") toggleWikiCompose(null);
  if (event.key === "Escape" && !$("wikiConfig").classList.contains("hidden")) {
    toggleWikiSettings(false); $("wikiSettingsToggle").focus();
  }
});
