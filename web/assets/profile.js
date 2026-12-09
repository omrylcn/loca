"use strict";
// The Profile panel and person card: roles, appearance, the profile card, access, the account menu.

function profileRoleLabel(role) {
  return String(role || "member").replaceAll("_", " ").toUpperCase();
}

// One's roles in a loca, as shown. Operator is a seat a person is appointed
// to; the Master holds its authority in every loca by rank, not by
// appointment (PRINCIPLES): that is shown as the rank, never as OPERATOR.
function locaRoleLabels(loca) {
  const roles = loca?.roles || [];
  return roles
    .filter(role => role !== "participant" || roles.length === 1)
    .map(role => role === "operator" && loca?.operator_source === "master" ? "MASTER" : profileRoleLabel(role));
}

function profileKindLabel(kind) {
  return kind === "agent" ? "Agent" : "Human";
}

const APPEARANCE_LABELS = {
  theme: { loca: "Loca", calm: "Calm", console: "Console", dark: "Dark", ember: "Ember", contrast: "High contrast", night: "Night", light: "Light", paper: "Paper" },
  accent: {
    teal: "Teal", blue: "Blue", indigo: "Indigo", violet: "Violet", rose: "Rose", orange: "Orange",
    amber: "Amber", green: "Green", sky: "Sky", custom: "Custom colour",
  },
  density: { compact: "Compact", comfortable: "Comfortable", spacious: "Spacious" },
  font_size: { small: "Small", normal: "Normal", large: "Large", larger: "Larger" },
  font_family: { mono: "Mono", sans: "Sans", serif: "Serif" },
  layout: { bubbles: "Cards", flat: "Flat" },
  time_format: { auto: "Device clock", h24: "24-hour", h12: "12-hour", relative: "Relative" },
  measure: { narrow: "Narrow", normal: "Medium", wide: "Wide" },
  own_tint: { on: "Tinted", off: "Plain" },
  motion: { system: "Follow device", reduced: "Reduced" },
};
// The two named groups of the look, each a list of rows: [key, title, hint].
const APPEARANCE_GROUPS = [
  ["Theme", "profileSecTheme", [
    ["theme", "Theme", ""], ["accent", "Accent", ""], ["font_family", "Font", ""],
    ["font_size", "Text", ""], ["density", "Density", ""],
  ]],
  ["Reading", "profileSecReading", [
    ["layout", "Messages", "Cards put yours on the right; flat is one column."],
    ["time_format", "Times", ""],
    ["measure", "Line length", ""],
    ["own_tint", "Your messages", ""],
    ["motion", "Motion", "Reduced stills transitions everywhere in the app."],
  ]],
];

// The three themes as the Appearance board describes them, under each card.
const THEME_DESCRIPTIONS = {
  loca: "Warm paper, Loca's own colours: blue agents, green people, gold Master.",
  calm: "Bright and quiet: white space, one teal accent.",
  console: "Dark, for long evenings; agent state at a glance.",
};
// The reading size each text-size step sets (styles.css data-font-size).
const FONT_SIZE_PX = { small: 12, normal: 13, large: 15, larger: 17 };

function currentAppearance() {
  return state.appearance || cachedAppearance();
}

// One radio as a chip. A theme is drawn as a small picture of itself, an
// accent as its colour, a font in its own face: the chip is its preview.
function appearanceOptionHtml(key, value, prefs) {
  const name = APPEARANCE_LABELS[key][value];
  // While the device picks the theme, no theme card is checked: any of
  // them can then be clicked to choose it instead.
  const checked = prefs[key] === value && !(key === "theme" && followsSystem()) ? " checked" : "";
  let face = `<span>${name}</span>`;
  let kind = "";
  if (key === "accent") {
    kind = " swatchopt";
    face = `<span class="swatch ${value}" title="${name}" aria-hidden="true"></span><span class="visuallyhidden">${name}</span>`;
  } else if (key === "theme") {
    kind = " themeopt";
    face = themeCardHtml(value, name);
    // The radio is named by the theme alone; its line under the card
    // describes it.
    return `<label class="appearanceopt${kind}"><input type="radio" name="appearance-${key}"` +
      ` data-appearance="${key}" value="${value}" aria-label="${name}" aria-describedby="themeDesc-${value}"${checked} />${face}</label>`;
  } else if (key === "font_family") {
    face = `<span class="fontface ${value}">${name}</span>`;
  }
  return `<label class="appearanceopt${kind}"><input type="radio" name="appearance-${key}"` +
    ` data-appearance="${key}" value="${value}"${checked} />${face}</label>`;
}

// A theme as a small picture of the app in it: the sidebar with the open
// loca, two messages (an agent's, a person's) and the composer.
function themeCardHtml(value, name) {
  const tag = value === APPEARANCE_DEFAULTS.theme ? `<span class="tcdefault">default</span>` : "";
  return `<span class="themecard" data-theme-sample="${value}"><span class="tcpage" aria-hidden="true">` +
      `<span class="tcside"><i class="tcbrand"></i><i class="tcsel"></i><i class="tcrow"></i><i class="tcrow short"></i></span>` +
      `<span class="tcmain"><span class="tcmsg"><i class="tcav agent"></i><i class="tcbar"></i></span>` +
      `<span class="tcmsg"><i class="tcav human"></i><i class="tcbar long"></i></span>` +
      `<span class="tccomposer"><i class="tcsend"></i></span></span></span>` +
    `<span class="tchead"><span class="tcname">${name}</span>${tag}</span>` +
    `<span class="tcdesc" id="themeDesc-${value}">${esc(THEME_DESCRIPTIONS[value] || "")}</span></span>`;
}

// Under the themes: follow the device's light or dark scheme. A setting of
// this browser (theme.js followsSystem), so it says so.
function followSystemHtml() {
  const on = followsSystem();
  return `<div class="followsystem"><label class="followsystemlabel"><input type="checkbox" id="followSystem"${on ? " checked" : ""} />` +
    `<span>Follow my system on this browser: Calm when the device is light, Console when it is dark</span></label>` +
    `<small class="appearancehint" id="followSystemNote">${esc(followSystemNote())}</small></div>`;
}

function followSystemNote() {
  if (!followsSystem()) return "Kept on this browser only, not in your profile; your saved theme stays as it is.";
  const now = APPEARANCE_LABELS.theme[systemTheme()];
  return `Kept on this browser only. Now ${now}, as your device is ${systemTheme() === "console" ? "dark" : "light"}; picking a theme above stops following.`;
}

// Beside the size chips: the same four sizes as a slider, kept in step.
function textSizeSliderHtml(prefs) {
  const sizes = APPEARANCE_CHOICES.font_size;
  const index = Math.max(0, sizes.indexOf(prefs.font_size));
  return `<div class="textsize"><label for="appearanceTextSize">Size</label>` +
    `<input type="range" id="appearanceTextSize" min="0" max="${sizes.length - 1}" step="1" value="${index}"` +
    ` aria-valuetext="${esc(textSizeLabel(sizes[index]))}" />` +
    `<output id="appearanceTextSizeValue" for="appearanceTextSize">${esc(textSizeLabel(sizes[index]))}</output></div>`;
}

function textSizeLabel(size) {
  return `${APPEARANCE_LABELS.font_size[size]} · ${FONT_SIZE_PX[size]} px`;
}

// The follow-system box and the size slider, after any change of look.
function syncAppearanceExtras() {
  const prefs = currentAppearance();
  const following = followsSystem();
  const follow = $("followSystem");
  if (follow) follow.checked = following;
  document.querySelectorAll('input[data-appearance="theme"]').forEach(radio => {
    radio.checked = !following && radio.value === prefs.theme;
  });
  const note = $("followSystemNote");
  if (note) note.textContent = followSystemNote();
  const slider = $("appearanceTextSize");
  if (slider) {
    const index = Math.max(0, APPEARANCE_CHOICES.font_size.indexOf(prefs.font_size));
    const label = textSizeLabel(APPEARANCE_CHOICES.font_size[index]);
    if (Number(slider.value) !== index) slider.value = String(index);
    slider.setAttribute("aria-valuetext", label);
    const out = $("appearanceTextSizeValue");
    if (out) out.textContent = label;
  }
}

