// The account check tells every person without an e-mail, once, to add
// one. The notice reaches a person of a Building written by an earlier
// release (the v0.13.0 fixture the server's upgrade test reads), says why,
// opens Profile at the e-mail, and is not sent again on a later start.
//
// The suite's server starts empty, so this test starts its own server of
// the same build on a copy of that Building.
const { test, expect } = require("@playwright/test");
const { spawn, execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const FIXTURE = path.join(__dirname, "../../crates/server/tests/fixtures/upgrade-v0.13.0");
const ROOT = "fixture-v0130-root";
const TITLE = "Your profile has no e-mail";

// A copy of the v0.13.0 Building, and fx-ada's membership key from it.
function earlierBuilding() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "loca-email-notice-"));
  const db = path.join(dir, "loca.sqlite3");
  const key = execFileSync("python3", ["-I", "-c",
    "import sqlite3, sys\n" +
    "c = sqlite3.connect(sys.argv[1])\n" +
    "c.executescript(open(sys.argv[2]).read())\n" +
    "print(c.execute(\"SELECT token FROM members WHERE name = 'fx-ada'\").fetchone()[0])",
    db, path.join(FIXTURE, "v0.13.0.sql")]).toString().trim();
  return { db, key };
}

async function serve(db) {
  const port = Number(process.env.PLAYWRIGHT_PORT || "18787") + 103;
  const child = spawn(path.join(__dirname, "../../target/debug/room-server"), [], {
    env: { ...process.env, PORT: String(port), BIND_ADDR: "127.0.0.1", ADMIN_TOKEN: ROOT,
      DB_PATH: db, REQUIRE_SESSIONS: "1", LEGACY_WS_QUERY_AUTH: "0", ROOM_TOKEN: "" },
    stdio: "ignore",
  });
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 150; i++) {
    try { if ((await fetch(`${base}/health`)).ok) return { base, stop: () => stopped(child) }; } catch (e) { await new Promise(r => setTimeout(r, 100)); }
  }
  child.kill();
  throw new Error("the upgraded server did not start");
}

function stopped(child) {
  return new Promise(resolve => { child.once("exit", resolve); child.kill(); });
}

async function notices(base, key) {
  const session = await (await fetch(`${base}/sessions`, {
    method: "POST", headers: { "x-room-token": key, "content-type": "application/json" },
    body: JSON.stringify({ name: "fx-ada", kind: "user" }),
  })).json();
  const list = await (await fetch(`${base}/notifications`, {
    headers: { "x-session-token": session.session_token },
  })).json();
  return list.notifications.filter(n => n.title === TITLE);
}

test("a person of an upgraded Building is asked once for an e-mail, and it is not asked again", async ({ browser }) => {
  test.setTimeout(90_000);
  const { db, key } = earlierBuilding();
  let server = await serve(db);
  try {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const page = await context.newPage();
    await page.addInitScript(({ key }) => {
      localStorage.setItem("loca-gs-seen", "1");
      localStorage.setItem("loca-seat", JSON.stringify({ name: "fx-ada", roomToken: key, room: null }));
    }, { key });
    await page.goto(`${server.base}/`);
    await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe("fx-ada");
    await expect(page.locator("#notifBadge")).toBeVisible({ timeout: 15_000 });
    await page.locator("#notifBell").click();
    await expect(page.locator("#notifPanel")).toContainText(TITLE);
    await expect(page.locator("#notifPanel")).toContainText("your profile is missing your e-mail");
    await expect(page.locator("#notifPanel")).toContainText("Loca");

    // Its button opens Profile at the field, and they add it there.
    await page.locator("[data-notif-profile-email]").click();
    await expect(page.locator("#profileEmailInput")).toBeFocused();
    await page.locator("#profileEmailInput").fill("fx-ada@example.test");
    await page.locator("#profileEmailSave").click();
    await expect(page.locator("#profileEmailNote")).toHaveText("Saved: fx-ada@example.test.");
    await context.close();

    // A later start asks nobody again: still one notice.
    expect(await notices(server.base, key)).toHaveLength(1);
    await server.stop();
    server = await serve(db);
    expect(await notices(server.base, key)).toHaveLength(1);
  } finally {
    await server.stop();
  }
});
