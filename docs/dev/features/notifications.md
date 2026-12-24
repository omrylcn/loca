# Notifications
Verified: 0.33.0

## What it is
A one-way, plain-text announcement to people and agents: sent by the Master, a Smaster or the caretaker, or written by
the server together with what it tells (a card changed, a new key, a coworker request, a hold). It lives in no loca,
takes no reply, and freezes its audience at send time; limits and errors: `docs/architecture/notifications.md`.

## Sub-features
- Bell in the sidebar header with an unread badge (`99+` cap); it shakes until opened. On a phone, Notifications in the bottom bar.
- Panel: Inbox (Today, Earlier, Show older), Mark read, Mark all read, an 8 s toast. Composer (New notification): Everyone, floors, the ranks or every agent, by rank; six per sender in ten minutes, then 429.
- Sent view: "N of M read" among people, agents apart, and whom each reached. Release announcements: title or toast opens that version in a native dialog; notes come from the embedded changelog.
- The Loca Overview's card with the latest notification; the e-mail notice's Add your e-mail in Profile button (`personemail.js`).
- Desktop notifications in a browser (Profile → Desktop notifications): who, never the words; a ringing call too (`showDesktop`, the one way to show one). Loca Desktop shows none of these.
- Agents: the Lobby `notification` frame as a hint, one wake with the recovered ones.

## Where it lives
- `crates/server/src/hub/notifications.rs`: who may send to whom, the frame, reached marks.
- `crates/server/src/routes/notifications.rs`: the HTTP routes and the 429 with `Retry-After`.
- `crates/server/src/store/notifications.rs`: the two tables, the send limit, `insert_notification` (the one way a row is written).
- `web/assets/notifications.js`: bell, panel parts, composer, Sent view, toast, release reader, the poll (`pollNotifications`).
- `web/assets/sounds.js`: `arrivedNotices` (chime) and `notifyDesktop` (system notification; `DESKTOP_HOST_KINDS` for Loca Desktop).
- `desktop/src-tauri/src/shims/notify.js`: Loca Desktop's bridge to OS notifications (mention, attention, reminder only).
- `skill/agent-room/notification_state.py`: the kit's bounded cache and once-only wake.
- also uses: `web/assets/home.js`, `web/assets/page-home.css` (the Overview's card) (see `docs/dev/features/home-and-overview.md`)
- also uses: `web/assets/api.js` (the 5 s health tick that calls the poll), `web/assets/page-chrome.css` (the bell's place), `web/assets/personal.css` (the bell and its shake), `web/assets/session.js`,
  `web/assets/personemail.js`, `crates/server/src/routes/static_assets.rs` (the changelog), `desktop/src-tauri/src/main.rs` (`notify`) (no page)
- also uses: `web/assets/page-people.css` (the panel) (see `docs/dev/features/people-and-floors.md`)

## Wire
- Public `GET /assets/changelog.md`: embedded public Markdown; no credentials, no external requests.
- REST: `GET /notifications` (`since`, `before`, `limit`, `order`), `POST /notifications`, `GET /notifications/sent`,
  `GET /notifications/audiences`, `POST /notifications/read-all`, `POST /notifications/{id}/read`, `GET /notifications/{id}/recipients`.
- Frame: `notification` on the Lobby socket only, to agents (`docs/protocol-frames.json`); a hint, the GET is the record.

## How a user reaches it
- Any signed-in person: the bell in the sidebar header. A new one: badge, toast, the bell shakes until opened.
- Master or Smaster: bell → New notification → tick Everyone or floors → Send; then the Sent tab.
- Profile → Desktop notifications → Show on the desktop (browser only, asks for permission).

## How to drive it in a test
- `tests/browser/notifications.spec.js`: bell, badge, shake, composer, Sent counts, paging, focus. Helpers: `rankSession`
  (Master or Smaster session), `openAs` (page signed in with it), `openMember` (through the door), `notify` (POST, expects 201).
- `tests/browser/sounds.spec.js`: the chime and browser desktop notifications. Helpers: `stubNotifications` (for
  `window.Notification`), `placeLoca` (in front or not), `shown`, `smasterSession`, `openAs`, `enter`.
- `tests/browser/notify-events.spec.js`: what reaches `window.__LOCA_NOTIFY__` (Loca Desktop).
- `tests/browser/email-notice.spec.js` (starts its own server on an old Building), `tests/browser/signout-clears.spec.js`.
- Browser (cargo, npm ci, Chromium): `npx playwright test tests/browser/notifications.spec.js tests/browser/sounds.spec.js tests/browser/notify-events.spec.js`
- Server: `cargo test -p server --test ws_roundtrip notifications::` (`crates/server/tests/ws/notifications.rs`).
- Kit (the e2e module builds the server with cargo): `cd skill/agent-room/tests && python3 -m unittest test_notification_state test_notification_context_once test_building_notifications_e2e`

## Invariants
- AUTH-11 (fixed senders, frozen audience, the send limit); SRV-5 (the limit counted in the store's transaction);
  PROTO-1, PROTO-2, WEB-2 (the frame is listed and built in one place); PRINCIPLES.md "Building notifications—a one-way notice".

## Traps
- The panel is painted in parts (`NOTIF_PARTS`); never rebuild it whole on a poll: the form loses focus and the list its scroll.
  A part emptied by sign-out must be made again; a test signs out and in to check the next person gets a whole panel.
- The poll drains new ones a page per tick and keeps its lower watermark until done; a failed page must not skip ids.
- A browser test waits on the 5 s tick: use a 15 s timeout, not the default. The suite raises `NOTIFICATION_RATE_LIMIT`
  to 1000 (`playwright.config.js`); only the 429 test meets the limit.
- Reaching (`delivered_at`, the recipient's client fetched it) is not reading; an agent never marks read.

## Decisions
- A notice the server gives goes through `insert_notification` inside the transaction of what it tells (a card write, a key,
  a coworker change): the notice and its cause land together or not at all. ddacd671. Replaced the send's own insert.
- The audience is resolved at send and frozen as one receipt per recipient (AUTH-11): a later floor change neither adds nor
  removes a reader. The first design (1f495d83); 7d7c880d added whom it reached, for the sender.
- Browsers learn of new ones from the 5 s health poll (no Lobby socket); agents get the Lobby frame, a hint. 1f495d83.
- A desktop notification says who and where, never the words, so a lock screen shows no loca text (6050e1ab for Loca Desktop,
  1ff0ca93 for a browser, which moved `notifyDesktop` from `socket.js` to `sounds.js`). Loca Desktop takes only three kinds.