function appearanceRowHtml(key, title, hint, prefs) {
  const labelId = `appearanceLabel-${key}`;
  const values = key === "theme" ? PICKED_THEMES : APPEARANCE_CHOICES[key];
  const options = values.map(value => appearanceOptionHtml(key, value, prefs)).join("");
  const custom = key === "accent" ? customAccentHtml(prefs) : "";
  // The follow-system box and the size slider sit in their row but outside
  // its radio group.
  const extra = key === "theme" ? followSystemHtml() : key === "font_size" ? textSizeSliderHtml(prefs) : "";
  return `<div class="appearancerow appearancerow-${key}">` +
    `<span id="${labelId}">${title}</span><div class="appearanceopts${key === "theme" ? " themeopts" : ""}" role="radiogroup" aria-labelledby="${labelId}">${options}${custom}</div>` +
    (hint ? `<small class="appearancehint">${hint}</small>` : "") + extra + `</div>`;
}

// A colour of one's own. The browser keeps it readable on the theme
// (theme.js readableAccent) and says so when it had to move it.
function customAccentHtml(prefs) {
  const value = prefs.accent_custom || "#2ee6c8";
  return `<label class="accentpick" title="Choose a custom accent colour">` +
    `<input type="color" id="accentCustomInput" value="${esc(value)}" aria-label="Custom accent colour" />` +
    `<span>Pick…</span></label>`;
}

function customAccentNote(prefs) {
  if (prefs.accent !== "custom" || !prefs.accent_custom) return "";
  const theme = effectiveTheme(prefs);
  const used = readableAccent(prefs.accent_custom, theme);
  return used.adjusted
    ? `Your colour ${prefs.accent_custom} was ${LIGHT_THEMES.includes(theme) ? "darkened" : "lightened"} to ${used.accent} so text in it stays readable (4.5:1) on ${APPEARANCE_LABELS.theme[theme]}.`
    : `${prefs.accent_custom} reads well on ${APPEARANCE_LABELS.theme[theme]}.`;
}

// The sample: two lines drawn with the chat's own rules (layout, font, text
// size, line length, your tint, the time style), so each click previews here
// what it changes in the loca.
function appearanceSampleHtml() {
  const now = Date.now();
  const me = state.profile?.principal;
  const card = me ? cardOf(me) : null;
  const name = state.name || "you";
  return `<div class="row mentioned"><div class="bubble mentioned"><div class="line"><span class="glyph user">.</span>` +
      `<span class="sender user">ada</span><span class="time">${esc(fmtMessageTime(now - 4 * 60_000))}</span></div>` +
      `<div class="body markdown chatmarkdown">Morning <span class="mention">@${esc(name)}</span>, the plan is in the wiki.</div></div></div>` +
    `<div class="row mine"><div class="bubble"><div class="line"><span class="glyph user">.</span>` +
      `<span class="sendercard">${avatarHtml(card, name, "xs")}${card?.full_name ? `<bdi class="fullname">${esc(card.full_name)}</bdi>` : ""}</span>` +
      `<span class="sender user">${esc(name)}</span><span class="time">${esc(fmtMessageTime(now - 60_000))}</span></div>` +
      `<div class="body markdown chatmarkdown">The table is set. 0O 1lI</div></div></div>`;
}

// Personal look: real radio groups, applied instantly, saved per principal.
function profileAppearanceHtml() {
  const prefs = currentAppearance();
  const groups = APPEARANCE_GROUPS.map(([title, id, rows]) =>
    `<section class="psec" id="${id}" aria-labelledby="${id}-h"><h3 class="psechead" id="${id}-h">${title}</h3>` +
    rows.map(([key, label, hint]) => appearanceRowHtml(key, label, hint, prefs)).join("") +
    (id === "profileSecTheme" ? `<div class="accentnote" id="accentNote" role="status">${esc(customAccentNote(prefs))}</div>` : "") +
    `</section>`).join("");
  const sample = `<div class="appearancepreview" id="appearancePreview" aria-hidden="true">${appearanceSampleHtml()}</div>`;
  return `<div class="profileappearance" id="profileAppearance">` +
    `<div class="samplecard"><small>Preview</small>${sample}</div>${groups}` +
    `<div class="appearancefoot"><button type="button" class="pbtn ghost" id="appearanceReset">Reset look to defaults</button>` +
    `<div class="appearancestatus" id="appearanceStatus" role="status"></div></div></div>`;
}

function syncAppearanceInputs() {
  const prefs = currentAppearance();
  document.querySelectorAll("input[data-appearance]").forEach(input => {
    input.checked = prefs[input.dataset.appearance] === input.value;
  });
  const picker = $("accentCustomInput");
  if (picker && prefs.accent_custom) picker.value = prefs.accent_custom;
  refreshAppearanceSample();
}

// What follows a change of look: the sample, the custom-accent note, and the
// times already in the feed.
function refreshAppearanceSample() {
  const sample = $("appearancePreview");
  if (sample) sample.innerHTML = appearanceSampleHtml();
  const note = $("accentNote");
  if (note) note.textContent = customAccentNote(currentAppearance());
  syncAppearanceExtras();
  if (typeof refreshFeedTimes === "function") refreshFeedTimes();
}

function setAppearanceStatus(text) {
  const status = $("appearanceStatus");
  if (status) status.textContent = text;
}

// Server copy wins over the local cache unless the person changed something
// while the read was in flight: their newer click is already being saved.
let appearanceEdits = 0;
async function fetchAppearance() {
  const principal = state.principalId;
  if (!principal) return;
  const editsAtStart = appearanceEdits;
  try {
    const response = await fetch(`${serverBase()}/profile/preferences`, { headers: adminHeaders({}) });
    if (!response.ok) return;
    const prefs = await response.json();
    if (editsAtStart !== appearanceEdits || principal !== state.principalId) return;
    state.appearance = applyAppearance(prefs);
    state.appearancePrincipal = principal;
    cacheAppearance(state.appearance);
    syncAppearanceInputs();
    soundsFromServer(prefs);
  } catch (error) {}
}

let appearanceSaveSequence = 0;
async function saveAppearance(key, value) {
  return saveAppearancePatch({ [key]: value });
}
// Apply at once, keep on this device, then save to the profile. A failed
// save says so and keeps the look here.
async function saveAppearancePatch(patch) {
  appearanceEdits++;
  state.appearance = applyAppearance({ ...currentAppearance(), ...patch });
  cacheAppearance(state.appearance);
  refreshAppearanceSample();
  const sequence = ++appearanceSaveSequence;
  const gen = state.buildingGen;
  try {
    const response = await fetch(`${serverBase()}/profile/preferences`, {
      method: "PUT",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify(patch),
    });
    if (!response.ok) throw new Error(await response.text());
    const saved = await response.json();
    if (sequence !== appearanceSaveSequence) return;
    state.appearance = applyAppearance(saved);
    cacheAppearance(state.appearance);
    setAppearanceStatus("");
    refreshAppearanceSample();
  } catch (error) {
    if (sequence === appearanceSaveSequence && !buildingStale(gen)) setAppearanceStatus("Not saved to your profile; kept on this device.");
  }
}

function resetAppearance() {
  setFollowSystem(false);
  saveAppearancePatch({ ...APPEARANCE_DEFAULTS });
  syncAppearanceInputs();
}

// The account menu's own part: the server this page is signed in to, and the
// one way out, Sign out (app.js signOutHere). Shown whatever else the profile
// could or could not say, so leaving never depends on the profile loading.
function profileServerHtml() {
  return `<div class="profilesession profileserver"><small>Server</small>` +
    `<span class="pserverline"><span id="accountServer">${esc(state.server || serverBase())}</span>` +
    `<button type="button" class="pbtn ghost small" id="accountServerCopy" aria-label="Copy the server address">Copy</button></span></div>`;
}
function profileSignOutHtml() {
  const master = state.profile?.building_role === "master";
  return `<div class="profilesignout"><button type="button" class="leavebtn" id="leaveBtn">Sign out</button>` +
    `<div class="leaveconfirm hidden" id="leaveConfirm" role="alertdialog" aria-label="Sign out of this browser">` +
      `Sign out of this browser? Your loca sessions here close. Your membership and your key stay; ` +
      (master ? "a fresh pairing code signs you in again." : "your key signs you in again.") +
      `<div class="choices"><button type="button" class="no" id="leaveNo">Cancel</button>` +
      `<button type="button" class="yes" id="leaveYes">Sign out</button></div></div>` +
    (master ? "" : profileLeaveBuildingHtml()) + `</div>`;
}

