/* A stand-in for the Swift shell, to work on the interface without Apple hardware: the same calls and
   events, with software keys and no Face ID. For development only.

     node dev/shell.mjs [PORT] [ios|macos] */
import { createHash, generateKeyPairSync, randomUUID, sign } from "node:crypto";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname } from "node:path";

const port = Number(process.argv[2] || 8780), platform = process.argv[3] || "ios";
const web = new URL("../web/", import.meta.url);
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".png": "image/png" };
const LABEL = Buffer.from("nod-composite-p256-mldsa65-v1");
const pages = new Set();
let scanned = null, pair = null, saved = null, socket = null, badge = 0, login = false, copied = "", opened = "", asked = [], deny = false;

const emit = (name, value) => pages.forEach((page) => page.write(`data: ${JSON.stringify([name, value ?? null])}\n\n`));
const sha256 = (text) => createHash("sha256").update(text).digest("hex");

async function server(method, path, body, base = pair.server) {
  let reply;
  try {
    reply = await fetch(base + path, { method, headers: { "Content-Type": "application/json", "Nod-Request-Contract": "single-value-v1", ...(pair && { Authorization: `Bearer ${pair.token}` }) }, body: body == null ? undefined : JSON.stringify(body) });
  } catch { throw new Error("Can't reach the server."); }
  const text = await reply.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* not every error is JSON */ }
  return { status: reply.status, body: json };
}
function connect() {
  socket = new WebSocket(pair.server.replace(/^http/, "ws") + "/api/v1/sync", { headers: { Authorization: `Bearer ${pair.token}` } });
  socket.onmessage = () => emit("changed");
  socket.onopen = () => emit("online", true);
  socket.onclose = () => { emit("online", false); if (pair) setTimeout(connect, 2000); };
  socket.onerror = () => {};
}
function signature(payload, key) {
  const der = sign("sha256", Buffer.concat([LABEL, Buffer.from([0]), payload]), key.p256.privateKey);
  const pq = sign(null, payload, { key: key.mldsa.privateKey, context: LABEL });
  return Buffer.concat([Buffer.from([1, der.length >> 8, der.length & 255]), der, pq]).toString("base64url");
}

const calls = {
  start: () => ({ platform, version: "dev", deviceName: platform === "ios" ? "Robin's iPhone" : "Studio Mac", alerts: "on", ...(platform === "macos" && { login }), saved, paired: pair && { server: pair.server } }),
  async pair({ server: base, code, name }) {
    base = (/^https?:/.test(base) ? base : "https://" + base).replace(/\/+$/, "");
    const key = { id: randomUUID(), p256: generateKeyPairSync("ec", { namedCurve: "P-256" }), mldsa: generateKeyPairSync("ml-dsa-65") };
    const public_key = Buffer.concat([Buffer.from([1]), key.p256.publicKey.export({ format: "der", type: "spki" }).subarray(-65), key.mldsa.publicKey.export({ format: "raw-public" })]).toString("base64url");
    const reply = await server("POST", "/api/v1/enroll", { code: code.toUpperCase(), device_name: name, platform, signing_key: { key_id: key.id, algorithm: "p256_mldsa65_v1", public_key } }, base);
    if (reply.status !== 200) throw new Error(reply.body?.message || `The server answered ${reply.status}.`);
    pair = { server: base, token: reply.body.token, user: reply.body.user_id, device: reply.body.device_id, key };
    connect();
    return { paired: { server: base } };
  },
  unpair() { pair = null; saved = null; socket?.close(); },
  api: ({ method, path, body }) => server(method, path, body),
  async answer({ id, card, option, text }) {
    const body = { text };
    const chosen = card && JSON.parse(card).options.find((o) => o.id === option);
    if (chosen && /^(approve|reject)/.test(chosen.kind)) {
      asked.push(JSON.parse(card).title);
      if (deny) return { cancelled: true };
      const nonce = randomUUID(), signed_at = new Date().toISOString(), request_digest = sha256("nod-card-v1\n" + card);
      const payload = Buffer.from(["nod-decision-v1", `request_id:${id}`, `request_digest:${request_digest}`, `option_id:${option}`, `option_kind:${chosen.kind}`, `user_id:${pair.user}`, `device_id:${pair.device}`, `key_id:${pair.key.id}`, `nonce:${nonce}`, `signed_at:${signed_at}`, `text_sha256:${sha256((text || "").trim())}`, ""].join("\n"));
      body.signature = { key_id: pair.key.id, algorithm: "p256_mldsa65_v1", nonce, signed_at, request_digest, signature: signature(payload, pair.key) };
    }
    return server("POST", `/api/v1/requests/${id}/options/${encodeURIComponent(option)}`, body);
  },
  scan: () => scanned,
  save: ({ text }) => { saved = text; }, badge: ({ count }) => { badge = count; }, copy: ({ text }) => { copied = text; }, login: ({ on }) => (login = on ?? login), open: ({ url }) => { opened = url; }, alerts() {},
};
const BRIDGE = `window.nod = { async call(name, args) { const r = await fetch("/shell/" + name, { method: "POST", body: JSON.stringify(args ?? {}) }); const v = await r.json(); if (v.error) throw new Error(v.error); return v.value; } };
new EventSource("/events").onmessage = (e) => { const [name, value] = JSON.parse(e.data); window.nodEvent?.(name, value); };`;

createServer(async (req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  if (path === "/events") { res.writeHead(200, { "Content-Type": "text/event-stream" }); pages.add(res); req.on("close", () => pages.delete(res)); return; }
  if (path === "/bridge.js") return res.writeHead(200, { "Content-Type": "text/javascript" }).end(BRIDGE);
  if (path === "/test") { // what the tests look at, and the switches they flip
    const q = new URL(req.url, "http://x").searchParams;
    if (q.has("deny")) deny = q.get("deny") === "1";
    if (q.has("emit")) emit(q.get("emit"), JSON.parse(q.get("value") || "null"));
    if (q.has("scan")) scanned = JSON.parse(q.get("scan"));
    if (q.has("drop")) socket.close();
    return res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify({ badge, login, copied, opened, asked }));
  }
  if (path.startsWith("/shell/")) {
    let text = "";
    for await (const chunk of req) text += chunk;
    let out;
    try { out = { value: (await calls[path.slice(7)](JSON.parse(text))) ?? null }; } catch (error) { out = { error: error.message }; }
    return res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(out));
  }
  try {
    const file = path === "/" ? "index.html" : path.slice(1);
    let body = await readFile(new URL(file, web));
    if (file === "index.html") body = String(body).replace('<script src="markdown.js">', '<script src="bridge.js"></script>\n<script src="markdown.js">');
    res.writeHead(200, { "Content-Type": TYPES[extname(file)] || "application/octet-stream" }).end(body);
  } catch { res.writeHead(404).end(); }
}).listen(port, "127.0.0.1", () => console.log(`Nod on http://127.0.0.1:${port} (${platform})`));
