# Notifications

## What it is
A one-way, plain-text announcement from the Master, a Smaster or the caretaker to people and agents.
It lives in no loca, takes no reply, and freezes its audience at send time; limits and errors: `docs/architecture/notifications.md`.

## Sub-features
- Bell in the sidebar header with an unread badge (`99+` cap); it shakes until opened.
- Panel: Inbox (Today, Earlier, Show older), Mark read, Mark all read, a toast for new ones.
- Composer (New notification): Everyone, floors, the ranks or every agent, by rank.
- Sent view: "N of M read" among people, agents apart, and whom each one reached.
- Release announcements: title or toast opens that version in a native dialog; notes come from the embedded changelog.
- Home card with the latest notification; the e-mail notice's profile button.
- Desktop notifications in a browser (Profile → Desktop notifications): who, never the words.
- Agents: the Lobby `notification` frame as a hint, one wake with the recovered ones.

## Where it lives
- `crates/server/src/hub/notifications.rs`: who may send to whom, the frame, reached marks.
- `crates/server/src/routes/notifications.rs`: the HTTP routes and the 429 with `Retry-After`.
- `crates/server/src/store/notifications.rs`: the two tables and the send limit (set in `crates/server/src/main.rs`).
- `web/assets/notifications.js`: bell, panel parts, composer, Sent view, toast, the poll (`pollNotifications`).
- `web/assets/sounds.js`: `arrivedNotices` (chime) and `notifyDesktop` (system notification).
- `web/assets/home.js`, `web/assets/page-home.css`: the Home card and its "All notifications" button.
- `web/assets/page-chrome.css`: the bell's place; `web/assets/api.js`: the 5 s health tick that calls the poll.
- `desktop/src-tauri/src/shims/notify.js`, `desktop/src-tauri/src/main.rs`: Loca Desktop's OS notifications.
- `skill/agent-room/notification_state.py`: the kit's bounded cache and once-only wake.
- also uses: `web/assets/session.js`, `crates/server/src/routes/static_assets.rs` (local release history); `web/assets/page-people.css` (the panel; see `docs/dev/features/people-and-floors.md`),
  `web/assets/personal.css` (the bell and its shake; no page yet)

## Wire
- Public `GET /assets/changelog.md`: embedded public Markdown; no credentials, no external requests.
- REST: `GET /notifications` (`since`, `before`, `limit`, `order`), `POST /notifications`,
  `GET /notifications/sent`, `GET /notifications/audiences`, `POST /notifications/read-all`,
  `POST /notifications/{id}/read`, `GET /notifications/{id}/recipients`
  (`crates/server/src/router.rs`; shapes in `docs/architecture/notifications.md`).
- Frame: `notification` on the Lobby socket only (`docs/protocol-frames.json`); a hint, the GET is the record.

## How a user reaches it
- Any signed-in person: the bell beside the Building name; on a phone, Notifications in the bottom bar.
- A new one: badge, 8 s toast, bell shakes until opened. Release title/toast opens its notes.
- Master or Smaster: bell → New notification → tick Everyone or floors → Send; then the Sent tab.
- Profile → Desktop notifications → Show on the desktop (browser only, asks for permission).

## How to drive it in a test
- `tests/browser/notifications.spec.js`: bell, badge, shake, composer, Sent counts, paging, focus.
  Helpers: `rankSession` (Master or Smaster session), `openAs` (page signed in with it),
  `openMember` (a member through the door), `notify` (POST /notifications, expects 201).
- `tests/browser/sounds.spec.js`: the chime and browser desktop notifications.
  Helpers: `stubNotifications` (stands in for `window.Notification`), `placeLoca` (in front or not),
  `shown`, `smasterSession`, `openAs`, `enter`.
- `tests/browser/notify-events.spec.js`: what reaches `window.__LOCA_NOTIFY__` (Loca Desktop).
- `tests/browser/email-notice.spec.js`, `tests/browser/signout-clears.spec.js`: the e-mail notice; sign-out.
- Browser (needs cargo, npm ci and Chromium; the config starts the server):
  `npx playwright test tests/browser/notifications.spec.js tests/browser/sounds.spec.js tests/browser/notify-events.spec.js`
- Server (needs cargo; `crates/server/tests/ws/notifications.rs` is a module of `crates/server/tests/ws_roundtrip.rs`):
  `cargo test -p server --test ws_roundtrip notifications::`
- Kit (the e2e module builds the server with cargo): `cd skill/agent-room/tests && python3 -m unittest test_notification_state test_notification_context_once test_building_notifications_e2e`

## Invariants
- AUTH-11 (fixed senders, frozen audience, the send limit); SRV-5 (the limit counted in the store's transaction);
  PROTO-1, PROTO-2, WEB-2 (the frame is listed and built in one place); PRINCIPLES.md "Building notifications—a one-way notice".

## Traps
- The panel is painted in parts (`NOTIF_PARTS`); never rebuild it whole on a poll: the form loses focus and the list its scroll.
- A part emptied by sign-out must be made again; a test signs out and in to check the next person gets a whole panel.
- The poll drains new ones a page per tick and keeps its lower watermark until done; a failed page must not skip ids.
- A browser test waits on the 5 s tick: use a 15 s timeout, not the default.
- Loca Desktop shows only mention, attention and reminder kinds; a Building notification ("notice") never reaches it.
- Reaching (`delivered_at`, the recipient's client fetched it) is not reading; an agent never marks read.
- The browser suite raises `NOTIFICATION_RATE_LIMIT` to 1000 (`playwright.config.js`); only the 429 test meets the limit.
