# Home and the Loca Overview
Verified: 0.35.1

## What it is
Home is the person's own loca (my loca): the sidebar's Home entry opens its chat, where they talk with their coworker agents.
The Loca Overview is the page's welcome screen, as VS Code's Welcome page: Continue, Start, what is new, the floors, and Learn.
It shows at every start (sign-in, load, reload) unless "Show at start" is off; the `loca` brand opens it again.

## Sub-features
- The sidebar holds locas only: the brand, Search, Home, the Lobby, the floor picker and floors, Messages.
- My loca's tabs: My loca (its chat), Files, Notes, Agents. Without my loca (an agent, a profile not read yet) Home opens the Overview.
- Continue: a big card for the loca behind the Overview (else the last one), and Recent, kept per person and server in this browser.
- Start: New loca, My loca, Lobby (each only where it is there). Then Unread, the newest notification, the tasks of the loca behind it,
  the Floors board (`floorboard.js`) and every loca's card.
- Learn (a side column; below on narrow screens): How Loca works (the `?` guide), the getting-started guide, Using Loca,
  the source code on GitHub (AGPL), What's new and the server's version; the "Show at start" checkbox.
- While the Overview is open, the brand is current and no sidebar row is (`isSidebarCurrent`).

## Where it lives
- `web/assets/home.js`: the Overview's view (`openOverview`, `leaveHome`, `renderHome`), Home (`openHome`), its cards, unread, notification and tasks.
- `web/assets/overview.js`: Continue, Start, Learn, the brand, "Show at start" (`overviewAtStart`, `showOverviewAtStart`), the recent locas.
- `web/assets/myloca.js`: my loca's entry (`myLocaRoom`, `isMyLoca`), its Agents tab, the Home entry's mark and count.
- `web/assets/page-home.css`: the Home entry, the brand's mark, the Overview's columns and cards.
- also uses: `web/assets/focus.js` (`switchTab`, `isBuildingView`), `web/assets/sidebar.js` (`isSidebarCurrent`), `web/assets/state.js`
  and `web/assets/dm.js` (the rows that use it), `web/assets/app.js` (`bootstrapIdentity` calls `showOverviewAtStart`) (no page)
- also uses: `web/assets/floorboard.js` (the Floors board) (see `docs/dev/features/people-and-floors.md`)

## Wire
- None of its own. It reads what the page already holds: `GET /rooms`, `GET /profile?my_loca=true`, the bell's poll, `/health` (version).
- At start it listens for `loca:seat-taken` (api.js `doConnect`), a page event, not a frame.

## How a user reaches it
- After signing in, or opening or reloading the page: the Overview, over the loca the sign-in landed in.
- The `loca` brand at the sidebar's top: the Overview. Home: my loca's chat. A Continue card or a loca card: that loca's chat.
- Learn › Show at start, unticked: the next start lands in the loca as before (api.js `landingRoom`).

## How to drive it in a test
- `tests/browser/loca-overview.spec.js`: the Overview at sign-in and reload, the brand, the sidebar order, Home → My loca's chat,
  Show at start off. It sets `test.use({ storageState: … })` empty: every other spec starts with Show at start off (`playwright.config.js`).
- `tests/browser/home.spec.js`: Home without my loca, the cards, unread and tasks, the Building view beside the Overview.
- `tests/browser/my-loca.spec.js`, `tests/browser/my-loca-agents.spec.js`: my loca's chat and Agents tab.
  Run (npm, cargo): `npx playwright test tests/browser/loca-overview.spec.js tests/browser/home.spec.js`

## Invariants
- WEB-2 (one shared global scope). The Overview opens no socket; the loca behind it stays connected.
- PRINCIPLES "Lobby" (a member with no seat waits there; Start offers the Lobby room).

## Traps
- `homeCardHtml(rm, big)` takes a second argument: map with `rm => homeCardHtml(rm)`, not `map(homeCardHtml)` (the index made every card big).
- A restored stored session (a rank's) passes no door: `bootstrapIdentity` calls `showOverviewAtStart` itself.
- The loca stays open behind the Overview and the Building page. What of it must not show there is one list, `.main.global`
  in `web/assets/room.css`; a new bar in the main column goes on it (`outbox.spec.js` lists what may stand there).
- A card's last words come cut from the server at 200 characters: `homeLastWords` ends them at a word (`messageExcerpt`, `msgactions.js`).

## Decisions
- The Overview is a view of its own, as People, not a tab of my loca: Home had opened on it and people did not find
  the chat with their agents (CHANGELOG, Unreleased). Replaced My loca's Overview tab.
- Show at start keeps a per-person key and this browser's last choice for someone with none; the specs set that one off
  (`playwright.config.js`) so a sign-in lands as it did. Evidence: `tests/browser/loca-overview.spec.js`.
- A reload shows the Overview too, as VS Code does at start; the loca is joined behind it. Replaced "sign-in never lands on the Overview".
