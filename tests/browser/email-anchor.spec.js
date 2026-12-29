// A key is access; a person is found again by their e-mail. At the door a
// key typed by hand goes with an e-mail: the account's own lets them in, a
// key that is someone else's is refused, and a free key (the Master
// generated it with no name) either makes a new person, who chooses a
// username, or waits for the Master to say whose it is, across a reload.
const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
const unique = prefix => `${prefix}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4).toString(36)}`;

async function door(browser) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  return { context, page };
}

async function signIn(page, key, email) {
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(email);
  await page.locator("#connectBtn").click();
}

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "ea-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "ea-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

async function person(request, name, email) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(r.status(), await r.text()).toBe(201);
  const key = (await r.json()).token;
  if (email) {
    const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
    const id = profiles.find(p => p.display_name === name).id;
    expect((await request.put(`/people/${id}/email`, { headers: MASTER, data: { email } })).ok()).toBeTruthy();
  }
  return key;
}

async function freeKey(request, kind) {
  const r = await request.post("/keys", { headers: MASTER, data: { kind } });
  expect(r.status(), await r.text()).toBe(201);
  const body = await r.json();
  expect(body.free).toBe(true);
  return body.code;
}

test("a key typed by hand goes with an e-mail, and the account's own is the one that lets them in", async ({ browser, request }) => {
  const name = unique("ea-ada");
  const email = `${name}@example.test`;
  const key = await person(request, name);
  const other = unique("ea-bea");
  await person(request, other, `${other}@example.test`);
  const { context, page } = await door(browser);

  // No e-mail: the door says so and nothing is sent.
  await page.locator("#roomToken").fill(key);
  await page.locator("#connectBtn").click();
  await expect(page.locator("#doorline")).toHaveText(/Type your e-mail with your key/);
  await expect(page.locator("#doorEmail")).toBeFocused();
  await expect(page.locator("body")).toHaveClass(/locked/);

  // A person with no e-mail yet: the address typed becomes theirs, and the
  // page says so once, where it is seen after entry.
  await signIn(page, key, email.toUpperCase());
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await expect(page.locator("#notifToast")).toContainText(`${email} is now the e-mail on your account. Change it in Profile if it is wrong.`);
  await page.locator("#whoami .profilemenu > summary").click();
  await expect(page.locator("#profileEmailInput")).toHaveValue(email);
  await context.close();

  // Signed out, their key with another account's address is refused, in words
  // about the pair that name nobody.
  const again = await door(browser);
  await signIn(again.page, key, `${other}@example.test`);
  await expect(again.page.locator("#doorline")).toHaveText(
    "This key and this e-mail do not go together. Check the e-mail you typed; if it is right, ask the Master.");
  await expect(again.page.locator("body")).toHaveClass(/locked/);
  await expect(again.page.locator("#doorEmail")).toBeFocused();
  // An address nobody holds (a typo) lets them in and changes nothing; the
  // page says which address is on file, masked.
  await signIn(again.page, key, `${name}@exmaple.test`);
  await expect(again.page.locator("body")).not.toHaveClass(/locked/);
  await expect(again.page.locator("#notifToast")).toContainText(
    "This is not the e-mail on your account (e…@example.test). You can change it in Profile.");
  const emails = JSON.stringify(await (await request.get("/people/emails", { headers: MASTER })).json());
  expect(emails).toContain(email);
  expect(emails).not.toContain(`${name}@exmaple.test`);
  await again.context.close();
});

test("a join request asked after a sign-in pressed with nothing typed is let in when the Master approves", async ({ browser, request }) => {
  const name = unique("ea-jon");
  const { context, page } = await door(browser);
  await page.locator("#connectBtn").click();
  await expect(page.locator("body")).toHaveClass(/locked/);
  const created = page.waitForResponse(r => r.url().endsWith("/join-requests") && r.request().method() === "POST");
  await page.locator("#name").fill(name);
  await page.locator("#joinRequestBtn").click();
  const asked = await (await created).json();
  expect((await request.post("/admission-stock", { headers: MASTER, data: { count: 1 } })).ok()).toBeTruthy();
  expect((await request.post(`/join-requests/${asked.request_id}/approve`, { headers: MASTER })).ok()).toBeTruthy();
  await expect(page.locator("body")).not.toHaveClass(/locked/, { timeout: 20_000 });
  await personKnown(page);
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await context.close();
});

test("a free key and a new address make a new person, who chooses a username", async ({ browser, request }) => {
  const name = unique("ea-new");
  const key = await freeKey(request, "smaster");
  const { context, page } = await door(browser);
  await signIn(page, key, `${name}@example.test`);
  await expect(page.locator("#doorline")).toContainText("Choose your username");
  await expect(page.locator("#name")).toBeFocused();
  await expect(page.locator("body")).toHaveClass(/locked/);
  await page.locator("#name").fill(name);
  await page.locator("#connectBtn").click();
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("smaster");
  await context.close();
});