// Leaving the Building is not signing out: the membership ends with every
// seat and key it opened, and only the Master can admit this person again.
// The words already said stay with their locas. Asked twice: the button opens
// the question, and the question takes the word "leave" typed out.
function profileLeaveBuildingHtml() {
  return `<button type="button" class="leavebuildingbtn" id="leaveBuildingBtn">Leave the building…</button>` +
    `<div class="leaveconfirm leavebuilding hidden" id="leaveBuildingConfirm" role="alertdialog" aria-label="Leave the building">` +
      `<b>Leave the building?</b> This ends your membership and gives up every seat you hold. ` +
      `Your past messages stay with their locas. To come back, the Master must admit you again.` +
      `<label class="leavebuildingtype">To leave, type <b>leave</b> <input id="leaveBuildingWord" autocomplete="off" spellcheck="false" /></label>` +
      `<div class="leavebuildingerror hidden" id="leaveBuildingError" role="alert"></div>` +
      `<div class="choices"><button type="button" class="no" id="leaveBuildingNo">Stay</button>` +
      `<button type="button" class="yes danger" id="leaveBuildingYes" disabled>Leave the building</button></div></div>`;
}

// The account menu is redrawn whenever the profile is read again (a loca
// switch, a lead change, every journal entry while the Building view is open).
// A redraw for the same person keeps it as they had it: open, and with the
// Sign out confirmation still asked, so a click aimed at it is not lost to a
// menu that shut under the pointer. A new person (generation) starts closed.
function accountMenuState(box) {
  if (box.dataset.gen !== String(state.buildingGen)) return { open: false, confirming: false };
  const menu = box.querySelector("details.profilemenu");
  return {
    open: !!menu?.open,
    confirming: !!menu?.open && !!box.querySelector("#leaveConfirm:not(.hidden)"),
    // Leaving the building, asked and perhaps half typed, survives a redraw.
    leaving: !!menu?.open && !!box.querySelector("#leaveBuildingConfirm:not(.hidden)"),
    leaveWord: box.querySelector("#leaveBuildingWord")?.value || "",
  };
}
function restoreAccountMenu(box, kept) {
  box.dataset.gen = String(state.buildingGen);
  if (!kept.open) return;
  const menu = box.querySelector("details.profilemenu");
  if (menu) menu.open = true;
  if (kept.confirming) $("leaveConfirm")?.classList.remove("hidden");
  if (kept.leaving && $("leaveBuildingConfirm")) {
    $("leaveBuildingConfirm").classList.remove("hidden");
    $("leaveBuildingWord").value = kept.leaveWord;
    $("leaveBuildingYes").disabled = kept.leaveWord.trim().toLowerCase() !== "leave";
  }
}

// While the person has the account menu open it is theirs: a name half
// typed, an icon picked but not saved, the one-time view of a new key, an
// opened section, the caret. A redraw that only follows the server (a
// journal entry, a lead change, a profile read again) would wipe all of it,
// so it waits until the menu closes. What the person did themselves (saved,
// renamed, made or revoked a key) redraws at once: those paths pass `now`.
// A new person (generation) is always drawn.
let profileRedrawWaiting = false;
function accountMenuInUse(box) {
  return box.dataset.gen === String(state.buildingGen)
    && !!box.querySelector("details.profilemenu")?.open;
}
function profileRedrawMustWait(box, now) {
  if (now || !accountMenuInUse(box)) {
    profileRedrawWaiting = false;
    return false;
  }
  profileRedrawWaiting = true;
  return true;
}
// `toggle` does not bubble: caught on the way down. Opened, the sheet starts
// below the name that opened it, so that name stays in reach to close it.
$("whoami").addEventListener("toggle", event => {
  if (!event.target.matches?.("details.profilemenu")) return;
  if (event.target.open) {
    // The name stands at the foot of the sidebar: the sheet ends above it.
    // A name near the top keeps the sheet below it. A phone's sheet is the
    // whole screen.
    const sheet = event.target.style;
    sheet.removeProperty("--profile-top");
    sheet.removeProperty("--profile-bottom");
    const box = event.target.querySelector("summary")?.getBoundingClientRect();
    if (!box || window.matchMedia("(max-width: 760px)").matches) return;
    if (box.top > window.innerHeight / 2) {
      sheet.setProperty("--profile-bottom", `${Math.round(window.innerHeight - box.top + 6)}px`);
    } else {
      sheet.setProperty("--profile-top", `${Math.round(box.bottom + 6)}px`);
    }
    return;
  }
  if (profileRedrawWaiting) renderProfile();
}, true);

// ---- Small words the panel uses ------------------------------------------
function profileDate(value) {
  return new Date(Number(value)).toLocaleString([], {
    month: "short", day: "numeric", year: "numeric", hour: "2-digit", minute: "2-digit",
  });
}
function profileDay(value) {
  return new Date(Number(value)).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
}
// "in 16 days", "3 hours ago": how far a moment is from now, in plain words.
function profileFromNow(value, now = Date.now()) {
  const diff = Number(value) - now;
  const ahead = diff >= 0;
  const minutes = Math.round(Math.abs(diff) / 60_000);
  const [n, unit] = minutes < 1 ? [0, ""] : minutes < 60 ? [minutes, "minute"]
    : minutes < 60 * 48 ? [Math.round(minutes / 60), "hour"] : [Math.round(minutes / 1440), "day"];
  if (!unit) return ahead ? "in a moment" : "just now";
  const words = `${n} ${unit}${n === 1 ? "" : "s"}`;
  return ahead ? `in ${words}` : `${words} ago`;
}

// The shell every state of the menu shares: the summary (who is signed in)
// and the panel (head, body, Sign out).
function profileShellHtml(summary, body) {
  return `<details class="profilemenu">${summary}` +
    `<div class="profilepanel" role="group" aria-label="Your profile">` +
      `<div class="profilepanelhead"><span>Profile</span><small>Identity &amp; access</small>` +
      `<button type="button" class="profileclose" id="profileClose" aria-label="Close your profile">×</button></div>` +
      `${body}${profileSignOutHtml()}</div></details>`;
}

// Before a profile is read, or when it cannot be: the name, the server and
// Sign out, nothing more.
function profileFallbackHtml(text) {
  const summary = `<summary><span class="profileidentity"><span class="profileglyph">${avatarHtml(null, state.name, "sm")}</span>` +
    `<span><b>${esc(state.name)}</b><small>connected as ${esc(state.name)}</small></span></span>` +
    `<span class="profilechevron" aria-hidden="true">›</span></summary>`;
  return profileShellHtml(summary, `<div class="profileempty">${text}</div>${profileServerHtml()}`);
}

function profileSummaryHtml(principal) {
  const card = cardOf(principal);
  // The avatar stands in the glyph's place; the label beside it is the name.
  const label = card ? { ...card, icon: "", avatar_color: "" } : null;
  // Under the name: the Building rank when there is one, in its colour.
  const role = state.profile?.building_role;
  const rank = role === "master" ? "Master" : role === "smaster" ? "Smaster" : "";
  const sub = rank ? `<small class="profilerank">${rank}</small>` : `<small>You · ${profileKindLabel(principal.kind)}</small>`;
  return `<summary aria-label="Open your account menu"${rank ? ` data-rank="${role}"` : ""}>` +
    `<span class="profileidentity"><span class="profileglyph">${avatarHtml(card, principal.display_name, "sm")}</span>` +
      `<span><b>${personLabelHtml(principal.display_name, label)}</b>${sub}</span></span>` +
    `<span class="profilechevron" aria-hidden="true">›</span></summary>`;
}

// The sections, in reading order. On a wide screen the look (Theme,
// Reading) stands in a second column beside who and where you are.
const PROFILE_NAV = [
  ["profileSecYou", "You"], ["profileSecPlace", "Where you are"], ["profileSecAccess", "Session and access"],
  ["profileSecTheme", "Theme"], ["profileSecReading", "Reading"], ["profileSecSounds", "Sounds"],
  ["profileSecDesktop", "Desktop notifications"], ["profileSecAbout", "About"],
];
function profileNavHtml() {
  return `<nav class="profilenav" aria-label="Profile sections">` +
    PROFILE_NAV.filter(([id]) => id !== "profileSecDesktop" || desktopSectionShown()).map(([id, label]) => `<button type="button" class="pnavbtn" data-profile-jump="${id}">${label}</button>`).join("") +
    `</nav>`;
}

