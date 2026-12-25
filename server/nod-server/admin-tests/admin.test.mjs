// Drives the real admin page in Chromium against a real server, with a virtual
// Touch ID sensor. Build the server first: cargo build -p nod-server
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";
import { chromium } from "playwright";

const root = path.resolve(import.meta.dirname, "../../..");
const server = process.env.NOD_SERVER || path.join(root, "target/debug/nod-server");
const deviceKey = JSON.parse(readFileSync(path.join(root, "tools/nod-verify/tests/fixtures/offline/keys.json"))).keys[0].public_key;
const TOKEN = "admin-page-test-token-0123456789", PORT = 18767, URL_ = `http://localhost:${PORT}`;
const dir = mkdtempSync(path.join(tmpdir(), "nod-admin-"));
const errors = [];
let child, browser, page, sensor, cdp, sender;

async function api(method, uri, body, token = TOKEN) {
  const res = await fetch(URL_ + uri, { method, headers: { authorization: `Bearer ${token}`, "content-type": "application/json" }, body: body && JSON.stringify(body) });
  return { status: res.status, ...(await res.json().catch(() => ({}))) };
}
const send = (token, card) => api("POST", "/api/v1/requests", card, token);
let keys = 0;
const enroll = (code, device_name, platform, push = {}) => api("POST", "/api/v1/enroll", { code, device_name, platform, signing_key: { key_id: `key-${++keys}`, algorithm: "p256_mldsa65_v1", public_key: deviceKey }, ...push });
const sees = (text) => page.getByText(text).first().waitFor({ timeout: 8000 });
const button = (name) => page.getByRole("button", { name, exact: true });
const nav = (name) => page.locator(`.rail .item:has-text("${name}")`).first();
// The page's content policy blocks Playwright's own waitForFunction.
async function until(check) {
  for (let i = 0; i < 80; i++) { if (await page.evaluate(check)) return; await page.waitForTimeout(100); }
  assert.fail(`never became true: ${check}`);
}
const said = (text) => page.locator(".toast", { hasText: text }).waitFor({ timeout: 8000 });
const clipboard = () => page.evaluate(() => navigator.clipboard.readText());

before(async () => {
  const key = path.join(dir, "key.p8");
  writeFileSync(key, generateKeyPairSync("ec", { namedCurve: "P-256" }).privateKey.export({ type: "pkcs8", format: "pem" }));
  child = spawn(server, { stdio: "inherit", env: {
    PATH: process.env.PATH, RUST_LOG: "error", NOD_ADMIN_TOKEN: TOKEN, NOD_BIND: `127.0.0.1:${PORT}`, NOD_DATA_DIR: dir, NOD_DATABASE_URL: `sqlite://${dir}/nod.sqlite`,
    NOD_PUBLIC_URL: "https://nod.example.net", NOD_ADMIN_HTML_PATH: path.join(root, "server/nod-server/assets/admin.html"),
    // Push is on so phones are expected to sign up. No phone here ever does, so nothing is sent to Apple.
    NOD_APNS_DIRECT_BUNDLE_ID: "com.example.Nod", NOD_APNS_DIRECT_TEAM_ID: "TEAM", NOD_APNS_DIRECT_KEY_ID: "KEY", NOD_APNS_DIRECT_PRIVATE_KEY_PATH: key,
  } });
  for (let i = 0; i < 100 && !(await fetch(URL_ + "/health").catch(() => null))?.ok; i++) await new Promise((r) => setTimeout(r, 100));
  const { code } = await api("POST", "/api/v1/admin/users/owner/enrollment-codes", {});
  await enroll(code, "Robin's iPhone", "ios");
  sender = (await api("POST", "/api/v1/admin/issuer-tokens", { name: "greenhouse", channel_id: "default" })).token;
  for (let i = 0; i < 70; i++) await send(sender, { title: `Reading ${i}`, body_markdown: "private body" });
  await send(sender, { title: "Too late", expires_at: "2020-01-01T00:00:00Z" });

  browser = await chromium.launch();
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, permissions: ["clipboard-read", "clipboard-write"] });
  page = await context.newPage();
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => { if (message.type() === "error" && !/status of 40[01349]/.test(message.text())) errors.push(message.text()); });
  cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  sensor = (await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } })).authenticatorId;
});
after(async () => { await browser?.close(); child?.kill(); rmSync(dir, { recursive: true, force: true }); });

