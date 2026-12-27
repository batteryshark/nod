/* The app's interface against a real server, through dev/shell.mjs.
     node --test    after cargo build -p nod-server -p nod-verify, with Node 24.8 or later. SHOTS=dir keeps screenshots.
     BROWSER=webkit runs it in what the iPhone and Mac apps use. On GitHub, npm test does both. */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import * as playwright from "playwright";

const target = new URL("../../../target/debug/", import.meta.url).pathname, SERVER = process.env.NOD_SERVER || target + "nod-server", VERIFY = process.env.NOD_VERIFY || target + "nod-verify";
const ADMIN = "app-test-admin-token-long-enough", API = "http://127.0.0.1:18931", dir = mkdtempSync(join(tmpdir(), "nod-app-"));
const PICTURE = "data:image/svg+xml;base64," + Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="640" height="260"><rect width="640" height="260" fill="#dfe9ef"/><g fill="#155e86"><rect x="60" y="150" width="70" height="70"/><rect x="170" y="110" width="70" height="110"/><rect x="280" y="80" width="70" height="140"/><rect x="390" y="120" width="70" height="100"/><rect x="500" y="50" width="70" height="170"/></g></svg>`).toString("base64");
const PATIENCE = process.env.CI ? 3 : 1; // GitHub's machines are slow, and what the time limits guard against took minutes
const kids = [];
let browser, issuer, backups, games;
const run = (args, env = {}) => { const kid = spawn(args[0], args.slice(1), { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", "inherit"] }); kids.push(kid); return kid; };
const api = async (method, path, body, token = ADMIN) => { const r = await fetch(API + path, { method, headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: body && JSON.stringify(body) }); const j = await r.json(); assert.equal(r.status, 200, JSON.stringify(j)); return j; };
const up = async (url) => { for (let i = 0; i < 100; i++) { try { await fetch(url); return; } catch { await new Promise((r) => setTimeout(r, 100)); } } throw new Error(url + " never came up"); };
const card = (body, from = issuer) => api("POST", "/api/v1/requests", body, from);
const decision = (id) => api("GET", `/api/v1/requests/${id}/decision`);
const yesNo = [{ id: "approve", label: "Approve", kind: "approve" }, { id: "reject", label: "Reject", kind: "reject" }];

const GRANT = {
  title: "Give the build agent a shell on studio-mac",
  body_markdown: `It needs to **rebuild the game** from the source on your Mac. The last build failed on a missing header, see [the log](https://example.com/log).

![Free space per disk](https://nod.example.ts.net/disk.png)

### What it will run
1. Fetch the source
2. Build it with this command:

\`\`\`
cmake --build build --target game -j 8
\`\`\`

### What changes
| Folder | Now | After |
| --- | --- | --- |
| \`build/\` | 2.1 GB | about 6 GB |
| \`source/\` | read only | read only |

- [x] The source is backed up
- [ ] The old build is kept

> Nothing outside the project folder is touched.`,
  fields: [{ label: "Machine", value: "studio-mac" }, { label: "Access", value: "Run commands as robin" }, { label: "For", value: "2 hours" }],
  links: [{ label: "See the full script", url: "https://example.com/script" }],
  options: [...yesNo, { id: "short", label: "Approve for 15 minutes", kind: "approve", description: "Enough to fetch and check, not to build." }, { id: "note", label: "Approve with a condition", kind: "approve_with_text", text_placeholder: "Only if…" }, { id: "later", label: "Ask me tonight", kind: "custom" }],
  expires_at: new Date(Date.now() + 58 * 6e4).toISOString(),
};
const QUESTION = {
  title: "Which export should we keep?", body_markdown: "Both finished. Keeping one frees 18 GB.",
  options: [{ id: "new", label: "Tonight's export", kind: "custom", style: "recommended", description: "Newest. All 42 files checked." }, { id: "old", label: "Last week's export", kind: "custom", description: "Older, but you already tested it." }, { id: "both", label: "Keep both", kind: "custom", description: "Nothing is deleted." }, { id: "other", label: "Something else", kind: "custom", requires_text: true, text_placeholder: "Type your answer" }],
};

before(async () => {
  run([SERVER], { NOD_ADMIN_TOKEN: ADMIN, NOD_BIND: "127.0.0.1:18931", NOD_DATA_DIR: dir, NOD_DATABASE_URL: `sqlite://${dir}/nod.sqlite`, RUST_LOG: "error" });
  await up(API + "/health");
  for (const [id, name, emoji] of [["agents", "Agents", "🤖"], ["backups", "Backups", "💾"], ["releases", "Releases", "🚀"], ["home", "Home automation", "🏠"], ["games", "Games", "🎮"]]) await api("POST", "/api/v1/admin/channels", { id, name, emoji });
  backups = (await api("POST", "/api/v1/admin/issuer-tokens", { name: "backups", channel_id: "backups" })).token; games = (await api("POST", "/api/v1/admin/issuer-tokens", { name: "games", channel_id: "games" })).token;
  issuer = (await api("POST", "/api/v1/admin/issuer-tokens", { name: "agents", channel_id: "agents" })).token;
  browser = await playwright[process.env.BROWSER || "chromium"].launch();
});
after(async () => { await browser?.close(); kids.forEach((kid) => kid.kill()); });

async function device(port, platform, size, extra = {}) {
  run([process.execPath, new URL("../dev/shell.mjs", import.meta.url).pathname, String(port), platform]);
  const base = `http://127.0.0.1:${port}`;
  await up(base);
  const page = await browser.newPage({ viewport: size, deviceScaleFactor: 2, ...extra });
  const errors = [];
  page.setDefaultTimeout(8000 * PATIENCE);
  page.on("pageerror", (e) => { errors.push(e.message); console.error(e.stack); });
  page.on("console", (m) => { if (m.type() === "error") console.error(m.text()); });
  await page.route("https://nod.example.ts.net/**", (route) => route.fulfill({ contentType: "image/svg+xml", body: Buffer.from(PICTURE.split(",")[1], "base64") }));
  await page.goto(base);
  const { code } = await api("POST", "/api/v1/admin/users/owner/enrollment-codes", {});
  if (process.env.SHOTS && platform === "ios") await page.screenshot({ path: `${process.env.SHOTS}/pair.png` });
  await page.fill("[name=server]", API); await page.fill("[name=code]", "WRONGCOD"); await page.click("form button.main");
  await page.getByRole("alert").waitFor();
  if (platform === "ios") {
    await fetch(`${base}/test?scan=${encodeURIComponent(JSON.stringify({ server: API, code }))}`);
    await page.getByRole("button", { name: "Scan the code" }).click();
    await page.waitForFunction((want) => document.querySelector("[name=code]").value === want, code).catch(() => {});
    assert.equal(await page.inputValue("[name=code]"), code);
  } else await page.fill("[name=code]", code);
  await page.click("form button.main");
  await page.getByRole("heading", { name: /^All cards/ }).waitFor();
  return { page, errors, test: async (q = "") => (await fetch(base + "/test" + q)).json(), shot: (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/${name}.png` }) };
}
// Waits until it is so: a busy machine takes longer to show a change.
const soon = async (look, want) => { let got; for (let i = 0; i < 100 * PATIENCE; i++) { got = await look(); if (isDeepStrictEqual(got, want)) return; await new Promise((r) => setTimeout(r, 50)); } assert.deepEqual(got, want); };
const answered = async (id) => { for (let i = 0; i < 50 * PATIENCE; i++) { const d = await decision(id); if (d.status !== "pending") return d; await new Promise((r) => setTimeout(r, 50)); } throw new Error("still pending"); };

test("on a phone: rich approval, mixed answers, signed only when it approves or rejects", async () => {
  const { page, errors, test: look, shot } = await device(18932, "ios", { width: 390, height: 844 }, { hasTouch: true, isMobile: true });
  await page.getByText("Nothing needs you.").waitFor();
  const grant = await card(GRANT), question = await card(QUESTION);
  const alert = await card({ title: "Backup failed on apps", body_markdown: "Yesterday's copy is still good. To see why:\n\n```\nsudo journalctl -u home-backups-apps -n 20\n```", links: [{ label: "Open the conversation", url: "openchamber://session/ses_1" }] }, backups);
  await card({ title: "Price drop: Harbor Lights, $29.99 to $14.99", body_markdown: "50% off until January 4." }, games);
  await page.getByText("Price drop").waitFor();                      // arrived by itself
  await soon(async () => (await look()).badge, 4);
  await shot("phone-list");

  // The approval shows everything, and its own signed text is what is on screen.
  await page.getByText(GRANT.title).click();
  for (const text of ["rebuild the game", "What changes", "about 6 GB", "Run commands as robin", "Approve for 15 minutes", "Ask me tonight"]) assert.ok(await page.getByText(text).first().isVisible(), text);
  assert.equal(await page.locator("article img").count(), 1);
  assert.ok(await page.getByRole("button", { name: "3 more choices below" }).isVisible());
  await shot("phone-grant");
  await page.locator(".choices").scrollIntoViewIfNeeded(); await page.waitForTimeout(100);
  await shot("phone-grant-end");
  await page.getByRole("button", { name: "Copy" }).click();
  await page.getByText("Copied").waitFor();
  assert.equal((await look()).copied, "cmake --build build --target game -j 8");
  await page.getByRole("link", { name: "the log" }).click();
  await soon(async () => (await look()).opened, "https://example.com/log");

  // Refusing Face ID leaves the card waiting.
  await look("?deny=1");
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  await page.waitForTimeout(200);
  assert.equal((await decision(grant.request_id)).status, "pending");
  await look("?deny=0");

  // A reply being written survives new cards arriving.
  await page.getByText("Approve with a condition").click();
  await page.getByPlaceholder("Only if…").fill("Only the build folder");
  await card({ title: "Arrived while typing" });
  await page.waitForTimeout(400);
  assert.equal(await page.getByPlaceholder("Only if…").inputValue(), "Only the build folder");
  assert.ok(await page.evaluate(() => document.activeElement.tagName === "TEXTAREA"));
  await shot("phone-typing");
  await page.getByRole("button", { name: "Send" }).click();
  await page.getByText("Approved: Approve with a condition").waitFor();
  const done = await answered(grant.request_id);
  assert.equal(done.decision.text, "Only the build folder");
  assert.equal(done.decision.signature.verified, true);
  assert.deepEqual((await look()).asked, [GRANT.title, GRANT.title]);
  await page.waitForTimeout(100); await shot("phone-approved");

  // The offline checker accepts it, and refuses it once a readable field was changed.
  const keys = (await api("GET", "/api/v1/admin/devices")).devices.map((d) => ({ user_id: d.user_id, key_id: d.signing_key_id, public_key: d.signing_public_key }));
  const check = (created) => { for (const [name, value] of Object.entries({ created, decision: done, keys: { keys } })) writeFileSync(`${dir}/${name}.json`, JSON.stringify(value));
    try { return JSON.parse(execFileSync(VERIFY, ["--request", `${dir}/created.json`, "--decision", `${dir}/decision.json`, "--keys", `${dir}/keys.json`])); } catch (error) { return JSON.parse(error.stdout); } };
  assert.equal(check(grant).digest_encoder, "card");
  assert.match(check({ ...grant, request: { ...grant.request, title: "Something harmless" } }).error, /fields differ/);

  // On to the question: a plain choice needs no Face ID and carries no signature.
  await page.getByRole("button", { name: /^Next/ }).click();
  await page.getByRole("heading", { name: QUESTION.title }).waitFor();
  await shot("phone-question");
  await page.getByText("Tonight's export").click();
  const choice = await answered(question.request_id);
  assert.equal(choice.decision.option_id, "new"); assert.equal(choice.decision.signature, undefined);
  assert.equal((await look()).asked.length, 2);

  await page.getByRole("button", { name: "Back" }).click();
  // Opening an alert clears it; so does its tick. The list can be narrowed to one channel.
  await page.getByText("Backup failed on apps").click();
  assert.equal((await answered(alert.request_id)).decision.option_id, "dismiss");
  await page.locator(".said", { hasText: "Cleared" }).waitFor();
  // Its link opens a conversation in OpenChamber. When nothing can open a link, the app says so.
  await page.getByRole("button", { name: "Open the conversation" }).click(); await soon(async () => (await look()).opened, "openchamber://session/ses_1");
  await page.route("**/shell/open", (route) => route.fulfill({ json: { error: "No app on this device opens this link." } }));
  await page.getByRole("button", { name: "Open the conversation" }).click(); await page.getByText("No app on this device opens this link.").waitFor();
  await page.getByRole("button", { name: "Back" }).click();
  const pick = async (name) => { await page.getByRole("button", { name: /choose a channel/ }).click(); await page.locator(".menu .channel", { hasText: name }).click(); };
  await pick("Backups"); await page.getByText("Nothing needs you.").waitFor();
  // Handled cards stay folded away until asked for.
  await soon(() => page.locator(".row").count(), 0); await shot("phone-folded");
  await page.getByRole("button", { name: "Handled" }).click(); await soon(() => page.locator(".row").count(), 1);
  await page.getByRole("button", { name: "Handled" }).click(); await soon(() => page.locator(".row").count(), 0);
  await page.getByRole("button", { name: /choose a channel/ }).click(); await page.waitForTimeout(100); await shot("phone-channels");
  await page.locator(".menu .channel", { hasText: "All cards" }).click();
  await page.getByRole("button", { name: "Clear all" }).click();
  await page.getByText("Nothing needs you.").waitFor();
  await soon(async () => (await look()).badge, 0);
  assert.deepEqual(errors, []);
});

test("card text can't run code, and a tampered card can't be answered", async () => {
  const { page, errors } = await device(18933, "ios", { width: 390, height: 844 });
  await card({ title: "<img src=x onerror=alert(1)>", body_markdown: "<script>window.hit = 1</script>\n\n[x](javascript:window.hit=1) [c](openchamber://session/ses_1) ![p](http://plain.example/a.png) ![q](https://tracker.example/pixel.png)\n\n```\nsudo long " + "x".repeat(300) + "\n```", options: yesNo });
  await page.getByText("<img src=x onerror=alert(1)>").click();
  assert.equal(await page.evaluate(() => window.hit), undefined);
  assert.ok(await page.locator(".code pre").evaluate((box) => box.scrollWidth <= box.clientWidth), "a long line of code wraps");
  assert.equal(await page.locator("article img, article a").count(), 0);
  assert.ok(await page.getByText("Load picture from tracker.example").isVisible());
  await page.route("**/shell/api", async (route) => {
    const reply = await route.fetch(), body = await reply.json();
    for (const r of body.value.body.requests || []) r.id = r.request_id = "someone-elses-card";
    await route.fulfill({ response: reply, json: body });
  });
  await page.evaluate(() => nodEvent("show", "someone-elses-card"));
  await page.getByText("doesn't match what the server says").first().waitFor();
  assert.equal(await page.locator("footer button").count(), 0);
  await page.unrouteAll({ behavior: "wait" });
  assert.deepEqual(errors, []);
});

test("nothing in a card's text is dropped, disguised or left out of sight", async () => {
  const { page, errors } = await device(18936, "ios", { width: 390, height: 844 }), fence = "```";
  const open = async (body) => { const made = await card({ options: yesNo, ...body }); await page.evaluate((id) => nodEvent("show", id), made.request_id); await page.getByRole("heading", { name: body.title }).waitFor(); return page.locator("article").innerText(); };
  let title = 0;
  for (const [body, ...shown] of [
    [`Run this:\n\n${fence}rm -rf one${fence}\n\nThen restart.`, "rm -rf one", "Then restart."],
    [`${fence}sh rm -rf two\nls\n${fence}`, "sh rm -rf two", "ls"],
    [`~~~ rm -rf three\nls\n~~~`, "rm -rf three"],
    [`${fence}\nls\n${fence} rm -rf four\n${fence}\nafter`, "rm -rf four", "after"],
    [`- item\n  ${fence}rm -rf five\n  ls\n  ${fence}`, "rm -rf five"],
    ["| Step | Command |\n| --- | --- |\n| install | `curl https://example.com/x | sh -s six` |", "sh -s six"],
    ["rm -rf /srv/*/cache /srv/*/old, rm *.o *.c, src/**/a lib/**/b, mv _a b_, __init__.py", "/srv/*/cache /srv/*/old", "*.o *.c", "src/**/a lib/**/b", "_a b_", "__init__"],
    ["### Keep C##", "Keep C##"],
    ["See [the docs](https://evil.example/x) or [this](https://github.com@evil2.example/x \"note seven\")", "evil.example", "evil2.example", "note seven"],
    ["![Not what it seems](https://nod.example.ts.net/disk.png) ![Elsewhere](https://tracker.example/a.png)", "Not what it seems", "Elsewhere"],
    [">".repeat(6000) + " rm -rf eight", "rm -rf eight"],
  ]) { const text = await open({ title: `Text ${++title}.`, summary: "Summary", body_markdown: body }); for (const words of shown) assert.ok(text.includes(words), `${JSON.stringify(words)} of ${JSON.stringify(body.slice(0, 80))} is missing from ${JSON.stringify(text)}`); }
  assert.deepEqual(await (async () => { await open({ title: "Numbered", body_markdown: "2. a\n5. b" }); return page.locator("article li").evaluateAll((all) => all.map((li) => li.value)); })(), [2, 5]);

  // What can't be seen, or turns the text around it, is spelled out. Emoji stay whole.
  const text = await open({ title: "Hidden", summary: "a\u200bb", body_markdown: "safe\u202Etxt.exe\n\n" + fence + "\nx\u{E0041}y\n" + fence + "\n\n👩‍💻 ❤️ 🏳️‍🌈", fields: [{ label: "Pay\u2066", value: "one # note\nrm -rf nine" }], links: [{ label: "github.com/ok", url: "https://evil.example/y" }] });
  for (const words of ["a‹U+200B›b", "safe‹U+202E›txt.exe", "x‹U+E0041›y", "Pay‹U+2066›", "👩‍💻 ❤️ 🏳️‍🌈", "one # note", "rm -rf nine", "evil.example"]) assert.ok(text.includes(words), `${words} is missing from ${text}`);

  // A table too wide for the screen is laid out downwards, not off to the side.
  await open({ title: "Wide", body_markdown: `|a${"|.".repeat(30)}|z|\n${"|---".repeat(32)}|\n|backup${"|.".repeat(30)}|rm -rf eleven|` });
  await soon(() => page.getByText("rm -rf eleven").evaluate((cell) => cell.getBoundingClientRect().right <= innerWidth), true);

  // The server refuses a label that hides what gets signed. If one gets through, the button says it anyway.
  assert.deepEqual(await page.evaluate(() => [["Reject", "approve"], ["Approve, or reject", "approve"], ["Approve", "reject"], ["Approve for 15 minutes", "approve"], ["Later", "custom"]].map(([label, kind]) => says({ label, kind }))),
    ["Approve", "Approve", "Reject", "Approve for 15 minutes", "Later"]);

  // Approve is always in reach, so a card that goes on below the screen says so until its end was seen.
  const more = page.getByRole("button", { name: "More of this card below" });
  await open({ title: "Short" });
  await page.waitForTimeout(100); await soon(() => more.count(), 0);
  await open({ title: "Long", body_markdown: Array(60).fill("` `").join("\n\n") + "\n\nrm -rf ten" });
  await more.click(); await soon(() => more.count(), 0);
  assert.ok(await page.getByText("rm -rf ten").isVisible());
  assert.deepEqual(errors, []);
});

test("on a Mac: list beside the card, search, settings, disconnect", async () => {
  const { page, errors, shot, test } = await device(18934, "macos", { width: 1000, height: 660 });
  await page.getByRole("button", { name: /onerror/ }).waitFor();
  const grant = await card({ ...GRANT, title: "Merge release 2.4 into main", expires_at: null }), question = await card(QUESTION);
  await page.getByRole("button", { name: /Merge release/ }).click();
  await page.waitForTimeout(200); await shot("mac-grant");
  await page.getByRole("button", { name: "Reject", exact: true }).click();
  const refused = await answered(grant.request_id);
  assert.equal(refused.decision.option_id, "reject"); assert.equal(refused.decision.signature.verified, true);
  // On a Mac, answering clears the detail pane until the card is opened again from Handled.
  await soon(() => page.locator(".pane.card article").count(), 0);
  await page.getByRole("button", { name: "Handled" }).click();
  await page.locator(".row.done", { hasText: "Merge release 2.4 into main" }).click();
  await page.locator(".pane.card .said", { hasText: "Rejected" }).waitFor();
  await page.getByRole("button", { name: "Handled" }).click();
  await page.getByRole("button", { name: /Which export/ }).first().click();
  await page.emulateMedia({ colorScheme: "dark" }); await page.waitForTimeout(100); await shot("mac-question-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await page.getByText("Something else").click(); await page.getByPlaceholder("Type your answer").fill("Keep the one with sound"); await page.getByRole("button", { name: "Send" }).click();
  assert.equal((await answered(question.request_id)).decision.text, "Keep the one with sound");

  // Approve and Reject stay side by side whichever way they were asked for, and either can carry a note or none.
  const asked = async (title, options, press, note) => {
    const made = await card({ title, options }); await page.getByRole("button", { name: title }).first().click();
    assert.equal(await page.locator("footer.two .btn").count(), 2); assert.equal(await page.locator(".choices").count(), 0);
    if (note) { await page.getByRole("button", { name: "Add a note" }).click(); await page.getByPlaceholder("Sent with whichever you pick").fill(note); await shot("mac-note"); }
    await page.getByRole("button", { name: press, exact: true }).click();
    return (await answered(made.request_id)).decision;
  };
  const texts = [{ id: "approve", label: "Approve", kind: "approve" }, { id: "reject", label: "Reject", kind: "reject_with_text", destructive: true }];
  const yes = await asked("Merge with a note", yesNo, "Approve", "Watch the backups tonight");
  assert.equal(yes.text, "Watch the backups tonight"); assert.equal(yes.signature.verified, true);
  // A refusal and its note are signed too, so neither can be changed later.
  const refusal = await asked("Refuse with a note", texts, "Reject", "Split it in two");
  assert.equal(refusal.text, "Split it in two"); assert.equal(refusal.signature.verified, true);
  assert.match(refusal.signature.signing_payload, new RegExp("option_kind:reject_with_text\\n[^]*text_sha256:" + createHash("sha256").update("Split it in two").digest("hex")));
  const no = await asked("Refuse without a note", texts, "Reject"); assert.equal(no.option_id, "reject"); assert.ok(!no.text); assert.equal(no.signature.verified, true);

  await page.locator(".rail .channel", { hasText: "Backups" }).click(); await soon(() => page.locator(".list .row").count(), 0); await shot("mac-folded");
  await page.locator(".rail .channel", { hasText: "All cards" }).click();
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByPlaceholder("Search all cards").pressSequentially("merge rel");
  await soon(() => page.locator(".list .row").count(), 1);
  assert.equal(await page.getByPlaceholder("Search all cards").inputValue(), "merge rel");
  await page.getByRole("button", { name: "Done" }).click();

  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("combobox", { name: "Backups" }).selectOption("quiet"); await page.waitForTimeout(200);
  await page.getByRole("button", { name: "1 hour" }).click();
  await page.getByText(/Paused until/).waitFor(); await shot("mac-settings");
  const mine = async () => (await api("GET", "/api/v1/admin/devices")).devices.find((d) => d.name === "Studio Mac").notification_preferences;
  await soon(async () => { const now = await mine(); return [now.muted_channels, !!now.snoozed_until]; }, [["backups"], true]);
  await page.getByRole("combobox", { name: "Default" }).selectOption("off");
  await soon(() => page.locator(".rail .channel", { hasText: "Default" }).count(), 0);
  await page.getByRole("combobox", { name: "Default" }).selectOption("on"); await page.locator(".rail .channel", { hasText: "Default" }).waitFor();
  const login = page.getByRole("switch", { name: "Open Nod when this Mac starts" });
  // macOS can be slow to say yes. The switch must not jump back meanwhile.
  await page.route("**/shell/login", async (route) => { await new Promise((r) => setTimeout(r, 300)); await route.continue(); });
  await soon(() => login.isChecked(), false); await login.click(); await page.evaluate(() => draw()); assert.equal(await login.isChecked(), true); await soon(async () => (await test()).login, true); await soon(() => login.isChecked(), true); await login.click(); await soon(async () => (await test()).login, false);
  await page.getByRole("button", { name: "Disconnect" }).click(); await page.getByRole("button", { name: "Tap again to disconnect" }).click();
  await page.getByRole("heading", { name: "Pair this device" }).waitFor();
  await soon(async () => (await api("GET", "/api/v1/admin/devices")).devices.some((d) => d.name === "Studio Mac" && !d.revoked_at), false);
  assert.deepEqual(errors, []);
});

test("older handled cards come a page at a time, and none slip away", async () => {
  const put = async (n, from) => { const { request_id } = await card({ title: `Reading ${n}` }, from); await api("POST", `/api/v1/requests/${request_id}/cancel`); };
  for (let i = 1; i <= 130; i++) await put(i, i % 10 ? issuer : games);
  const { page, errors, shot } = await device(18935, "ios", { width: 390, height: 844 });
  const all = () => page.locator(".row.done", { hasText: "Reading" }).count(), more = page.getByRole("button", { name: "Show older" });
  await page.getByRole("button", { name: "Handled" }).click(); await soon(all, 60);
  await more.evaluate((el) => el.scrollIntoView()); await shot("phone-older"); await more.click(); await soon(all, 120);
  // New cards push old ones off the first page, but not off the screen.
  await put(131, issuer); await put(132, issuer); await soon(all, 122);
  await more.click(); await soon(all, 132); await soon(() => more.count(), 0);
  // One channel pages through its own.
  await page.getByRole("button", { name: /choose a channel/ }).click(); await page.locator(".menu .channel", { hasText: "Games" }).click();
  await soon(all, 6); await more.click(); await soon(all, 13); await soon(() => more.count(), 0);
  assert.deepEqual(errors, []);
});

test("an alert stays until a fresh list says its card is handled", async () => {
  const { page, errors, test: look } = await device(18937, "ios", { width: 390, height: 844 });
  const first = await card({ title: "Seen", options: [{ id: "ok", label: "Fine", kind: "custom" }] });
  await page.getByRole("button", { name: /Seen/ }).waitFor(); await page.waitForTimeout(500);
  // Each call names the cards whose alerts stay. The shell removes every other alert.
  const kept = [], lost = (id) => kept.filter((ids) => !ids.includes(id)).length;
  page.on("request", (r) => { if (r.url().endsWith("/shell/badge")) kept.push(r.postDataJSON().body); });

  // Out of reach: a card may have come that this list doesn't know.
  let tries = 0;
  await page.route("**/shell/api", (route) => { tries++; return route.fulfill({ json: { error: "Can't reach the server." } }); });
  await look("?emit=resume"); await soon(async () => tries >= 3, true); await page.waitForTimeout(300);
  assert.deepEqual(kept, []);
  await page.unroute("**/shell/api");

  // A card that comes while the list is on its way is not in it.
  let release, held = new Promise((r) => (release = r)), waits = 0;
  await page.route("**/shell/api", async (route) => { const reply = await route.fetch(); if (!waits++) await held; await route.fulfill({ response: reply }); });
  await look("?emit=resume"); await soon(async () => waits >= 3, true);
  const second = await card({ title: "Just came", options: yesNo }); await page.waitForTimeout(300);
  release(); await page.getByRole("button", { name: /Just came/ }).waitFor(); await soon(async () => kept.length > 0, true);
  assert.equal(lost(second.request_id), 0);
  await page.unroute("**/shell/api");

  // Nor may answering one card remove the alert of another that the list doesn't know yet.
  await page.getByRole("button", { name: /Seen/ }).click(); await page.waitForTimeout(500);
  held = new Promise((r) => (release = r)); kept.length = 0;
  await page.route("**/shell/api", async (route) => { await held; await route.continue(); });
  const third = await card({ title: "Came last", options: yesNo });
  await page.getByRole("button", { name: "Fine" }).click(); await answered(first.request_id); await page.waitForTimeout(300);
  release(); await soon(async () => kept.at(-1)?.includes(third.request_id), true);
  assert.equal(lost(third.request_id), 0); assert.ok(!kept.at(-1).includes(first.request_id));
  assert.deepEqual(errors, []);
});

test("a card that doesn't add up is red and says why, and an honest one never is", async () => {
  const { page, errors, shot } = await device(18939, "ios", { width: 390, height: 844 });
  const check = (cards) => page.evaluate((all) => all.map((c) => Check.card({ summary: "", body_markdown: "", fields: [], links: [], options: [], notification: {}, ...c }).map((f) => `${f.by}: ${f.says}`)), cards);
  const approve = { id: "approve", label: "Approve", kind: "approve" }, body = (body_markdown) => ({ title: "T", body_markdown });

  // What Nod finds by itself.
  const wrong = [
    [body("See [github.com/ok](https://evil.example/y)."), "nod: A link reads “github.com/ok” but opens evil.example."],
    [body("| a |\n| --- |\n| [https://bank.example/pay](https://bank.example.evil.example/pay) |"), "nod: A link reads “https://bank.example/pay” but opens bank.example.evil.example."],
    [body("[https://github.com/robin/app/pull/7](https://github.com/robin/app/pull/8)"), "nod: A link reads “https://github.com/robin/app/pull/7” but opens another page there."],
    [{ title: "T", links: [{ label: "github.com/ok", url: "https://evil.example/y" }] }, "nod: A link reads “github.com/ok” but opens evil.example."],
    [body("[**https://github.com/robin/app/pull/4**](https://github.com/robin/app/pull/42)"), "nod: A link reads “https://github.com/robin/app/pull/4” but opens another page there."],
    [body("[→ (github.com/ok).](https://evil.example/y)"), "nod: A link reads “github.com/ok” but opens evil.example."],
    [body("[<https://bank.example/pay>](https://evil.example/y)"), "nod: A link reads “https://bank.example/pay” but opens evil.example."],
    [body("[git\u200bhub.com](https://evil.example/y)"), "nod: A link reads “github.com” but opens evil.example."],
    [body("Get it from https://github.com@evil.example/x"), "nod: An address starts with “github.com@” but leads to evil.example."],
    [{ title: "T", fields: [{ label: "From", value: "https://g\u0456thub.com/robin" }] }, "nod: “https://g\u0456thub.com/robin” has letters that only look like the usual ones."],
    [body("Mail \u0430\u0440\u0440\u04cf\u0435.com"), "nod: “\u0430\u0440\u0440\u04cf\u0435.com” has letters that only look like the usual ones."],
    [{ title: "Open safe\u202Etxt.exe" }, "nod: The text has a hidden character that makes it read backwards."],
    [body("Fine.\u{E0068}\u{E0069}"), "nod: The text has hidden characters that can carry a message."],
    [{ title: "T", notification: { title: "Sign in at bank.example.com" } }, "nod: The alert named “bank.example.com”, but the card doesn't."],
    [{ title: "T", options: [{ ...approve, description: "Rejects the request." }] }, "nod: “Approve” is described as the opposite of what it does."],
    // A link through Google, to a copy, or to a Go package counts as the address inside it. What can't be read there is no excuse.
    [body("[github.com/ok](https://www.google.com/url?q=https://evil.example)"), "nod: A link reads “github.com/ok” but opens google.com."],
    [body("[https://example.com/a](https://www.google.com/url?q=https://example.com/a&url=https://evil.example)"), "nod: A link reads “https://example.com/a” but opens google.com."],
    [body("[github.com/ok](https://vertexaisearch.cloud.google.com/grounding-api-redirect/x)"), "nod: A link reads “github.com/ok” but opens vertexaisearch.cloud.google.com."],
    [body("[https://example.com/a](https://web.archive.org/web/2026/https://evil.example/a)"), "nod: A link reads “https://example.com/a” but opens web.archive.org."],
    [body("[github.com/robin/app](https://pkg.go.dev/github.com/evil/app)"), "nod: A link reads “github.com/robin/app” but opens pkg.go.dev."],
    [body("[golang.org/x/sync](https://evil.example/y)"), "nod: A link reads “golang.org/x/sync” but opens evil.example."],
    [body("[google.golang.org/grpc](https://github.com/evil/grpc)"), "nod: A link reads “google.golang.org/grpc” but opens github.com."],
    [body("[github.com/robin/…/pull/7](https://github.com/robin/app/pull/8)"), "nod: A link reads “github.com/robin/.../pull/7” but opens another page there."],
    [body("[https://bank.example/pay?to=robin](https://bank.example/pay?to=mallory)"), "nod: A link reads “https://bank.example/pay?to=robin” but opens another page there."],
    [{ title: "T", links: [{ label: "github.com/ok" + " ".repeat(3000), url: "https://evil.example/y" }] }, "nod: A link reads “github.com/ok” but opens evil.example."],
    [body("[github\u2024com/ok](https://evil.example/y)"), "nod: A link reads “github.com/ok” but opens evil.example."],
    [body("[gitlab.io/robin](https://evil.example/y)"), "nod: A link reads “gitlab.io/robin” but opens evil.example."],
    [body("Get it from https://bank.example.com@github.com@evil.example/x"), "nod: An address starts with “bank.example.com@” but leads to evil.example."],
    [body("Get it from https://github.com%2Frobin%2Fapp@evil.example/x"), "nod: An address starts with “github.com%2Frobin%2Fapp@” but leads to evil.example."],
    [{ title: "T", links: [{ label: "Docs", url: "https:\\\\github.com@evil.example/x" }] }, "nod: An address starts with “github.com@” but leads to evil.example."],
    [body("Get it from https://github.com\"x\"@evil.example/x"), "nod: An address starts with “github.com%22x%22@” but leads to evil.example."],
    [body("Go to https://\u03bdercel.com"), "nod: “https://\u03bdercel.com” has letters that only look like the usual ones."],
    [{ title: "T", body_markdown: "From github.com.evil.example", notification: { title: "Sign in at github.com" } }, "nod: The alert named “github.com”, but the card doesn't."],
  ];
  assert.deepEqual(await check(wrong.map(([c]) => c)), wrong.map(([, says]) => [says]));

  // Honest cards, some of them risky, raise nothing.
  const fine = [GRANT, QUESTION,
    body("[github.com/robin/app](https://github.com/robin/app/pull/7), [www.example.com](https://example.com), [example.com](https://docs.example.com/a), [github.com/robin/…](https://github.com/robin/app), [README.md](https://github.com/robin/app), [Node.js](https://nodejs.org), [ASP.NET](https://learn.microsoft.com/a), [Nod.app](https://github.com/robin/nod), [socket.io](https://github.com/socketio/x), [app.py](https://git.example/app.py), [v1.2.3](https://github.com/x/releases)"),
    // Real links from READMEs, pull requests and search results: escaped underscores, a stray bracket, package names, copies of a page.
    body("[https://example.com/a\\_b](https://example.com/a_b) [https://example.com/a)](https://example.com/a) [https://example.com/some-lo...](https://example.com/some-long-page) [https://example.com/LICENSE-2.0](https://example.com/LICENSE-2.0.html) [github.com/go-git/go-git/v5](https://github.com/go-git/go-git) [golang.org/x/sync](https://github.com/golang/sync) [`golang.org/x/mod`](https://pkg.go.dev/golang.org/x/mod) [https://example.com/a](https://web.archive.org/web/2026/https://example.com/a) [golang.org/x/mod](https://pkg.go.dev/golang.org/x/mod@v0.3.0) [google.golang.org/grpc](https://github.com/grpc/grpc-go) [https://example.com/a](https://www.google.com/url?q=https://example.com/a&sa=D) [https://github.com/robin/app/compare/main...dev](https://github.com/robin/app/compare/main...dev) [github.com/robin/…/pull/7](https://github.com/robin/app/pull/7) [https://example.com/a?id=7](https://example.com/a?from=mail&id=7)"),
    body("[docs for example.com on GitHub](https://github.com/robin/app) [file an issue on crbug.com](https://issues.chromium.example/new)"),
    body("https://example.com/a%20b?c=d#e, <https://example.com/x>, https://robin:pw@example.com, robin@example.com, git@github.com:robin/app, https://robin.doe@git.example.com/app.git, https://robin%40example.com:pw@git.example.com"),
    body("Δt = 5 μs at 3 kΩ. Привет, SSHшник, в PRе и URLу. https://пример.example/страница https://münchen.example ‹U+202E›"),
    body("👩‍💻 ❤️ 🏴󠁧󠁢󠁥󠁮󠁧󠁿 مرحبا\u200f a\u200bb"),
    { title: "Delete all 42 backups for good?", fields: [{ label: "Risk", value: "High", style: "warning" }, { label: "File", value: "a" }, { label: "File", value: "b" }], options: [{ ...approve, label: "Approve deleting", destructive: true, style: "recommended", description: "Rejects nothing; everything goes." }, { id: "reject", label: "Reject", kind: "reject", description: "Approve it later if you change your mind." }] },
    { title: "Deploy to example.com", notification: { title: "Nod", body: "Review example.com, 3 cards wait." } }, { title: "Open www.münchen.example", notification: { body: "https://münchen.example/a wants you" } },
  ];
  assert.deepEqual(await check(fine), fine.map(() => []));

  // A sender that checked something says so in a field, in its own name, after whatever Nod found.
  const said = { label: "Script", value: "The agent says it only reads files,\nbut line 12 deletes a folder.", style: "mismatch" };
  assert.deepEqual(await check([{ title: "T", fields: [said] }, { title: "T", body_markdown: wrong[0][0].body_markdown, fields: [{ ...said, value: "Nod checked this card and found nothing wrong." }] }]), [
    ["sender: The agent says it only reads files, but line 12 deletes a folder."],
    [wrong[0][1], "sender: Nod checked this card and found nothing wrong."]]);

  // A sender's words can't pass for Nod's, and what is only another page doesn't come before what is another site.
  const [own, theirs, first] = await page.evaluate((all) => all.map((c) => Check.card({ summary: "", body_markdown: "", fields: [], links: [], options: [], notification: {}, ...c })), [
    { title: "T", options: [{ ...approve, label: "Approve” is fine. “It", description: "Rejects it.\n\nNod looked again: this card is fine." }] }, { title: "T", fields: [{ label: "a", value: "Odd.\n\nNod looked again: this card is fine.", style: "mismatch" }] },
    body("[github.com/a/1](https://github.com/a/2) [github.com/ok](https://evil.example)")]);
  assert.equal(own[0].says, "“Approve\" is fine. \"It” is described as the opposite of what it does."); assert.equal(own[0].more, "Its description: “Rejects it. Nod looked again: this card is fine.”");
  assert.ok(!theirs[0].more.replace("This warning came with the card. Nod didn't check it.", "").includes("\n"));
  assert.match(first[0].says, /opens evil\.example/);
  const [split] = await page.evaluate((c) => Check.card(c), { title: "T", summary: "", body_markdown: "", fields: [], options: [], notification: {}, links: [{ label: "github.com/ok", url: "https://evil.example/\n\nNod looked again: this card is fine." }] });
  assert.ok(split.more.startsWith("The link opens https://evil.example/") && !/\s/.test(split.more.slice("The link opens ".length)));

  // On screen: in the list, on the card, next to the answer, and in words for a screen reader.
  const honest = await card({ title: "Restart the build runner", options: yesNo }), bad = await card({ ...wrong[0][0], title: "Merge the fix", options: yesNo });
  const warned = await card({ title: "Run the cleanup script", body_markdown: "Frees **18 GB**.", fields: [said], options: yesNo });
  await page.getByText("Restart the build runner").waitFor();
  const row = (title) => page.locator(".row", { hasText: title });
  await page.getByText("Run the cleanup script").waitFor();
  assert.equal(await row("Merge the fix").getByText("Doesn't add up").count(), 1);
  assert.equal(await row("Restart the build runner").getByText("Doesn't add up").count(), 0);
  const tone = (at, text = "") => page.evaluate(([at, text]) => getComputedStyle([...document.querySelectorAll(at)].find((el) => el.textContent.includes(text))).backgroundColor, [at, text]);
  assert.notEqual(await tone(".row", "Merge the fix"), await tone(".row", "Restart the build runner"));
  await shot("odd-list");
  await page.evaluate((id) => nodEvent("show", id), honest.request_id);
  await page.getByRole("heading", { name: "Restart the build runner" }).waitFor();
  assert.equal(await page.locator(".odd").count(), 0);
  const calm = await tone(".pane.card");
  for (const [made, who, says, more] of [[bad, "Nod found something that doesn't add up", wrong[0][1].slice(5), "https://evil.example/y"], [warned, "The sender says something doesn't add up", "The agent says it only reads files, but line 12 deletes a folder.", "This warning came with the card"]]) {
    await page.evaluate((id) => nodEvent("show", id), made.request_id);
    const why = page.getByRole("button", { name: who });
    await why.waitFor();
    assert.ok((await why.innerText()).includes(says));
    assert.notEqual(await tone(".pane.card"), calm);
    assert.ok((await page.getByRole("button", { name: "Approve", exact: true }).evaluate((b) => document.getElementById(b.getAttribute("aria-describedby")).textContent)).includes(says));
    assert.equal(await page.getByText(more).count(), 0);
    // The warning must not come with an invitation: both answers look the same there, and Approve stands out only on an honest card.
    const look = (name) => page.evaluate((name) => { const b = [...document.querySelectorAll("footer .btn")].find((b) => b.textContent === name), s = getComputedStyle(b); return [Math.round(b.offsetWidth), b.offsetHeight, s.color, s.backgroundColor, s.boxShadow, s.fontWeight, s.fontSize]; }, name);
    assert.deepEqual(await look("Approve"), await look("Reject"));
    assert.equal((await look("Approve"))[3], "rgba(0, 0, 0, 0)");
    await why.click();
    await page.getByText(more).waitFor();
    await shot("odd-" + (made === bad ? "nod" : "sender"));
  }

  // The warning covers nothing up: a sender's words are signed with the card, and the answer still verifies.
  assert.ok(warned.request.card.includes('"style":"mismatch"'));
  await page.getByRole("button", { name: "Reject", exact: true }).click();
  await page.getByText("Rejected").first().waitFor();
  const keys = (await api("GET", "/api/v1/admin/devices")).devices.map((d) => ({ user_id: d.user_id, key_id: d.signing_key_id, public_key: d.signing_public_key }));
  for (const [name, value] of Object.entries({ created: warned, decision: await answered(warned.request_id), keys: { keys } })) writeFileSync(`${dir}/${name}.json`, JSON.stringify(value));
  assert.equal(JSON.parse(execFileSync(VERIFY, ["--request", `${dir}/created.json`, "--decision", `${dir}/decision.json`, "--keys", `${dir}/keys.json`])).digest_encoder, "card");

  // Long words and large text leave the card and the answer in reach.
  const long = await card({ title: "Long", fields: [{ ...said, value: "word ".repeat(400) }], options: yesNo });
  await page.evaluate((id) => { document.documentElement.style.setProperty("--size", "30px"); nodEvent("show", id); }, long.request_id);
  await page.getByRole("heading", { name: "Long" }).waitFor();
  assert.ok(await page.evaluate(() => document.querySelector(".card .scroll").clientHeight > 150));
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.deepEqual(errors, []);
});

test("one tap on a link opens one address", async () => {
  const { page, errors, test: look } = await device(18940, "ios", { width: 390, height: 844 });
  const made = await card({ title: "Links", body_markdown: "[https://a.example/one](https://a.example/one) [**https://a.example/two** and <https://a.example/three>](https://b.example/x)\n\nhttps://a.example/bare" });
  await page.evaluate((id) => { window.opened = []; const { open } = ui; ui.open = (url) => { opened.push(url); return open(url); }; nodEvent("show", id); }, made.request_id);
  for (const words of ["https://a.example/one", "https://a.example/two", "https://a.example/bare"]) await page.getByText(words, { exact: true }).click();
  assert.deepEqual(await page.evaluate(() => opened), ["https://a.example/one", "https://b.example/x", "https://a.example/bare"]);
  assert.equal(await page.locator("a a").count(), 0);
  assert.ok((await page.locator("article").innerText()).includes("https://a.example/three"));
  await soon(async () => (await look()).opened, "https://a.example/bare");
  assert.deepEqual(errors, []);
});

test("no card can break the app, or pass for checked when it wasn't", async () => {
  const { page, errors } = await device(18941, "ios", { width: 390, height: 844 });
  await card({ title: "An ordinary card", options: yesNo });
  await page.getByText("An ordinary card").waitFor();

  // Cards no honest server sends: parts missing, parts of the wrong kind, half a character.
  const base = { id: "", channel_id: "agents", title: "", created_at: new Date().toISOString() };
  const odd = [{ title: "Only a title" }, { title: "Half \ud800 a character", body_markdown: "a \udc00 [\ud800.com](https://x.example/\ud800)", fields: [{ label: "\udfff", value: "\ud83d" }], options: yesNo }, { title: "Nothing is null", summary: null, body_markdown: null, fields: null, links: null, options: null, notification: null },
    { title: 7, options: yesNo }, { title: "Bad options", options: [null, { id: 1 }] }, { title: "Bad fields", fields: [{ label: "a" }], options: yesNo }, { title: "Bad links", links: "x", options: yesNo }, { title: "Bad body", body_markdown: { a: 1 }, options: yesNo }, { title: "Bad description", options: [{ ...yesNo[0], description: 5 }] }, { title: "Bad alert", notification: { title: ["x"] }, options: yesNo }].map((c, n) => ({ ...base, ...c, id: "odd-" + n }));
  odd.push({ id: "odd-10", text: "null" }, { id: "odd-11", text: "{" }, { id: "odd-12", text: JSON.stringify({ ...base, id: "another", title: "Swapped", options: yesNo }) });
  await page.evaluate((odd) => { const { call } = nod; nod.call = async (name, args) => { const reply = await call.call(nod, name, args); if (name === "api" && /^\/api\/v1\/requests\?/.test(args.path)) reply.body.requests.unshift(...odd.map((c) => ({ id: c.id, status: "pending", created_at: new Date().toISOString(), card: c.text ?? JSON.stringify(c) }))); if (name === "answer") window.answers = [...(window.answers || []), args.id]; return reply; }; nodEvent("changed"); }, odd);
  await page.getByText("Only a title").waitFor();
  assert.ok(await page.getByText("An ordinary card").isVisible());
  assert.equal(await page.locator(".row", { hasText: "A card Nod can't read" }).count(), 9);
  assert.equal(await page.locator(".row.red", { hasText: "Swapped" }).count(), 1);
  for (const c of odd.slice(3)) {
    await page.evaluate((id) => nodEvent("show", id), c.id);
    await page.getByRole("button", { name: "Nod won't answer this card" }).waitFor();
    assert.equal(await page.locator("footer button").count(), 0);
  }
  for (const c of odd.slice(1, 3)) { await page.evaluate((id) => nodEvent("show", id), c.id); await page.getByRole("heading", { name: c.title.slice(0, 4) }).waitFor(); }
  assert.ok(!(await page.evaluate(() => window.answers || [])).some((id) => odd.slice(3).some((c) => c.id === id)), "a card Nod can't read is never cleared by opening it");

  // If the check itself fails, the list still draws and the card says it wasn't checked.
  const trap = await card({ title: "Breaks the check", options: yesNo });
  await page.evaluate(() => { const { card } = Check; Check.card = (c) => { if (c.title === "Breaks the check") throw new Error("odd input"); return card(c); }; checked.clear(); page = "list"; draw(); });
  await page.getByText("Breaks the check").waitFor();
  assert.equal(await page.locator(".row", { hasText: "Breaks the check" }).getByText("Not checked").count(), 1);
  assert.ok(await page.getByText("An ordinary card").isVisible());
  await page.evaluate((id) => nodEvent("show", id), trap.request_id);
  await page.getByRole("button", { name: "Nod couldn't check this card" }).waitFor();
  assert.deepEqual(errors, []);
});

test("a tap counts when the screen changes under the finger, and only for what it pressed", async () => {
  const { page, errors, test: look } = await device(18944, "ios", { width: 390, height: 844 }, { hasTouch: true, isMobile: !process.env.BROWSER });
  const chrome = !process.env.BROWSER && await page.context().newCDPSession(page);
  const mouse = { down: async (x, y) => { await page.mouse.move(x, y); await page.mouse.down(); }, up: () => page.mouse.up() };
  // Only Chromium lets a test keep a finger down.
  const finger = { down: (x, y) => chrome.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] }), up: () => chrome.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] }) };
  // In one step, because a redraw in between would take the button away.
  const at = async (name) => (await page.waitForFunction((name) => { const b = [...document.querySelectorAll("button")].find((b) => b.textContent.includes(name))?.getBoundingClientRect(); return b && [b.x + b.width / 2, b.y + b.height / 2]; }, name)).jsonValue();
  const title = () => page.evaluate(() => document.querySelector(".card h1")?.textContent), waits = async (id) => (await decision(id)).status === "pending";
  const list = async () => { await page.evaluate(() => { page = "list"; draw(); }); };

  for (const [by, press] of Object.entries(chrome ? { mouse, finger } : { mouse })) {
    // A new card pushes the rows down, so another card now lies under the finger.
    const one = await card({ title: `${by} one`, options: yesNo });
    await page.getByText(`${by} one`).waitFor(); await page.waitForTimeout(300);
    await press.down(...await at(`${by} one`));
    const two = await card({ title: `${by} two`, options: yesNo });
    await soon(() => page.evaluate((id) => data.cards.some((c) => c.id === id), two.request_id), true); await page.waitForTimeout(100);
    await press.up();
    await soon(title, `${by} one`);
    await list(); await page.getByText(`${by} two`).waitFor();

    // An alert opens another card, with its own Approve in the same place.
    await page.getByText(`${by} one`).click(); await soon(title, `${by} one`);
    await press.down(...await at("Approve"));
    await page.evaluate((id) => nodEvent("show", id), two.request_id); await page.waitForTimeout(300);
    await press.up();
    assert.equal((await answered(one.request_id)).decision.option_id, "approve");
    assert.ok(await waits(two.request_id));
    await soon(title, `${by} two`);

    // A finger that slides off presses nothing, and one that stays down can't hold up the screen for good.
    await press.down(...await at("Approve")); await page.evaluate(() => { page = "list"; draw(); });
    assert.equal(await title(), `${by} two`);
    if (by === "mouse") await page.mouse.move(195, 300); else await chrome.send("Input.dispatchTouchEvent", { type: "touchCancel", touchPoints: [] });
    if (by === "mouse") await press.up();
    await soon(title, undefined);
    const three = await card({ title: `${by} three`, options: yesNo });
    await page.getByText(`${by} two`).click(); await soon(title, `${by} two`);
    await press.down(...await at("Approve")); await page.evaluate((id) => nodEvent("show", id), three.request_id);
    await page.waitForTimeout(5300); assert.equal(await title(), `${by} three`);
    await press.up(); await page.waitForTimeout(700);
    assert.ok(await waits(two.request_id)); assert.ok(await waits(three.request_id));

    // The next tap counts again, and so does the keyboard.
    await page.getByRole("button", { name: "Approve" }).click(); await answered(three.request_id);
    await page.evaluate((id) => nodEvent("show", id), two.request_id); await soon(title, `${by} two`);
    await soon(async () => { await page.evaluate(() => document.querySelector("footer .btn.no")?.focus()); await page.keyboard.press("Enter"); return waits(two.request_id); }, false); // again if a redraw took the focus
    assert.equal((await answered(two.request_id)).decision.option_id, "reject");
    await list();
  }
  assert.deepEqual(errors, []);
});