function renderProfile(now = false) {
  const box = $("whoami");
  if (profileRedrawMustWait(box, now)) return;
  const profile = state.profile;
  const kept = accountMenuState(box);
  if (!profile?.principal) {
    box.innerHTML = profileFallbackHtml("Profile is available after you take a seat.");
    restoreAccountMenu(box, kept);
    box.classList.add("on");
    return;
  }
  const principal = profile.principal;
  const body = profileNavHtml() + `<div class="profilebody"><div class="profilecol">` +
    profileYouHtml(profile, principal) + profilePlaceHtml(profile) + profileAccessHtml(profile) +
    `</div><div class="profilecol">${profileAppearanceHtml()}${soundsSectionHtml()}${desktopSectionHtml()}${profileAboutHtml()}</div></div>`;
  box.innerHTML = profileShellHtml(profileSummaryHtml(principal), body);
  restoreAccountMenu(box, kept);
  box.classList.add("on");
  fillProfileAbout();
}

// ---- About Loca: which Loca this is --------------------------------------
// The version this server runs (its `/health`), with where to read what it
// changed. Anyone signed in may see it; it is the same number `/health`
// gives to everyone.
const LOCA_RELEASES = "https://github.com/omrylcn/loca/releases";
function profileAboutHtml() {
  const version = kitServerVersion();
  return `<section class="psec" id="profileSecAbout" aria-labelledby="profileSecAbout-h">` +
    `<h3 class="psechead" id="profileSecAbout-h">About Loca</h3>` +
    `<dl class="paboutlist"><dt>Version</dt><dd><b id="aboutVersion">${version ? esc(version) : "…"}</b></dd>` +
    `<dt>Server</dt><dd>${esc(state.server || serverBase())}</dd></dl>` +
    `<p class="paboutlinks"><a id="aboutNotes" href="${version ? `${LOCA_RELEASES}/tag/v${esc(version)}` : LOCA_RELEASES}" target="_blank" rel="noopener noreferrer">What's new</a>` +
    ` · <a href="${esc(serverBase())}/docs/getting-started.md" target="_blank" rel="noopener noreferrer">Getting started</a>` +
    ` · <a href="https://github.com/omrylcn/loca" target="_blank" rel="noopener noreferrer">Source</a></p>` +
    `</section>`;
}
// The version arrives once per server (kitversion.js); fill it in then.
function fillProfileAbout() {
  if (kitServerVersion() || !$("aboutVersion")) return;
  const base = serverBase();
  fetch(`${base}/health`).then(r => r.json()).then(h => {
    if (serverBase() !== base || typeof h?.version !== "string") return;
    const shown = $("aboutVersion");
    if (shown) shown.textContent = h.version;
    const notes = $("aboutNotes");
    if (notes) notes.href = `${LOCA_RELEASES}/tag/v${h.version}`;
  }).catch(() => {});
}

// ---- You: who you are here, and what is yours to change -------------------
function profileYouHtml(profile, principal) {
  const card = cardOf(principal);
  return `<section class="psec" id="profileSecYou" aria-labelledby="profileSecYou-h">` +
    `<h3 class="psechead" id="profileSecYou-h">You</h3>` +
    `<div class="profilehero"><span class="profileavatar" id="profileAvatarPreview">${avatarHtml(card, principal.display_name, "xl")}</span>` +
      `<div class="profileconnected">` +
        `<div class="phfull" id="profileHeroName">${card?.full_name ? `<bdi>${esc(card.full_name)}</bdi>` : ""}</div>` +
        `<div class="phat">@<b>${esc(principal.display_name)}</b>${rankBadge(profile.building_role)}</div>` +
        `<div class="phkind">You · ${profileKindLabel(principal.kind)}</div>` +
      `</div></div>` +
    profileCardHtml(principal) +
    profileRenameHtml(profile, principal) + profileEmailHtml(principal) +
    `</section>`;
}

// ---- Where you are: this Building, this loca, your floors -----------------
// Each sentence restates what the server answered (building_role,
// loca.roles, operator_source, building_management) in PRINCIPLES' words;
// none of it grants anything.
const BUILDING_RANK_WORDS = {
  master: "You own this Building: you admit members, issue invitations and have the final word.",
  smaster: "Second master: you admit members, issue invitations and manage locas. Ending a membership is the Master's.",
  member: "A member of this Building: you sit at the locas you are invited to.",
};
function locaRoleSentence(loca) {
  const roles = loca?.roles || [];
  const words = [];
  if (loca?.operator_source === "master") {
    words.push("Your rank holds this loca's management authority; it is not an appointed seat.");
  } else if (loca?.operator_source === "appointed") {
    words.push("Appointed here: you set the mode and turn order, and you moderate.");
  }
  if (roles.includes("lead")) words.push("As lead you watch the room, advise and report; you do not assign or moderate.");
  if (!words.length && roles.includes("participant")) words.push("You take part at this table.");
  return words.join(" ");
}
function locaSeatText(room) {
  if (!room) return "";
  if (isDm(room)) return "A direct message";
  return isWatchingDoor() ? "Watching from the door" : "Seated at the table";
}
function profilePlaceHtml(profile) {
  const loca = profile.loca;
  const room = loca?.room || "";
  const labels = locaRoleLabels(loca);
  const source = loca?.operator_source === "appointed" ? "appointed" : "";
  const management = loca?.building_management ? "Building management access" : "";
  const role = profile.building_role || "member";
  const summary = (state.rooms || []).find(r => r.room === room);
  const floor = summary?.group ? floorName(summary.group) : room ? "Ground floor" : "";
  const locaCard = room
    ? `<div class="placename">${esc(roomLabel(room))}</div>` +
      `<div class="placemeta">${esc([locaSeatText(room), floor].filter(Boolean).join(" · "))}</div>` +
      `<b class="role loca-role">${esc(labels.length ? labels.join(" · ") : "PARTICIPANT")}</b>` +
      (source ? `<em>${source}</em>` : "") + (management ? `<em>${management}</em>` : "") +
      `<p>${esc(locaRoleSentence(loca))}</p>`
    : `<div class="placename muted">No loca open</div><p>Open a loca from the sidebar to see your seat there.</p>`;
  return `<section class="psec" id="profileSecPlace" aria-labelledby="profileSecPlace-h">` +
    `<h3 class="psechead" id="profileSecPlace-h">Where you are</h3>` +
    profileServerHtml() +
    `<div class="profileroles">` +
      `<span class="placecard placebuilding"><small>Building</small><b class="role building-${esc(role)}">${profileRoleLabel(role)}</b>` +
        `<p>${esc(BUILDING_RANK_WORDS[role] || "")}</p></span>` +
      `<span class="placecard placeloca"><small>This Loca</small>${locaCard}</span>` +
    `</div>` + profileGroupsHtml(profile) + `</section>`;
}

// A floor reads as a floor, as in the sidebar: "Product floor".
function floorName(name) {
  return /floor\s*$/i.test(name || "") ? name : `${name} floor`;
}

// The floors I am on. Everyone is on the Ground floor; a floor adds the
// locas only its people see.
function profileGroupsHtml(profile) {
  const groups = Array.isArray(profile.groups) ? profile.groups : [];
  const chips = [`<span class="grpchip ground">Ground floor</span>`]
    .concat(groups.map(g => {
      const { cls, style } = typeof floorColourAttrs === "function" ? floorColourAttrs(g.id) : { cls: "", style: "" };
      return `<span class="grpchip${cls}"${style}>${GROUP_ICON || ""}${esc(floorName(g.name))}</span>`;
    })).join("");
  const note = groups.length ? "" : `<small class="pnowhere">Ground floor only: no floor has added you yet.</small>`;
  return `<div class="profilegroups"><small>Your floors</small><span class="grpchips">${chips}</span>${note}</div>`;
}