test("a free key with an account's address waits for the Master, across a reload, and is let in as that account", async ({ browser, request }) => {
  const name = unique("ea-cem");
  const email = `${name}@example.test`;
  await person(request, name, email);
  const key = await freeKey(request, "member");
  const { context, page } = await door(browser);
  await signIn(page, key, email);
  const card = page.locator("#doorClaim");
  await expect(card).toHaveAttribute("data-phase", "waiting");
  await expect(card).toContainText("Your key is with the Master");
  await expect(page.locator("#doorClaimStatus")).toHaveText("Waiting for the Master…");
  await expect(page.locator("#doorline")).toContainText("the Master is asked whether that account is yours");
  await expect(page.locator("#doorline")).not.toContainText(name);

  // A reload comes back to the same wait, with nothing typed.
  await page.reload();
  await expect(page.locator("#doorClaim")).toHaveAttribute("data-phase", "waiting");

  // The Master sees it beside the join requests and approves.
  const master = await masterPage(browser, request);
  await master.evaluate(() => switchTab("people"));
  await master.locator('[data-btab="requests"]').click();
  const row = master.locator(".kcrow", { hasText: name });
  await expect(row).toContainText(email);
  await expect(row).toContainText("The same person?");
  await row.locator("[data-kc-approve]").click();
  await expect(master.locator("#peopleNotice")).toContainText(`The key is now @${name}'s`);
  await expect(master.locator(".kcrow", { hasText: name })).toHaveCount(0);

  // The waiting page lets them in as that account.
  await expect(page.locator("body")).not.toHaveClass(/locked/, { timeout: 20_000 });
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await context.close();
  await master.close();
});

test("the Master refuses a free key's request: the waiting page says so and the key stays free", async ({ browser, request }) => {
  const name = unique("ea-dua");
  const email = `${name}@example.test`;
  await person(request, name, email);
  const key = await freeKey(request, "member");
  const { context, page } = await door(browser);
  await signIn(page, key, email);
  await expect(page.locator("#doorClaim")).toHaveAttribute("data-phase", "waiting");

  const master = await masterPage(browser, request);
  await master.evaluate(() => switchTab("people"));
  await master.locator('[data-btab="requests"]').click();
  await master.locator(".kcrow", { hasText: name }).locator("[data-kc-refuse]").click();
  await expect(master.locator("#peopleNotice")).toContainText("The key stays free");

  await expect(page.locator("#doorline")).toContainText("The Master did not match this key to that account", { timeout: 20_000 });
  await expect(page.locator("#doorClaim")).not.toHaveAttribute("data-phase", "waiting");
  await expect(page.locator("body")).toHaveClass(/locked/);
  await context.close();
  await master.close();
});

test("a free key's holder cancels the wait: the Master's list drops it and the key is free again", async ({ browser, request }) => {
  const name = unique("ea-kai");
  const email = `${name}@example.test`;
  await person(request, name, email);
  const key = await freeKey(request, "member");
  const { context, page } = await door(browser);
  await signIn(page, key, email);
  await expect(page.locator("#doorClaim")).toHaveAttribute("data-phase", "waiting");
  const claims = async () => JSON.stringify((await (await request.get("/join-requests", { headers: MASTER })).json()).key_claims);
  expect(await claims()).toContain(email);

  await page.locator("#doorClaimCancel").click();
  await expect(page.locator("#doorline")).toContainText("Request cancelled. This key is free again");
  await expect(page.locator("#doorClaim")).not.toHaveAttribute("data-phase", "waiting");
  await expect(page.locator("body")).toHaveClass(/locked/);
  await expect.poll(claims).not.toContain(email);

  // Still free: a new address makes a new person with it.
  await signIn(page, key, `${name}-new@example.test`);
  await expect(page.locator("#doorline")).toContainText("Choose your username");
  await context.close();
});

test("Profile: a person sets and changes their e-mail, and one another account holds is refused", async ({ browser, request }) => {
  const name = unique("ea-eda");
  const key = await person(request, name);
  const taken = unique("ea-fay");
  await person(request, taken, `${taken}@example.test`);
  const { context, page } = await door(browser);
  await signIn(page, key, `${name}@example.test`);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await page.locator("#whoami .profilemenu > summary").click();
  const input = page.locator("#profileEmailInput");
  await expect(input).toHaveValue(`${name}@example.test`);
  await input.fill(`${name}@work.example.test`);
  await page.locator("#profileEmailSave").click();
  await expect(page.locator("#profileEmailNote")).toHaveText(`Saved: ${name}@work.example.test.`);
  await input.fill(`${taken}@example.test`);
  await page.locator("#profileEmailSave").click();
  await expect(page.locator("#profileEmailNote")).toHaveText("This e-mail belongs to another account. Ask the Master.");
  await context.close();
});

