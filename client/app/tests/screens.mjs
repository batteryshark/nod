/* Makes the README's pictures: the real app and admin page, on a real server, with invented cards.
     node screens.mjs [OUT]    after cargo build -p nod-server, with Node 24.8 or later */
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright";

const OUT = process.argv[2] || new URL("../../../assets/screens", import.meta.url).pathname;
const SERVER = process.env.NOD_SERVER || new URL("../../../target/debug/nod-server", import.meta.url).pathname;
const ADMIN = "screens-admin-token-long-enough", API = "http://localhost:18951", dir = mkdtempSync(join(tmpdir(), "nod-screens-")), MIN = 6e4;
mkdirSync(OUT, { recursive: true });
const kids = [];
const run = (args, env = {}) => kids.push(spawn(args[0], args.slice(1), { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", "inherit"] }));
const up = async (url) => { for (let i = 0; i < 100; i++) { try { await fetch(url); return; } catch { await new Promise((r) => setTimeout(r, 100)); } } throw new Error(url); };
const api = async (method, path, body, token = ADMIN) => (await fetch(API + "/api/v1" + path, { method, headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: body && JSON.stringify(body) })).json();

const CHART = `<svg xmlns="http://www.w3.org/2000/svg" width="720" height="250" font-family="Inter,sans-serif" font-size="15"><rect width="720" height="250" fill="#eaf1f5"/>
<g stroke="#cfdbe3"><path d="M60 50H690M60 105H690M60 160H690"/></g><g fill="#566370"><text x="24" y="55">2%</text><text x="24" y="110">1%</text><text x="24" y="165">0%</text><text x="60" y="222">9:00</text><text x="350" y="222">9:15</text><text x="650" y="222">9:30</text></g>
<path d="M60 92L130 86L200 98L270 80L340 94L410 88L480 97L550 84L620 92L690 87" fill="none" stroke="#9fb3c1" stroke-width="4"/><path d="M60 140L130 146L200 138L270 150L340 144L410 152L480 147L550 153L620 149L690 154" fill="none" stroke="#155e86" stroke-width="5"/>
<text x="560" y="72" fill="#566370">version 41</text><text x="560" y="182" fill="#155e86" font-weight="600">version 42</text></svg>`;
const yesNo = [{ id: "approve", label: "Approve", kind: "approve" }, { id: "reject", label: "Reject", kind: "reject" }];

async function main() {
  run([SERVER], { NOD_ADMIN_TOKEN: ADMIN, NOD_BIND: "127.0.0.1:18951", NOD_DATA_DIR: dir, NOD_DATABASE_URL: `sqlite://${dir}/nod.sqlite`, NOD_PUBLIC_URL: "https://nod.example.net", RUST_LOG: "error" });
  await up(API + "/health");
  const db = new DatabaseSync(`${dir}/nod.sqlite`, { timeout: 4000 }), tokens = {};
  for (const [id, name, emoji, sender] of [["agents", "Agents", "🤖", "build-agent"], ["releases", "Releases", "🚀", "release-bot"], ["backups", "Backups", "💾", "nightly-backup"], ["home", "Home", "🏠", "greenhouse"], ["games", "Games", "🎮", "price-watch"]]) {
    await api("POST", "/admin/channels", { id, name, emoji });
    tokens[id] = (await api("POST", "/admin/issuer-tokens", { name: sender, channel_id: id })).token;
  }
  await api("PUT", "/admin/users/owner", { name: "Robin" });
  const browser = await chromium.launch();
  for (const [port, platform] of [[18952, "ios"], [18953, "macos"]]) {
    run([process.execPath, new URL("../dev/shell.mjs", import.meta.url).pathname, String(port), platform]);
    await up(`http://127.0.0.1:${port}`);
    const { code } = await api("POST", "/admin/users/owner/enrollment-codes", {});
    await fetch(`http://127.0.0.1:${port}/shell/pair`, { method: "POST", body: JSON.stringify({ server: API, code, name: platform === "ios" ? "Robin's iPhone" : "Studio Mac" }) });
  }
  // Cards happen over a day, not in one second.
  const at = (minutes) => new Date(Date.now() - minutes * MIN).toISOString();
  async function card(channel, minutes, body, answer) {
    const made = await api("POST", "/requests", body, tokens[channel]), id = made.request_id;
    if (answer) await fetch("http://127.0.0.1:18953/shell/answer", { method: "POST", body: JSON.stringify({ id, card: made.request.card, option: answer }) });
    db.prepare("UPDATE requests SET created_at = ?, card = json_set(card, '$.created_at', ?) WHERE id = ?").run(at(minutes), at(minutes), id);
    if (answer) db.prepare("UPDATE requests SET resolved_at = ?, updated_at = ?, decision_json = json_set(decision_json, '$.resolved_at', ?) WHERE id = ?").run(at(minutes - 2), at(minutes - 2), at(minutes - 2), id);
    return id;
  }
  await card("releases", 1500, { title: "Ship version 41 to everyone?", options: yesNo }, "approve");
  await card("home", 1300, { title: "The tomatoes are dry. Water them?", options: [{ id: "now", label: "Now", kind: "custom" }, { id: "hour", label: "In an hour", kind: "custom" }] }, "hour");
  await card("agents", 420, { title: "Delete the old staging volume", options: yesNo }, "reject");
  await card("agents", 260, { title: "Restart the build runner", options: yesNo }, "approve");
  await card("home", 215, { title: "Front door battery is at 10%" }, "dismiss");
  await card("games", 170, { title: "Harbor Lights is $14.99, down from $29.99", body_markdown: "50% off until January 4." });
  await card("backups", 64, { title: "Last night's backup stopped early", body_markdown: "Yesterday's copy is still good. To see why:\n\n```\njournalctl -u nightly-backup -n 20\n```" });
  await card("agents", 21, { title: "Which export should I keep?", body_markdown: "Both finished. Keeping one frees 18 GB.", options: [
    { id: "new", label: "Tonight's export", kind: "custom", style: "recommended", description: "Newest. All 42 files checked." }, { id: "old", label: "Last week's export", kind: "custom", description: "Older, but you already tested it." },
    { id: "both", label: "Keep both", kind: "custom", description: "Nothing is deleted." }, { id: "other", label: "Something else", kind: "custom", requires_text: true }] });
  const ship = await card("releases", 4, { title: "Ship version 42 to everyone?", expires_at: new Date(Date.now() + 56.5 * MIN).toISOString(),
    body_markdown: "The canary has run for **30 minutes** with fewer errors than version 41. See [the changes](https://example.com/diff/42).\n\n![Errors per request, version 41 and 42](https://nod.example.ts.net/errors.png)\n\n### If you approve\n```\ndeploy --version 42 --to all\n```\n\n| | Now | After |\n| --- | --- | --- |\n| Servers on 42 | 1 | 12 |\n| Going back takes | | 2 minutes |\n\n- [x] Tests passed\n- [x] Database is backed up",
    fields: [{ label: "Service", value: "api-gateway" }, { label: "Asked by", value: "release-bot" }],
    options: [...yesNo, { id: "half", label: "Approve half the servers first", kind: "approve", style: "recommended", description: "The rest follow in an hour if errors stay low." }, { id: "note", label: "Approve with a condition", kind: "approve_with_text" }, { id: "tonight", label: "Ask me tonight", kind: "custom" }] });
  // Say that Apple took each alert a second later: there is no real phone here.
  await new Promise((r) => setTimeout(r, 500));
  db.exec("UPDATE push_deliveries SET status = 'accepted', attempts = 1, error = NULL, updated_at = (SELECT strftime('%Y-%m-%dT%H:%M:%fZ', created_at, '+1 second') FROM requests WHERE id = request_id)");
  await api("POST", "/requests", { title: "Bathroom fan left on", expires_at: "2026-01-01T00:00:00Z" }, tokens.home); // refused: already over

  async function open(port, viewport, dark) {
    const page = await browser.newPage({ viewport, deviceScaleFactor: 2, colorScheme: dark ? "dark" : "light", locale: "en-US", timezoneId: "America/New_York" });
    await page.route("https://nod.example.ts.net/**", (route) => route.fulfill({ contentType: "image/svg+xml", body: CHART }));
    await page.goto(`http://127.0.0.1:${port}`); await page.getByText("Ship version 42").first().waitFor();
    return page;
  }
  const url = (png) => "data:image/png;base64," + png.toString("base64");
  const phone = (png, width) => `<div class="phone" style="width:${width}px"><img src="${url(png)}"><b></b></div>`;
  const mac = (png, width, title) => `<div class="mac" style="width:${width}px"><div class="bar"><i></i><i></i><i></i><span>${title}</span></div><img src="${url(png)}"></div>`;
  async function compose(name, dark, size, body) {
    const page = await browser.newPage({ viewport: size, deviceScaleFactor: 1.5 });
    await page.setContent(`<style>*{box-sizing:border-box}body{margin:0;width:${size.width}px;height:${size.height}px;position:relative;font:500 13px Inter,sans-serif}img{display:block;width:100%}
      .mac{border-radius:12px;overflow:hidden;background:${dark ? "#2a3037" : "#e9edf0"};box-shadow:0 0 0 1px ${dark ? "#454e57" : "#c9d1d7"},0 18px 44px rgba(10,20,30,.28)} .bar{height:30px;display:flex;align-items:center;gap:8px;padding:0 13px;position:relative;color:${dark ? "#a3aeb8" : "#566370"}} .bar span{position:absolute;inset:0;display:grid;place-items:center} .bar i{width:12px;height:12px;border-radius:50%;background:#ff5f57} .bar i+i{background:#febc2e} .bar i+i+i{background:#28c840}
      .phone{padding:9px;border-radius:52px;background:#0c0f12;box-shadow:0 0 0 1.5px #59636c,0 18px 44px rgba(10,20,30,.36);position:relative} .phone img{border-radius:43px} .phone b{position:absolute;top:19px;left:50%;width:86px;height:25px;margin-left:-43px;border-radius:14px;background:#0c0f12} .abs{position:absolute}</style>${body}`);
    await page.screenshot({ path: `${OUT}/${name}-${dark ? "dark" : "light"}.png`, omitBackground: true }); await page.close();
  }
  // The space a real iPhone keeps for its status bar and home indicator.
  const notch = "header{padding-top:58px!important} footer{padding-bottom:30px!important} .over{top:114px!important}";
  for (const dark of [false, true]) {
    const desk = await open(18953, { width: 1080, height: 690 }, dark);
    await desk.locator(".row", { hasText: "Ship version 42" }).click(); await desk.waitForTimeout(400);
    const window = await desk.screenshot();
    const hand = await open(18952, { width: 393, height: 852 }, dark); await hand.addStyleTag({ content: notch }).catch(() => {});
    await hand.evaluate((css) => { const s = new CSSStyleSheet(); s.replaceSync(css); document.adoptedStyleSheets = [s]; }, notch);
    const list = await hand.screenshot();
    await compose("hero", dark, { width: 1330, height: 800 }, `<div class="abs" style="left:20px;top:16px">${mac(window, 1080, "Nod")}</div><div class="abs" style="right:20px;bottom:24px">${phone(list, 268)}</div>`);

    await hand.getByText("Ship version 42").click(); await hand.waitForTimeout(400); const top = await hand.screenshot();
    await hand.locator(".card .scroll").evaluate((el) => (el.scrollTop = el.scrollHeight)); await hand.waitForTimeout(300); const end = await hand.screenshot();
    await hand.getByRole("button", { name: "Back" }).click(); await hand.getByText("Which export").click(); await hand.mouse.move(200, 840); await hand.waitForTimeout(300); const ask = await hand.screenshot();
    await compose("cards", dark, { width: 1240, height: 860 }, [top, end, ask].map((png, n) => `<div class="abs" style="left:${28 + n * 408}px;top:14px">${phone(png, 368)}</div>`).join(""));

    const admin = await browser.newPage({ viewport: { width: 1200, height: 700 }, deviceScaleFactor: 2, colorScheme: dark ? "dark" : "light", locale: "en-US", timezoneId: "America/New_York" });
    await admin.goto(API + "/admin"); await admin.locator("input").first().fill(ADMIN); await admin.keyboard.press("Enter");
    await admin.getByRole("button", { name: "Not now" }).click({ timeout: 3000 }).catch(() => {});
    await admin.getByText("Restart the build runner").first().click(); await admin.waitForTimeout(400);
    await compose("admin", dark, { width: 1240, height: 770 }, `<div class="abs" style="left:20px;top:14px">${mac(await admin.screenshot(), 1200, "Nod admin")}</div>`);
    for (const page of [desk, hand, admin]) await page.close();
  }
  await browser.close();
}
await main().finally(() => kids.forEach((kid) => kid.kill()));