// ---- Session and access: how you are signed in, and your keys -------------
function profileSessionHtml(profile) {
  const session = profile.session;
  const credentials = state.credentials || [];
  const current = credentials.find(c => c.current) || credentials.find(c => c.id === session?.credential_id);
  const using = current ? `<b>${esc(current.label)}</b>` : "your key";
  const who = `connected as <b>${esc(profile.principal.display_name)}</b>`;
  if (!session) {
    return `<div class="profilesession sessioncard"><small>Session</small>` +
      `<span>Direct credential, ${who} with ${using}: it has no session end of its own.</span></div>`;
  }
  const until = session.expires_at
    ? `until <b>${esc(profileDate(session.expires_at))}</b> <em>(${esc(profileFromNow(session.expires_at))})</em>`
    : "with no expiry";
  return `<div class="profilesession sessioncard"><small>Session</small>` +
    `<span>Bounded session, ${who} through ${using}, ${until}.</span></div>`;
}
function credentialRowHtml(credential) {
  const stateText = credential.revoked_at ? "revoked" : credential.current ? "current" : "active";
  const facts = [];
  if (credential.created_at) facts.push(`${credential.issued_by_master ? "Given by the Master" : "Added"} ${profileDay(credential.created_at)}`);
  facts.push(credential.last_used_at ? `last used ${profileFromNow(credential.last_used_at)}` : "not used yet");
  if (credential.revoked_at) facts.push(`revoked ${profileDay(credential.revoked_at)}`);
  const what = credential.current ? "This browser's key" : credential.root_recovery ? "Recovery key" : "Access key";
  const action = credential.root_recovery || credential.revoked_at ? ""
    : `<button type="button" class="pbtn danger small" data-revoke-credential="${esc(credential.id)}"` +
      ` data-current="${credential.current ? "1" : "0"}">` +
      `${credential.current ? "revoke & end session" : "revoke"}</button>`;
  return `<div class="credentialrow ${credential.revoked_at ? "revoked" : ""}">` +
    `<span><b>${esc(credential.label)}</b><small>${esc(what)} · ${esc(facts.join(" · "))}</small></span>` +
    `<span class="credentialstate ${stateText}">${esc(stateText)}${credential.root_recovery ? " · recovery" : ""}</span>${action}</div>`;
}
// The newest key the Master gave this person, said in words above the list:
// a renewed key is never only a new row among the others.
function profileRenewedHtml(credentials) {
  const given = credentials.filter(c => c.issued_by_master && !c.revoked_at)
    .sort((a, b) => (b.created_at || 0) - (a.created_at || 0))[0];
  if (!given) return "";
  const ended = credentials.filter(c => c.revoked_at && c.revoked_at >= given.created_at).length;
  const others = ended ? ` ${ended} older ${ended === 1 ? "key was" : "keys were"} ended with it.` : "";
  return `<p class="profilerenewed" role="note"><b>Your key was renewed.</b> The Master gave you a new key on ${esc(profileDay(given.created_at))}.${others}</p>`;
}
function profileAccessHtml(profile) {
  const credentials = state.credentials || [];
  const active = credentials.filter(c => !c.revoked_at).length;
  const rows = credentials.map(credentialRowHtml).join("");
  return `<section class="psec" id="profileSecAccess" aria-labelledby="profileSecAccess-h">` +
    `<h3 class="psechead" id="profileSecAccess-h">Session and access <span class="psecount">${active} active</span></h3>` +
    profileRenewedHtml(credentials) +
    profileSessionHtml(profile) +
    `<div class="credentiallist">${rows || '<div class="credentialnone">No access keys listed.</div>'}</div>` +
    `<details class="profileaccess"><summary>New key for another device</summary>` +
      `<div class="credentialcreate"><label class="visuallyhidden" for="credentialLabel">Label for the new key</label>` +
      `<input id="credentialLabel" maxlength="64" placeholder="Label, e.g. MacBook" />` +
      `<button type="button" class="pbtn" id="credentialCreate">Create key</button></div>` +
      `<div class="credentialsecret hidden" id="credentialSecret" role="status"></div>` +
    `</details></section>`;
}

// ---- A person's card: visible identity and viewer-scoped floors ---------
let personCardName = null;
let personCardId = null;
let personCardReturnFocus = null;
let personCardSequence = 0;
let personCardScope = null;
let personCardSnapshot = "";

// Chat supplies the principal recorded on the message, never a display name.
// Keep identity resolution separate from cardOf: a verified person may not
// have chosen any appearance at all.
function personIdentityById(id) {
  if (!id) return null;
  const op = state.locaOperator;
  const own = state.profile?.principal?.id === id
    ? { ...state.profile.principal, role: state.profile.building_role } : null;
  // A party's own DM list verifies the other side even when it is offline.
  // A read-only DM may describe a former/suspended member, not an active
  // identity, and must not bring that person's old card back.
  const peer = (state.dms || []).find(b => b.peer_principal === id && !b.read_only);
  const sources = [
    (state.members || []).find(p => p.principal_id === id), own,
    peer ? { display_name: peer.peer, kind: peer.peer_kind,
      full_name: peer.peer_full_name, icon: peer.peer_icon,
      avatar_color: peer.peer_avatar_color, avatar_shape: peer.peer_avatar_shape } : null,
    (state.people || []).find(p => p.principal_id === id),
    (state.ranks || []).find(p => p.principal_id === id),
    (state.profilesList || []).find(p => p.id === id),
    op?.appointed?.principal_id === id ? op.appointed : null,
    op?.building_master?.principal_id === id ? op.building_master : null,
  ].filter(Boolean);
  const person = sources.find(p => p.display_name || p.name);
  if (!person) return null;
  const typed = sources.find(p => p.kind || p.type);
  const ranked = sources.find(p => p.role || p.building_role);
  // The first authoritative identity owns its entire appearance, including
  // fields it has cleared; old directory data must not fill those back in.
  return {
    id, principal_id: id, display_name: person.display_name || person.name,
    kind: typed?.kind || typed?.type,
    role: op?.building_master?.principal_id === id ? "master" : ranked?.role || ranked?.building_role,
    full_name: person.full_name, icon: person.icon,
    avatar_color: person.avatar_color, avatar_shape: person.avatar_shape,
  };
}

function personVisibleByName(name) {
  return (state.profilesList || []).find(p => p.display_name === name)
    || (state.people || []).find(p => p.name === name)
    || (state.members || []).find(p => p.name === name)
    || (state.profile?.principal?.display_name === name ? state.profile.principal : null);
}

function personCardProfile(name) {
  return personCardId ? personIdentityById(personCardId) : personVisibleByName(name);
}

function personCardState() {
  const person = personCardProfile(personCardName);
  const id = personCardId || person?.principal_id || person?.id;
  return JSON.stringify([person, state.groups, (state.members || []).find(m => m.principal_id === id),
    state.locaOperator, state.settings?.lead, personCardActionsFor(person, id)]);
}

// Message and Call (personactions.js), with what they would do now: a call
// starting or ending elsewhere changes Call.
function personCardActionsFor(person, id) {
  if (typeof personActions !== "function") return { message: false, call: null };
  return personActions({ name: person?.display_name || person?.name || personCardName, id,
    kind: person?.kind || person?.type, role: person?.role });
}
function personCardActionsHtml(name, actions) {
  const call = actions.call;
  return (actions.message ? `<button type="button" class="btn" data-card-action="message" aria-label="Message ${esc(name)}">Message</button>` : "")
    + (call ? `<button type="button" class="btn" data-card-action="call" aria-label="${esc(personCallLabel(call) === "Call" ? `Call ${name}` : personCallLabel(call) === "Talk" ? `Talk to ${name}` : personCallLabel(call))}" title="${esc(call.title)}"${call.disabled ? " disabled" : ""}>${esc(personCallLabel(call))}</button>` : "");
}

function personCardScopeCurrent(scope = personCardScope) {
  return !!scope && scope.gen === state.buildingGen && scope.server === state.server
    && scope.viewer === state.principalId && scope.room === state.room
    && !document.body.classList.contains("locked");
}