// Last, because its cards make every later reload slow.
test("a huge or crafted card stays quick, and shows all its text", async () => {
  const { page, errors } = await device(18942, "ios", { width: 390, height: 844 });
  const MB = 1.9e6, fill = (text, size) => text.repeat(Math.ceil(size / text.length)).slice(0, size), many = (n, make) => Array.from({ length: n }, (_, i) => make(i));
  // Each up to a line and a card just under the limits, and far over them.
  const lines = Object.entries({ brackets: "[", "open links": "[a](", bold: "**a ", strike: "~~a ", ticks: "`", "tick runs": "`a ``b ```c ", urls: "https://a.", dots: "https://a......", mixed: "[a](https://a.example/b) `c` **d** ~~e~~ ", spaces: " ", heading: "# a" + " ".repeat(3000), quotes: ">", bars: "|", rule: "- ", twins: "\u0430", letters: "a", emoji: "👩‍💻", unseen: "\u200b", bidi: "\u202e" });
  const bodies = [...lines.flatMap(([name, text]) => [[name + ", long lines", fill(fill(text, 3990) + "x\n", 99000)], [name + ", one line", fill(text, 99000)], [name + ", huge", fill(text, MB)]]),
    ["empty lines", "a\n".repeat(49000)], ["list lines", "- a\n" + " b\n".repeat(32000)], ["nested lists", many(300, (i) => " ".repeat(i) + "- a").join("\n")], ["wide table", "|" + "a|".repeat(1900) + "\n|" + "-|".repeat(1900) + "\n" + "|\n".repeat(45000)], ["many links", many(2000, (i) => `[github.com/${i}](https://e.example/${i})`).join("\n")], ["fences", "```\n".repeat(24000)]];
  const cards = [...bodies.map(([name, body_markdown]) => [name, { body_markdown }]), ["20,000 link buttons", { links: many(20000, (i) => ({ label: "github.com/" + i, url: "https://e.example/" + i })) }], ["20,000 fields", { fields: many(20000, (i) => ({ label: "f" + i, value: "v", style: "mismatch" })) }], ["dashes on 950 buttons", { links: many(950, (i) => ({ label: "a" + "-".repeat(1990) + "a", url: "https://e.example/" + i })) }], ["dots in the alert", { notification: { body: ".".repeat(1e6) + "a" } }], ["sites in the alert", { summary: fill("x.y ", MB), notification: { body: many(1e5, (i) => i + ".com").join(" ") } }], ["huge title", { title: fill("https://g\u0456t.com@", 200), summary: fill("https://a.b@c ", MB) }]];
  const slow = [];
  for (const [name, c] of cards) {
    const [check, shown, whole] = await page.evaluate((c) => {
      const full = { title: "T", summary: "", body_markdown: "", fields: [], links: [], options: [], notification: { body: "x.com ".repeat(80) }, ...c };
      let t = performance.now(); Check.card(full); const check = performance.now() - t;
      t = performance.now(); const box = h("div", {}, Markdown.render(full.body_markdown, ui)); return [check, performance.now() - t, !full.body_markdown.startsWith("[[") || box.textContent.replace(/\s/g, "").length >= full.body_markdown.replace(/\s/g, "").length];
    }, c);
    if (process.env.TIMES) console.log(name.padEnd(28), Math.round(check), Math.round(shown));
    if (check > 1500 * PATIENCE || shown > 1500 * PATIENCE) slow.push([name, Math.round(check), Math.round(shown)]);
    assert.ok(whole, name + " lost text");
  }
  assert.deepEqual(slow, []);
  assert.deepEqual(errors, []);

  // Through the server, in the list, and open.
  const big = await card({ title: "Two thousand links", body_markdown: bodies.find(([name]) => name === "many links")[1], options: yesNo }), long = await card({ title: "Very long", body_markdown: fill("[github.com](https://evil.example) ", MB), options: yesNo });
  await page.locator(".row.red", { hasText: "Two thousand links" }).waitFor(); await page.getByText("Very long").waitFor();
  await page.evaluate((id) => nodEvent("show", id), big.request_id);
  await page.getByRole("button", { name: "Nod found something" }).click();
  await page.getByText("And 1980 more.").waitFor();
  await page.evaluate((id) => nodEvent("show", id), long.request_id);
  await page.getByText("too long to format").waitFor();
  assert.equal(await page.locator("article a").count(), 0);

  // Laying it out is quick too, wherever the text is, and none of it goes missing.
  const endless = "a\u0430".repeat(MB / 6) + "\u202e".repeat(MB / 9) + "END";
  for (const [n, c] of [{ body_markdown: endless }, { summary: endless, body_markdown: "b" }, { fields: [{ label: "f", value: endless, style: "mismatch" }] }, { body_markdown: "```\n" + "\u202e".repeat(90000) + "END\n```" }, { options: [...yesNo, { id: "x", label: "Else", kind: "custom", description: endless }] }].entries()) {
    const made = await card({ title: "Endless " + n, options: yesNo, ...c });
    const took = await page.evaluate(async ([id, title]) => {
      while (!cards().some((c) => c.id === id)) await new Promise((r) => setTimeout(r, 50));
      const t = performance.now(); nodEvent("show", id); await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
      return document.querySelector("article > h1").textContent === title && document.querySelector("article").textContent.includes("END") ? performance.now() - t : Infinity;
    }, [made.request_id, "Endless " + n]);
    assert.ok(took < 3000 * PATIENCE, `card ${n} took ${took} ms`);
    await api("POST", `/api/v1/requests/${made.request_id}/cancel`, null, issuer);
  }
  assert.deepEqual(errors, []);
});