test("signs in with the token, then with Touch ID", async () => {
  await page.goto(URL_ + "/admin");
  await page.getByLabel("Admin token").fill("wrong"); await button("Sign in").click();
  await sees("That didn't match");
  await page.getByLabel("Admin token").fill(TOKEN); await button("Sign in").click();
  await button("Set up Touch ID").click(); await said("Touch ID is on");
  await button("Sign out").click(); await button("Sign in with Touch ID").click();
  await page.locator("h1", { hasText: "All cards" }).waitFor();
});

test("puts what is broken first, and each card tells its story", async () => {
  await sees("Robin's iPhone has had no alerts since today."); await sees("70 cards missed it.");
  await sees("Nod refused a card from greenhouse"); await sees("Its deadline had already passed.");
  await page.locator('.row:has-text("Too late")').click(); await sees("Nod refused this card, so it never reached a device.");
  await page.locator('.row:has-text("Reading 69")').click(); await sees("Robin's iPhone never got the alert."); await sees("Waiting for an answer");
  assert.ok(!(await page.content()).includes("private body"));
  await page.keyboard.press("Escape"); await page.locator(".side").waitFor({ state: "detached" });
});

test("searches and pages through every card and updates by itself", async () => {
  assert.equal(await page.locator(".row").count(), 60);
  await button("Show older").click(); await until(() => document.querySelectorAll(".row").length === 71);
  await page.keyboard.press("/"); await page.keyboard.type("reading 33"); await until(() => document.querySelectorAll(".row").length === 1 && document.activeElement.value === "reading 33");
  await page.getByRole("searchbox").fill("nothing like this"); await sees("Nothing matches"); await page.getByRole("searchbox").fill("");
  await send(sender, { title: "Fresh reading" }); await sees("Fresh reading");
});

test("adds, moves, replaces and removes a sender, one token per channel", async () => {
  await button("Add sender").click(); await button("Create token").click(); await sees("Give it a name.");
  await page.getByLabel("Name", { exact: true }).fill("door-bell"); await page.getByRole("radio", { name: "New channel" }).check(); await page.getByLabel("Channel name").fill("Front door");
  await button("Create token").click(); await sees("door-bell can send cards");
  await button("Done").click(); await sees("You haven't copied the token");
  await button("Copy as settings").click(); await said("Copied the address and token");
  const [, token] = (await clipboard()).match(/^NOD_URL=https:\/\/nod\.example\.net\nNOD_ISSUER_TOKEN=(\S+)\n$/);
  const card = { title: "Someone at the door", channel_id: "whatever" };
  assert.equal((await send(token, card)).request.channel_id, "front-door"); await sees("Its card arrived."); await button("Done").click();

  await button("Move").click(); await page.getByRole("radio", { name: "Default" }).check(); await page.locator("dialog .main").click(); await said("Same token."); assert.equal((await send(token, card)).request.channel_id, "default");
  await button("Undo").click(); await page.locator(".facts", { hasText: "Front door" }).waitFor();
  await button("Remove").click(); await said("Its token no longer works."); assert.equal((await send(token, card)).status, 401);
  await button("Undo").click(); await page.locator("h1", { hasText: "door-bell" }).waitFor(); assert.equal((await send(token, card)).status, 200);
  await button("New token").click(); await button("Replace token").click(); await sees("New token for door-bell"); await button("Copy token").click(); await said("Copied the token");
  assert.equal((await send(token, card)).status, 401); const fresh = await clipboard(); await button("Done").click();
  await nav("Front door").click(); await button("Delete").click(); await sees("door-bell sends here"); await page.locator("dialog .main").click(); await said("door-bell now sends to Default.");
  assert.equal((await send(fresh, card)).request.channel_id, "default");
});