function renderPersonCard() {
  if (!personCardName || !personCardScopeCurrent()) return;
  const person = personCardProfile(personCardName);
  if (personCardId && !person) { closePersonCard(); return; }
  const name = person?.display_name || person?.name || personCardName;
  personCardName = name;
  personCardSnapshot = personCardState();
  const id = personCardId || person?.principal_id || person?.id;
  const card = cardOf(person);
  const kind = person?.kind || person?.type;
  const role = person?.role;
  const seat = id && (state.members || []).find(m => m.principal_id === id);
  const tags = !isDm(state.room) && id
    ? (state.locaOperator?.appointed?.principal_id === id ? `<span class="optag">operator</span>` : "")
      + (seat && state.settings?.lead === name ? `<span class="leadtag">lead</span>` : "")
    : "";
  $("personCardTitle").textContent = "Contact info";
  const hero = `<span class="personcardavatar" aria-hidden="true">${avatarHtml(card, name, "xl")}</span>` +
    `<div class="personcardidentity">${card?.full_name ? `<bdi class="personcardfull">${esc(card.full_name)}</bdi>` : ""}` +
    `<bdi class="personcardhandle">@${esc(name)}</bdi>` +
    `<div class="personcardbadges">${kind ? `<span>${kind === "agent" ? "Agent" : "Human"}</span>` : ""}${rankBadge(role)}${tags}</div>` +
    `${seat ? `<p class="personcardpresence">${seat.away ? "Away from this loca" : "At the table in this loca"}</p>` : ""}</div>`;
  if ($("personCardHero").innerHTML !== hero) $("personCardHero").innerHTML = hero;
  const actions = personCardActionsHtml(name, personCardActionsFor(person, id));
  if ($("personCardActions").innerHTML !== actions) {
    const focused = $("personCardActions").contains(document.activeElement) ? document.activeElement.dataset.cardAction : null;
    $("personCardActions").innerHTML = actions;
    if (focused) ($("personCardActions").querySelector(`[data-card-action="${focused}"]:not([disabled])`) || $("personCardClose")).focus({ preventScroll: true });
  }
  // Memberships remain limited to floors returned to this viewer. Resolve by
  // principal where possible so a reused display name never gains a floor.
  const theirs = id
    ? (state.groups || []).filter(g => (g.members || []).some(m => m.principal_id === id))
    : groupsOfPerson(name);
  const chips = theirs.length ? theirs.map(g => {
    const founder = !g.owned_by_master && id && g.owner_id === id;
    const remove = g.can_manage && !founder && id
      ? `<button type="button" class="btn danger grpremove" data-card-remove="${esc(g.id)}" aria-label="Remove ${esc(name)} from ${esc(g.name)}" title="Remove from ${esc(g.name)}">${GROUP_REMOVE_ICON}<span>Remove</span></button>`
      : "";
    return `<div class="grpmember"><span class="pname">${GROUP_ICON}<b>${esc(g.name)}</b>${founder ? `<span class="pkind">founder</span>` : ""}</span><span class="pacts">${remove}</span></div>`;
  }).join("") : `<div class="bbempty">No shared floors to show.</div>`;
  let add = "";
  if (role === "master") {
    add = `<p class="extnote">The Master sees every floor and is never a member of one.</p>`;
  } else if (id && id !== state.principalId) {
    const open = (state.groups || []).filter(g =>
      g.can_manage && !g.archived && !(g.members || []).some(m => m.principal_id === id));
    if (open.length) {
      add = `<div class="grpadd"><select id="personCardGroup" aria-label="Floor to add ${esc(name)} to">` +
        open.map(g => `<option value="${esc(g.id)}">${esc(g.name)}</option>`).join("") +
        `</select><button type="button" class="btn primary" id="personCardAdd">Add to floor</button></div>`;
    }
  }
  const body = `<div class="extsectionhead">Floors</div><div class="grpmembers">${chips}</div>${add}`;
  if ($("personCardBody").innerHTML !== body) {
    const focused = $("personCardBody").contains(document.activeElement) ? document.activeElement : null;
    const focusedId = focused?.id;
    const focusedFloor = focused?.dataset.cardRemove;
    $("personCardBody").innerHTML = body;
    const next = focusedId ? $(focusedId)
      : focusedFloor ? Array.from($("personCardBody").querySelectorAll("[data-card-remove]"))
        .find(button => button.dataset.cardRemove === focusedFloor) : null;
    if (focused) (next || $("personCardClose")).focus({ preventScroll: true });
  }
}

async function showPersonCard(name, id = null) {
  const sequence = ++personCardSequence;
  personCardName = name;
  personCardId = id;
  personCardScope = { gen: state.buildingGen, server: state.server, viewer: state.principalId, room: state.room };
  personCardReturnFocus = document.activeElement;
  $("personCardError").textContent = "";
  // Show immediately; a slow floor fetch must not prevent closing the card.
  renderPersonCard();
  if (!personCardName || !personCardScopeCurrent()) return;
  $("personCard").classList.remove("hidden");
  $("personCardClose").focus({ preventScroll: true });
  if (!state.groupsLoaded || (isAdmin() && !state.profilesList)) await fetchGroups(false);
  if (sequence !== personCardSequence || !personCardScopeCurrent()) return;
  renderPersonCard();
}

async function openPersonCard(name) {
  const person = personVisibleByName(name);
  return showPersonCard(name, person?.principal_id || person?.id || null);
}

async function openPersonCardById(principalId) {
  const person = personIdentityById(principalId);
  if (!person) return;
  return showPersonCard(person.display_name, principalId);
}

function closePersonCard(restoreFocus = true) {
  personCardSequence++;
  $("personCard").classList.add("hidden");
  personCardName = null;
  personCardId = null;
  personCardScope = null;
  personCardSnapshot = "";
  $("personCardHero").innerHTML = "";
  $("personCardActions").innerHTML = "";
  $("personCardBody").innerHTML = "";
  $("personCardError").textContent = "";
  if (restoreFocus && personCardReturnFocus && document.contains(personCardReturnFocus)) {
    personCardReturnFocus.focus({ preventScroll: true });
  }
  personCardReturnFocus = null;
}

async function personCardClick(event) {
  if (!personCardScopeCurrent()) { closePersonCard(false); return; }
  const person = personCardProfile(personCardName);
  const id = personCardId || person?.principal_id || person?.id;
  const add = event.target.closest("#personCardAdd");
  const remove = event.target.closest("[data-card-remove]");
  if (!id || (!add && !remove)) return;
  const sequence = personCardSequence;
  const error = add
    ? await addToGroup($("personCardGroup").value, id)
    : await removeFromGroup(remove.dataset.cardRemove, id);
  if (sequence !== personCardSequence || !personCardScopeCurrent()) return;
  $("personCardError").textContent = error;
  renderPersonCard();
}

$("personCardBody").addEventListener("click", (event) => personCardClick(event));
// A call became possible, started or ended (audiocall.js): Call says so now.
document.addEventListener("loca-call-offer", () => {
  if (personCardScope && personCardScopeCurrent() && personCardSnapshot !== personCardState()) renderPersonCard();
});
// Message and Call close the card and open the Birebir (personactions.js).
$("personCardActions").addEventListener("click", (event) => {
  const action = event.target.closest("[data-card-action]")?.dataset.cardAction;
  if (!action || !personCardScopeCurrent()) return;
  const person = personCardProfile(personCardName);
  const name = person?.display_name || person?.name || personCardName;
  const id = personCardId || person?.principal_id || person?.id;
  if (action === "message") messagePerson(name);
  else callPerson(name, id, person?.kind || person?.type || "");
});
$("personCardClose").onclick = () => closePersonCard();
$("personCardBackdrop").onclick = () => closePersonCard();
document.addEventListener("keydown", (event) => {
  if ($("personCard").classList.contains("hidden")) return;
  if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closePersonCard(); return; }
  if (event.key !== "Tab") return;
  const controls = Array.from($("personCard").querySelectorAll("button:not([disabled]), select:not([disabled]), [tabindex='0']"))
    .filter(el => el.tabIndex >= 0 && el.getClientRects().length);
  const first = controls[0], last = controls[controls.length - 1];
  if (!first) return;
  if (event.shiftKey && (document.activeElement === first || !$("personCard").contains(document.activeElement))) {
    event.preventDefault(); last.focus();
  } else if (!event.shiftKey && (document.activeElement === last || !$("personCard").contains(document.activeElement))) {
    event.preventDefault(); first.focus();
  }
});
// All sign-out and Building switches update the page. Drop the entire card,
// including a pending open, as soon as its viewer/server/room scope ends.
new MutationObserver(() => {
  if (personCardScope && (!personCardScopeCurrent() || (personCardId && !personIdentityById(personCardId)))) {
    closePersonCard(false);
  } else if (personCardScope && personCardSnapshot !== personCardState()) {
    renderPersonCard();
  }
}).observe(document.body, { attributes: true, attributeFilter: ["class"], childList: true, subtree: true });

// Titles are not names. A Master or Smaster sets its own display name here;
// the server keeps identity, keys and rank, and refuses titles and names
// someone else already wears. Everyone else's @name is fixed here (the
// server answers 403 to anyone below Smaster), so they are told, not offered.
const PROFILE_TITLE_WORDS = ["master", "smaster", "operator", "lead", "admin", "root"];
function profileRenameHtml(profile, principal) {
  const role = profile.building_role;
  if (role !== "master" && role !== "smaster") {
    return `<div class="profilerename fixed"><span class="plabel">Your @name</span>` +
      `<p class="profilecardhint">@${esc(principal.display_name)} is how people reach you. Only the Master and Smasters rename their own @name here.</p></div>`;
  }
  const isTitle = PROFILE_TITLE_WORDS.includes(String(principal.display_name).toLowerCase());
  const hint = isTitle
    ? `<div class="profilerenamehint">Your name is currently a title. Set your own name so people can tell who you are.</div>`
    : "";
  return `<div class="profilerename">${hint}` +
    `<label for="profileNameInput">Display name (@name)</label>` +
    `<div class="profilerenamerow"><input id="profileNameInput" class="pfield" maxlength="64" autocomplete="off" spellcheck="false" value="${esc(principal.display_name)}" />` +
    `<button type="button" class="pbtn" id="profileRename">Rename</button></div>` +
    `<p class="profilecardhint">A rename keeps your identity, keys and rank. Your past messages follow you to the new name in every loca, and open feeds relabel. A title or a name someone else wears is refused.</p>` +
    `<div class="profilerenamenote" id="profileRenameNote" role="status"></div></div>`;
}