test("People: the ranks see an e-mail and the Master sets one from a row's ⋯", async ({ browser, request }) => {
  const name = unique("ea-gul");
  await person(request, name);
  const master = await masterPage(browser, request);
  await master.evaluate(() => switchTab("people"));
  const row = master.locator(".prow", { hasText: name }).first();
  const item = master.locator("#peopleRowMenu [data-row-email]");
  // The page still learning about the Building may put the menu away: opened
  // and pressed as one step.
  await expect(async () => {
    if (!(await item.isVisible())) await row.locator("[data-row-menu]").click({ timeout: 2_000 });
    await item.click({ timeout: 2_000 });
  }).toPass();
  await master.locator("#peopleEmailInput").fill(`${name}@example.test`);
  await master.locator("[data-pemail-save]").click();
  await expect(master.locator("#peopleNotice")).toContainText(`@${name}'s e-mail is ${name}@example.test now.`);
  await expect(master.locator(".prow", { hasText: name }).first().locator(".pemail")).toHaveText(`${name}@example.test`);
  await master.close();
});

test("a free key's holder whose username is taken says it is theirs; the Master matches them and records the e-mail", async ({ browser, request }) => {
  // A person with no e-mail on file, handed a free key: the owner's own case.
  const name = unique("ea-hal");
  await person(request, name);
  const key = await freeKey(request, "smaster");
  const { context, page } = await door(browser);
  await signIn(page, key, `${name}@example.test`);
  await expect(page.locator("#doorline")).toContainText("Choose your username");
  await page.locator("#name").fill(name);
  await page.locator("#connectBtn").click();
  await expect(page.locator("#doorline")).toContainText(`Is @${name} you?`);
  const match = page.locator("#doorMatchBtn");
  await expect(match).toHaveText(`@${name} is me: ask the Master`);
  await expect(page.locator("#doorOtherNameBtn")).toHaveText("Choose another username");
  await expect(page.locator("#connectBtn")).toBeHidden();
  await match.click();
  await expect(page.locator("#doorClaim")).toHaveAttribute("data-phase", "waiting");
  await expect(match).toBeHidden();

  const master = await masterPage(browser, request);
  await master.evaluate(() => switchTab("people"));
  await master.locator('[data-btab="requests"]').click();
  const row = master.locator(".kcrow", { hasText: name });
  await expect(row).toContainText(`@${name}: a free key asks to be this account, by the username @${name}`);
  await expect(row).toContainText(`Approve binds this key to @${name}; they stay a member; this e-mail is recorded as theirs.`);
  await row.locator("[data-kc-approve]").click();
  await expect(master.locator("#peopleNotice")).toContainText(`${name}@example.test is their e-mail now.`);

  await expect(page.locator("body")).not.toHaveClass(/locked/, { timeout: 20_000 });
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("member");
  await context.close();
  await master.close();
});

test("a taken username's second choice returns to the field; the Master signs in by hand without an e-mail", async ({ browser, request }) => {
  const name = unique("ea-ivy");
  await person(request, name);
  const key = await freeKey(request, "member");
  const { context, page } = await door(browser);
  await signIn(page, key, `${name}@example.test`);
  await page.locator("#name").fill(name);
  await page.locator("#connectBtn").click();
  await expect(page.locator("#doorOtherNameBtn")).toBeVisible();
  await page.locator("#doorOtherNameBtn").click();
  await expect(page.locator("#name")).toBeFocused();
  await expect(page.locator("#doorNameChoice")).toBeHidden();
  await expect(page.locator("#connectBtn")).toBeVisible();
  await context.close();

  // The Master's own key, typed by hand with no e-mail, lets them in; the
  // e-mail is optional for the Master and its absence warns of nothing.
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "ea-master", kind: "user" },
  })).json();
  const made = await (await request.post("/profile/credentials", {
    headers: { "x-session-token": signed.session_token }, data: { label: "browser" },
  })).json();
  const again = await door(browser);
  await again.page.locator("#roomToken").fill(made.secret);
  await again.page.locator("#connectBtn").click();
  await expect(again.page.locator("body")).not.toHaveClass(/locked/);
  await expect.poll(() => again.page.evaluate(() => state.profile?.building_role)).toBe("master");
  await again.page.locator("#whoami .profilemenu > summary").click();
  await expect(again.page.locator("#profileEmailHint")).toContainText("Optional for the Master");
  await again.context.close();
});