test("adds and edits a channel by itself, and moves a sender into a new one", async () => {
  await button("Add channel").click(); await page.locator("dialog .main").click(); await sees("Name the channel.");
  await page.getByLabel("Channel name").fill("Default"); await page.locator("dialog .main").click(); await sees("There is already a channel called Default.");
  await button("Emoji 🔔, change").click(); await until(() => document.querySelectorAll(".emoji button").length > 1800);
  const first = () => page.locator(".emoji button").first().innerText(), find = page.getByLabel("Search emoji");
  await find.fill("no such thing"); await sees("No emoji matches."); await find.fill("dog"); assert.equal(await first(), "🐕"); await find.fill("👍🏿"); assert.equal(await first(), "👍🏿");
  await find.fill("factory"); await find.press("Enter"); await button("Emoji 🏭, change").waitFor(); assert.equal(await page.locator(".emoji").isVisible(), false);
  await page.getByLabel("Channel name").fill("Factory"); await page.locator("dialog .main").click();
  await page.locator("h1", { hasText: "🏭Factory" }).waitFor(); await sees("Nothing sends to this channel."); await page.locator(".facts", { hasText: "Goes to Robin's iPhone" }).waitFor();

  await button("Edit Factory").click(); await page.getByLabel("Channel name").fill("Workshop"); await page.locator("dialog .main").click(); await page.locator("h1", { hasText: "Workshop" }).waitFor();
  // The renamed channel is still "factory" underneath. A new Factory must not overwrite it.
  await button("Add channel").click(); await page.getByLabel("Channel name").fill("Factory"); await page.locator("dialog .main").click(); await said("Added Factory");
  const { channels } = await api("GET", "/api/v1/admin/channels"); assert.deepEqual(channels.map((c) => [c.id, c.name]).filter(([id]) => id.startsWith("factory")), [["factory-2", "Factory"], ["factory", "Workshop"]]);

  const { token } = await api("POST", "/api/v1/admin/issuer-tokens", { name: "watchdog", channel_id: "factory" });
  await nav("watchdog").click(); await button("Move").click(); await page.getByRole("radio", { name: "New channel" }).check();
  await page.getByLabel("Channel name").fill("Watchdog"); await page.locator("dialog .main").click(); await said("watchdog now sends to Watchdog. Same token.");
  assert.equal((await send(token, { title: "Runner is quiet" })).request.channel_id, "watchdog");

  // A token from before channels had their own starts with nothing picked.
  const db = new DatabaseSync(path.join(dir, "nod.sqlite")); db.exec("UPDATE issuer_tokens SET channel_id = NULL, scopes_json = '[\"requests:write:default\"]' WHERE name = 'watchdog'"); db.close();
  await page.locator(".facts", { hasText: "whatever its script names" }).waitFor(); await button("Move").click(); await page.locator("dialog .main").click(); await sees("Pick a channel.");
  await page.getByRole("radio", { name: "Watchdog" }).check(); await page.locator("dialog .main").click(); await said("watchdog now sends to Watchdog.");
});

test("adding a device needs a touch and ends with the keys copied", async () => {
  await button("Add device").click(); await page.locator(".qr svg path[d]").waitFor({ state: "attached" });
  await enroll((await page.locator(".code").innerText()).replace(/\s/g, ""), "Robin's iPhone", "ios"); await sees("Robin's iPhone is connected");
  await button("Copy keys.json").click(); await sees("keys.json copied"); assert.equal(JSON.parse(await clipboard()).keys.length, 2);
  await page.locator('dialog li:has-text("Remove the old") button').click(); await sees("keys.json changed, copy it again");
  await button("Copy keys.json").click(); await sees("keys.json copied"); assert.equal(JSON.parse(await clipboard()).keys.length, 1);
  await button("Send test card").click(); await sees("No alert. Open Nod on it once."); await button("Done").click();

  await cdp.send("WebAuthn.setUserVerified", { authenticatorId: sensor, isUserVerified: false });
  await button("Add device").click(); await sees("Touch ID didn't go through. Type the admin token instead.");
  await page.getByLabel("Admin token").fill("wrong"); await button("Continue").click(); await said("nothing was changed");
  await button("Add device").click(); await page.getByLabel("Admin token").fill(TOKEN); await button("Continue").click(); await page.locator(".code").waitFor(); await button("Cancel").click();
});

test("a test card can ask for an approval", async () => {
  await nav("Default").click(); await button("Send test card").click(); await page.getByRole("radio", { name: /Approve or Reject/ }).check(); await button("Send").click();
  await page.locator(".side h2", { hasText: "Test approval" }).waitFor(); await sees("Waiting for an answer");
  const card = (await api("GET", "/api/v1/admin/cards?q=approval")).cards[0]; assert.equal(card.status, "pending");
  assert.deepEqual((await api("GET", `/api/v1/requests/${card.id}`)).request.options.map((o) => o.kind), ["approve", "reject"]);
  await button("Close").click();
});