// One radio of the avatar studio, drawn as what it would look like.
function avatarChoiceHtml(group, value, checked, face, label) {
  return `<label class="appearanceopt avopt ${group}opt" title="${esc(label)}"><input type="radio" name="profile-${group}"` +
    ` data-${group === "icon" ? "profile-icon" : `avatar-${group}`} value="${esc(value)}"${checked ? " checked" : ""} />` +
    `<span>${face}<span class="visuallyhidden">${esc(label)}</span></span></label>`;
}
function iconLabel(icon) {
  return icon ? icon[0].toUpperCase() + icon.slice(1) : "No icon";
}

// One's own full name and avatar (PUT /profile/card). Anyone sets their own;
// the @name, and everything it decides, stays as it is. The big avatar above
// previews each pick; Save keeps it.
function profileCardHtml(principal) {
  const card = cardOf(principal) || { full_name: "", icon: "", avatar_color: "", avatar_shape: "" };
  const name = principal.display_name;
  const icon = choice => choice === "initials"
    ? `<span class="avinitials small">${esc(avatarInitials(card.full_name, name))}</span>`
    : profileIconSvg(choice);
  const groups = AVATAR_ICON_GROUPS.map(([title, icons], index) => {
    const list = index === 0 ? ["", ...icons, "initials"] : icons;
    return `<div class="avgroup"><small>${title}</small><div class="appearanceopts profileicons">` +
      list.map(choice => avatarChoiceHtml("icon", choice, (card.icon || "") === choice,
        choice ? icon(choice) : "None", choice === "initials" ? "Initials" : iconLabel(choice))).join("") +
      `</div></div>`;
  }).join("");
  const colors = ["", ...Object.keys(AVATAR_COLORS)].map(color => avatarChoiceHtml("color", color,
    (card.avatar_color || "") === color,
    `<i class="avswatch${color ? "" : " none"}"${color ? ` style="--av-bg:${AVATAR_COLORS[color][0]}"` : ""}></i>`,
    color ? color[0].toUpperCase() + color.slice(1) : "No colour")).join("");
  const shapes = AVATAR_SHAPES.map(shape => avatarChoiceHtml("shape", shape,
    (card.avatar_shape || "circle") === shape, `<i class="avshape av-${shape}"></i>`,
    shape[0].toUpperCase() + shape.slice(1))).join("");
  return `<div class="profilerename profilecard" id="profileCard">` +
    `<label for="profileFullName">Full name</label>` +
    `<div class="profilerenamerow"><input id="profileFullName" class="pfield" maxlength="64" autocomplete="name" spellcheck="false"` +
    ` placeholder="e.g. Ada Lovelace" value="${esc(card.full_name)}" />` +
    `<button type="button" class="pbtn primary" id="profileCardSave">Save</button></div>` +
    `<div class="profilecardhint">Shown beside @${esc(name)}. People still call you @${esc(name)}.</div>` +
    `<div class="avstudio"><span class="plabel" id="profileIconLabel">Avatar</span>` +
      `<div class="avrow" role="radiogroup" aria-label="Avatar colour"><small>Colour</small><div class="appearanceopts">${colors}</div></div>` +
      `<div class="avrow" role="radiogroup" aria-label="Avatar shape"><small>Shape</small><div class="appearanceopts">${shapes}</div></div>` +
      `<div class="avicons" role="radiogroup" aria-label="Profile icon">${groups}</div>` +
    `</div>` +
    `<div class="profilerenamenote" id="profileCardNote" role="status"></div></div>`;
}

// What the studio holds now, saved or not.
function profileCardDraft() {
  const box = $("whoami");
  const picked = selector => box.querySelector(`${selector}:checked`)?.value || "";
  return {
    full_name: $("profileFullName")?.value.trim() || "",
    icon: picked("input[data-profile-icon]"),
    avatar_color: picked("input[data-avatar-color]"),
    avatar_shape: picked("input[data-avatar-shape]"),
  };
}

// The big avatar follows each pick before it is saved.
function previewProfileCard() {
  const preview = $("profileAvatarPreview");
  const principal = state.profile?.principal;
  if (!preview || !principal) return;
  const draft = profileCardDraft();
  preview.innerHTML = avatarHtml(draft, principal.display_name, "xl");
  const saved = cardOf(principal) || {};
  const changed = ["full_name", "icon", "avatar_color"].some(key => (saved[key] || "") !== draft[key])
    || (saved.avatar_shape || "circle") !== (draft.avatar_shape || "circle");
  const note = $("profileCardNote");
  if (note) note.textContent = changed ? "Not saved yet: Save keeps it." : "";
}

async function saveProfileCard() {
  const input = $("profileFullName");
  const note = $("profileCardNote");
  if (!input) return;
  const draft = profileCardDraft();
  const gen = state.buildingGen;
  let response;
  try {
    response = await fetch(`${serverBase()}/profile/card`, {
      method: "PUT",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ ...draft, full_name: input.value }),
    });
  } catch (e) {
    if (note && !buildingStale(gen)) note.textContent = "could not reach the server — not saved";
    return;
  }
  if (buildingStale(gen)) return;
  if (!response.ok) {
    const why = await response.text();
    if (!buildingStale(gen) && $("profileCardNote")) $("profileCardNote").textContent = why;
    return;
  }
  const saved = await response.json();
  const principal = state.profile?.principal;
  if (buildingStale(gen) || !principal) return;
  principal.full_name = saved.full_name || undefined;
  principal.icon = saved.icon || undefined;
  principal.avatar_color = saved.avatar_color || undefined;
  principal.avatar_shape = saved.avatar_shape || undefined;
  renderProfile(true);
  const menu = $("whoami").querySelector("details.profilemenu");
  if (menu) menu.open = true;
  const after = $("profileCardNote");
  if (after) after.textContent = "Saved.";
  if (typeof refreshSenderCards === "function") refreshSenderCards();
}

// Set the display name chosen at sign-in. Returns "" on success, or the
// server's reason when it is refused (a title, or a name someone else wears).
async function applyChosenName(name) {
  const gen = state.buildingGen;
  try {
    const response = await fetch(`${serverBase()}/profile`, {
      method: "PUT",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ display_name: name }),
    });
    if (!response.ok) return (await response.text()) || "the name was refused";
    const own = (await response.json()).display_name;
    // The name is its asker's: never worn by whoever signed in meanwhile.
    if (!buildingStale(gen)) adoptOwnName(own);
    return "";
  } catch (e) {
    return "could not reach the server to set the name";
  }
}

function showRenameRefusal(name, reason) {
  const menu = $("whoami").querySelector("details.profilemenu");
  if (menu) menu.open = true;
  const note = $("profileRenameNote");
  if (note) note.textContent = `"${name}" was not set: ${reason}`;
  const input = $("profileNameInput");
  if (input) { input.value = name; input.focus(); }
}

async function renameProfile() {
  const input = $("profileNameInput");
  const note = $("profileRenameNote");
  const name = input?.value.trim();
  if (!name || name === state.profile?.principal?.display_name) return;
  const gen = state.buildingGen;
  const response = await fetch(`${serverBase()}/profile`, {
    method: "PUT",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ display_name: name }),
  });
  if (buildingStale(gen)) return;   // signed out meanwhile: not the next person's name
  if (!response.ok) {
    const why = await response.text();
    if (note && !buildingStale(gen)) note.textContent = why;
    return;
  }
  const renamed = await response.json();
  if (buildingStale(gen)) return;
  const before = state.name;
  adoptOwnName(renamed.display_name);
  // The server relabels history and tells every open feed; reconnecting
  // here covers a loca with nothing said yet (no frame arrives).
  if (before !== renamed.display_name && state.room) openWs();
  await fetchProfile(true);
  if (buildingStale(gen)) return;
  const menu = $("whoami").querySelector("details.profilemenu");
  if (menu) menu.open = true;
  const after = $("profileRenameNote");
  if (after) after.textContent = `Renamed to ${renamed.display_name}.`;
}

let profileFetchSequence = 0;
async function fetchProfile(now = false) {
  const box = $("whoami");
  const room = state.room;
  const sequence = ++profileFetchSequence;
  const gen = state.buildingGen;
  try {
    const suffix = room ? `?room=${encodeURIComponent(room)}` : "";
    const [profileResponse, credentialResponse] = await Promise.all([
      fetch(`${serverBase()}/profile${suffix}`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/profile/credentials`, { headers: adminHeaders({}) }),
    ]);
    if (!profileResponse.ok) throw new Error("profile unavailable");
    const profile = await profileResponse.json();
    const credentials = credentialResponse.ok ? await credentialResponse.json() : [];
    // Room switches issue overlapping reads. A slow A response must never
    // repaint B's "This Loca" authority after the user has already moved,
    // nor a signed-out person's profile and rank come back after sign-out.
    if (sequence !== profileFetchSequence || room !== state.room || buildingStale(gen)) return;
    state.profile = profile;
    state.credentials = credentials;
    const priorPrincipal = state.principalId;
    state.principalId = profile.principal?.id || null;
    // Identity just hydrated. joinRoom() may have loaded the personal pin under
    // the name fallback before the real principal id arrived; re-key it now (if
    // still in a room and the principal actually changed) so a pin stored under
    // the principal key reappears after a slow /profile.
    if (state.room && state.principalId && state.principalId !== priorPrincipal) {
      loadPinned();
    }
    if (state.profile.principal?.display_name) {
      state.name = state.profile.principal.display_name;
      $("name").value = state.name;
    }
    if (state.principalId && state.principalId !== state.appearancePrincipal) {
      fetchAppearance();
    }
    markLocaContextReady("profile", room);
    loadRoomPreferences();
    renderRooms();
    renderProfile(now);
    renderLocaSidebar();
    renderOperatorControls();
    // What a seat shows can depend on this person's role in the loca (an
    // Operator sees an agent's kit version): draw the roster again with it.
    if (state.room) renderMembers();
  } catch (error) {
    if (sequence !== profileFetchSequence || room !== state.room || buildingStale(gen)) return;
    state.profile = null;
    state.credentials = [];
    if (profileRedrawMustWait(box, now)) {
      markLocaContextReady("profile", room);
      renderLocaSidebar();
      return;
    }
    const kept = accountMenuState(box);
    box.innerHTML = profileFallbackHtml("Profile is unavailable.");
    restoreAccountMenu(box, kept);
    box.classList.add("on");
    markLocaContextReady("profile", room);
    renderLocaSidebar();
  }
}

async function createProfileCredential() {
  const input = $("credentialLabel");
  const label = input?.value.trim();
  if (!label) return;
  // The key made here is its asker's: its secret is shown to nobody who
  // signed in while the request, its body or the profile refresh was out.
  const gen = state.buildingGen;
  const response = await fetch(`${serverBase()}/profile/credentials`, {
    method: "POST",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ label }),
  });
  if (buildingStale(gen)) return;
  if (!response.ok) {
    const why = await response.text();
    if (!buildingStale(gen)) addSys(`could not create access key: ${why}`);
    return;
  }
  const created = await response.json();
  if (buildingStale(gen)) return;
  await fetchProfile(true);
  if (buildingStale(gen)) return;
  $("whoami").querySelector("details.profilemenu").open = true;
  $("whoami").querySelector("details.profileaccess").open = true;
  const secret = $("credentialSecret");
  secret.classList.remove("hidden");
  secret.innerHTML = `<b>Copy now — shown once</b><code>${esc(created.secret)}</code>` +
    `<button type="button" id="credentialCopy">Copy</button>`;
  $("credentialCopy").onclick = async () => {
    const ok = await copyText(created.secret, secret.querySelector("code"));
    $("credentialCopy").textContent = ok ? "Copied" : "Selected — press Ctrl+C";
  };
}

async function revokeProfileCredential(id, current) {
  const warning = current
    ? "Revoke the key behind this session? You will be signed out now."
    : "Revoke this access key? Other keys and the profile stay active.";
  if (!confirm(warning)) return;
  // Revoking one's own key ends one's own session. Answered after someone
  // else signed in, it must not end theirs.
  const gen = state.buildingGen;
  const response = await fetch(`${serverBase()}/profile/credentials/${encodeURIComponent(id)}`, {
    method: "DELETE", headers: adminHeaders({}),
  });
  if (buildingStale(gen)) return;
  if (!response.ok) {
    const why = await response.text();
    if (!buildingStale(gen)) addSys(`could not revoke access key: ${why}`);
    return;
  }
  if (current) {
    try {
      localStorage.removeItem("loca-admin-session");
      sessionStorage.removeItem("loca-admin-session");
    } catch (error) {}
    state.session = null;
    state.adminSession = false;
    state.sessionExpires = null;
    resetRoomPreferenceIdentity();
    state.profile = null;
    setLocked(true);
    clearBuildingData();
    clearPersonWords();
    setConnOpen(true);
    return;
  }
  await fetchProfile(true);
}

$("whoami").addEventListener("keydown", event => {
  if (event.key === "Enter" && event.target.id === "profileNameInput") renameProfile();
  if (event.key === "Enter" && event.target.id === "profileFullName") saveProfileCard();
  if (event.key === "Escape") closeAccountMenu();
});

function closeAccountMenu() {
  const menu = $("whoami").querySelector("details.profilemenu");
  if (!menu?.open) return;
  menu.open = false;
  menu.querySelector("summary")?.focus();
}

async function copyServerAddress(button) {
  const ok = await copyText($("accountServer")?.textContent || "", $("accountServer"));
  button.textContent = ok ? "Copied" : "Selected — press Ctrl+C";
}

$("whoami").addEventListener("click", event => {
  const create = event.target.closest("#credentialCreate");
  if (create) { createProfileCredential(); return; }
  if (event.target.closest("#profileRename")) { renameProfile(); return; }
  if (event.target.closest("#profileCardSave")) { saveProfileCard(); return; }
  if (event.target.closest("#profileClose")) { closeAccountMenu(); return; }
  if (event.target.closest("#appearanceReset")) { resetAppearance(); return; }
  const copy = event.target.closest("#accountServerCopy");
  if (copy) { copyServerAddress(copy); return; }
  const jump = event.target.closest("[data-profile-jump]");
  if (jump) { $(jump.dataset.profileJump)?.scrollIntoView({ block: "start" }); return; }
  const revoke = event.target.closest("[data-revoke-credential]");
  if (revoke) revokeProfileCredential(
    revoke.dataset.revokeCredential,
    revoke.dataset.current === "1",
  );
});

$("whoami").addEventListener("change", event => {
  if (event.target.id === "followSystem") {
    setFollowSystem(event.target.checked);
    applyAppearance(currentAppearance());
    refreshAppearanceSample();
    return;
  }
  const input = event.target.closest("input[data-appearance]");
  if (input?.checked) {
    // Picking a theme is choosing it over the device's: following stops.
    if (input.dataset.appearance === "theme" && followsSystem()) {
      setFollowSystem(false);
      applyAppearance(currentAppearance());
    }
    // "Custom colour" with no colour picked yet takes the picker's colour.
    if (input.value === "custom" && !currentAppearance().accent_custom) {
      saveAppearancePatch({ accent: "custom", accent_custom: $("accentCustomInput")?.value || "#2ee6c8" });
    } else {
      saveAppearance(input.dataset.appearance, input.value);
    }
  }
  if (event.target.id === "accentCustomInput") {
    saveAppearancePatch({ accent: "custom", accent_custom: event.target.value.toLowerCase() });
    syncAppearanceInputs();
  }
  if (event.target.matches?.("input[data-profile-icon], input[data-avatar-color], input[data-avatar-shape]")) previewProfileCard();
});

// The picker previews while it is dragged; the change above saves.
$("whoami").addEventListener("input", event => {
  // The size slider steps through the four sizes; each step is the same
  // choice as its chip, saved the same way (the chips follow it).
  if (event.target.id === "appearanceTextSize") {
    const size = APPEARANCE_CHOICES.font_size[Number(event.target.value)];
    if (size && size !== currentAppearance().font_size) {
      saveAppearance("font_size", size);
      document.querySelectorAll('input[data-appearance="font_size"]').forEach(radio => { radio.checked = radio.value === size; });
    }
    return;
  }
  if (event.target.id === "accentCustomInput") {
    applyAppearance({ ...currentAppearance(), accent: "custom", accent_custom: event.target.value.toLowerCase() });
  }
  if (event.target.id === "profileFullName") previewProfileCard();
});

document.addEventListener("click", event => {
  const menu = $("whoami").querySelector("details.profilemenu");
  if (menu?.open && !$("whoami").contains(event.target)) menu.open = false;
});