test("an alert Nod still tries to send isn't called lost", async () => {
  const { id } = (await api("GET", "/api/v1/admin/cards?q=approval")).cards[0], db = new DatabaseSync(path.join(dir, "nod.sqlite"));
  const set = (status) => db.prepare("UPDATE push_deliveries SET status = ?, attempts = 5, error = 'no route', lease_until = unixepoch() + 9999 WHERE request_id = ?").run(status, id);
  set("queued"); await page.locator(".row", { hasText: "Test approval" }).click();
  await sees("Robin's iPhone hasn't had the alert yet."); await sees("Nod keeps trying while the card waits.");
  set("failed"); await sees("Robin's iPhone never got the alert."); set("accepted"); await sees("Alert handed to Apple.");
  db.close(); await button("Close").click();
});

test("adds someone, chooses what reaches them, pairs their phone and removes them", async () => {
  const inside = async (id) => (await api("GET", "/api/v1/admin/overview")).channels.find((c) => c.id === id).members.sort();
  await button("Add person").click(); await button("Add person").last().click(); await sees("Give them a name.");
  await page.getByLabel("Name", { exact: true }).fill("Sam"); await page.getByRole("checkbox", { name: "Watchdog" }).check(); await page.locator("dialog .main").click();
  await said("Added Sam."); await page.locator("h1", { hasText: "Sam" }).waitFor();
  assert.deepEqual([await inside("watchdog"), await inside("default")], [["owner", "sam"], ["owner"]]);

  // Their page and the channel's own dialog change the same thing.
  await page.getByRole("checkbox", { name: "Default" }).check(); await until(() => document.querySelector("[data-key=in-default]")?.checked);
  for (let i = 0; i < 50 && (await inside("default")).length < 2; i++) await page.waitForTimeout(50);
  assert.deepEqual(await inside("default"), ["owner", "sam"]);
  await button("Edit Default").click(); await page.getByRole("checkbox", { name: "Sam" }).uncheck(); await page.locator("dialog .main").click(); await said("Saved");
  assert.deepEqual(await inside("default"), ["owner"]); await page.locator(".facts", { hasText: "Goes to Owner (Robin's iPhone)" }).waitFor();
  await nav("Watchdog").click(); await page.locator(".facts", { hasText: "Sam (no devices yet)" }).waitFor();

  await cdp.send("WebAuthn.setUserVerified", { authenticatorId: sensor, isUserVerified: true });
  await nav("Sam").click(); await page.locator("main .acts").getByText("Add device").click(); await sees("Add a device for Sam"); await sees("60 min left"); assert.equal(await page.getByText("Set up this Mac").count(), 0);
  await enroll((await page.locator(".code").innerText()).replace(/\s/g, ""), "Sam's iPhone", "ios"); await sees("Sam's iPhone is connected");
  await button("Send test card").click(); await sees("No alert."); await button("Done").click();
  // That check goes to Sam alone.
  const sent = (await api("GET", "/api/v1/admin/cards?q=test")).cards[0]; assert.equal(sent.people, 1); assert.deepEqual(sent.alerts.map((a) => a.device), ["Sam's iPhone"]);
  await button("Add device").first().click(); await sees("Whose device is it?"); await button("Cancel").click();

  await nav("Sam").first().click(); await button("Rename").click(); await page.getByLabel("Name", { exact: true }).fill("Samira"); await button("Save").click(); await page.locator("h1", { hasText: "Samira" }).waitFor();
  await button("Remove").click(); await sees("Their 1 device will stop getting cards"); await button("Remove person").click(); await said("Removed Samira.");
  assert.equal((await api("GET", "/api/v1/admin/devices")).devices.filter((d) => d.user_id === "sam" && !d.revoked_at).length, 0);
  // Someone new with that name is not the old Sam.
  await button("Add person").click(); await page.getByLabel("Name", { exact: true }).fill("Sam"); await page.locator("dialog .main").click(); await said("Added Sam."); assert.match(page.url(), /person\/sam-2$/);
  await button("Remove").click(); await button("Remove person").click(); await said("Removed Sam.");
  await nav("Owner").click(); assert.equal(await button("Remove").count(), 0);
});

test("fits a phone, survives bad links and throws nothing", async () => {
  await page.setViewportSize({ width: 390, height: 844 }); await page.locator("[data-key=menu]").click(); await nav("All cards").click();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.goto(URL_ + "/admin#/sender/nope"); await sees("No such sender");
  await page.goto(URL_ + "/admin#/x/%E0%A4%A"); await page.reload(); await page.locator("h1", { hasText: "All cards" }).waitFor();
  assert.deepEqual(errors, []);
});
