"use strict";
/* The Nod app, the same on every device. The shell around it holds the token and the keys: this
   page asks it for data and hands it answers, and what it shows is the text that gets signed.
   Shell calls are listed in ../README.md. */

const MIN = 6e4, HOUR = 60 * MIN, DAY = 24 * HOUR;
const icon = (paths) => () => { const t = document.createElement("template"); t.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`; return t.content.firstChild; };
const ICON = {
  search: icon('<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.6-4.6"/>'),
  settings: icon('<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>'),
  scan: icon('<path d="M4 8V5a1 1 0 011-1h3M16 4h3a1 1 0 011 1v3M20 16v3a1 1 0 01-1 1h-3M8 20H5a1 1 0 01-1-1v-3"/><path d="M8.500 8.500h2.500v2.500H8.500zM13 13h2.500v2.500H13zM15.500 8.500h0M8.500 15.500h0"/>'),
  all: icon('<path d="M5 5h14v5H5zM5 14h14v5H5z"/>'),
  down: icon('<path d="M7 10l5 5 5-5"/>'),
  back: icon('<path d="M15 5l-7 7 7 7"/>'),
  tick: icon('<path d="M5 12.500l4.500 4.500L19 7.500"/>'),
  odd: icon('<path d="M12 4l9 16H3zM12 10v4.500M12 17.300v.1"/>'),
  face: icon('<path d="M4 8V6a2 2 0 012-2h2M16 4h2a2 2 0 012 2v2M20 16v2a2 2 0 01-2 2h-2M8 20H6a2 2 0 01-2-2v-2M9 9v1.500M15 9v1.500M12 9v4h-1M9 15.500c1.800 1.500 4.200 1.500 6 0"/>'),
  touch: icon('<path d="M6 10a6 6 0 0112 0v3M9 10.500a3 3 0 016 0V14c0 2-.4 3.500-1 5M12 10.500V14c0 2.500-.6 4.500-1.600 6M6 13.500c0 1.800-.3 3-.9 4.200M18 16.500c0 .8-.1 1.500-.3 2.200"/>'),
};

let shell = {};                                        // what the shell said at start
let data = { cards: [], channels: [], device: null, at: null };
let page = "list", open = null, only = null;           // which screen, which card, which channel
let picking = false;                                   // the channel list is open over the cards
let past = false;                                      // Handled is unfolded; it starts folded each time
let older = { of: null, cards: [], next: null };       // handled cards past the first page, for the channel in `of`
let find = null, found = [];                           // search text and what the server found
let link = null, trouble = "", offline = false, offlineTimer = null;
const draft = {};                                      // card id -> { option, text }: a half-written answer, or with no option a note for any of them
const busy = new Set(), pictures = new Set();
let unread = null;                                     // a card opened from its alert before it was loaded
let whys = null;                                       // the card whose warning is unfolded
let armed = null;                                      // a destructive answer waiting for its second tap

/* ---------- words ---------- */
const clock = (t) => new Date(t).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }).replace(/\s?[AP]M/, (m) => " " + m.trim().toLowerCase());
function when(t) {
  const age = Date.now() - new Date(t), today = new Date().toDateString();
  if (age < MIN) return "now";
  if (age < HOUR) return Math.floor(age / MIN) + " min ago";
  if (new Date(t).toDateString() === today) return clock(t);
  if (new Date(t).toDateString() === new Date(Date.now() - DAY).toDateString()) return "Yesterday";
  return new Date(t).toLocaleDateString([], age < 6 * DAY ? { weekday: "long" } : { month: "short", day: "numeric" });
}
function left(t) {
  const rest = new Date(t) - Date.now();
  if (rest < HOUR) return Math.max(1, Math.ceil(rest / MIN)) + " min left";
  return rest < DAY ? Math.floor(rest / HOUR) + " h left" : "until " + new Date(t).toLocaleDateString([], { month: "short", day: "numeric" });
}
const channelName = (id) => data.channels.find((c) => c.id === id)?.name || id;
const emoji = (id, named) => h("span", { class: "em", ...(named ? { "aria-hidden": "true" } : { role: "img", "aria-label": channelName(id) }) }, data.channels.find((c) => c.id === id)?.emoji || "🔔");
const host = () => { try { return new URL(shell.paired.server).host; } catch { return ""; } };

/* ---------- cards ---------- */
/* Show the signed text itself. Only cards answered before it existed fall back to the plain fields. */
const EMPTY = { title: "", summary: "", body_markdown: "", fields: [], links: [], options: [], notification: {} };
/* The card with whatever it leaves out empty, or null if a part is of the wrong kind. */
function whole(text) {
  if (!text || typeof text !== "object") return null;
  const c = { ...EMPTY, ...Object.fromEntries(Object.entries(text).filter(([, value]) => value !== null)) };
  const words = (all, ...names) => Array.isArray(all) && all.every((one) => one && names.every((name) => typeof one[name] === "string")), maybe = (...all) => all.every((s) => s == null || typeof s === "string");
  return [c.title, c.summary, c.body_markdown].every((s) => typeof s === "string") && words(c.fields, "label", "value") && words(c.links, "label", "url") && words(c.options, "id", "label", "kind")
    && maybe(c.image_url, c.notification.title, c.notification.body, ...c.options.flatMap((o) => [o.description, o.text_placeholder])) ? c : null;
}
function read(request) {
  let text = null;
  try { text = whole(request.card ? JSON.parse(request.card) : request); } catch { /* not a card */ }
  if (!text) return { ...EMPTY, id: request.id, channel_id: request.channel_id, created_at: request.created_at, status: request.status, decision: request.decision, title: "A card Nod can't read", broken: "Nod can't read it." };
  const late = request.status === "pending" && text.expires_at && new Date(text.expires_at) <= Date.now();
  return { ...text, id: request.id, card: request.card, status: late ? "expired" : request.status, decision: request.decision, broken: request.card && text.id !== request.id && "It doesn't match what the server says it is." };
}
const paged = () => (older.of === (only || "") ? older : { cards: [], next: data.next });
const loaded = () => { const first = new Set(data.cards.map((r) => r.id)); return [...data.cards, ...paged().cards.filter((r) => !first.has(r.id))]; };
const cards = () => { const known = new Map([...found, ...loaded()].map((r) => [r.id, r])); return [...known.values()].map(read); };
const shown = () => (find ? found : loaded()).map(read).filter((c) => !only || c.channel_id === only);
/* What the list has on screen, top to bottom. A search looks through handled cards too. */
const listed = () => { const s = shown(); return [...s.filter(asks), ...s.filter(alerts), ...(past || find ? s.filter((c) => !waiting(c)) : [])]; };
const waiting = (c) => c.status === "pending";
const asks = (c) => waiting(c) && (c.options.length > 0 || c.answer_field || c.broken); // a broken one is no alert, which opening it would clear
const alerts = (c) => waiting(c) && !asks(c);
const grants = (o) => o.kind === "approve" || o.kind === "approve_with_text";
const refuses = (o) => o.kind === "reject" || o.kind === "reject_with_text";
const signs = (o) => grants(o) || refuses(o);           // asks for Face ID, Touch ID or the password
function outcome(c) {
  if (c.status === "expired") return ["Expired", ""];
  if (c.status === "cancelled") return ["Withdrawn", ""];
  const d = c.decision;
  if (!d) return ["Answered", ""];
  if (d.option_id === "dismiss") return ["Cleared", ""];
  if (grants({ kind: d.option_kind })) return ["Approved", "good"];
  return refuses({ kind: d.option_kind }) ? ["Rejected", "bad"] : [d.option_label, ""];
}
const next = () => { const s = shown(); return s.find((c) => asks(c) && c.id !== open) || s.find((c) => alerts(c) && c.id !== open); };

/* What doesn't add up on a card. The text never changes, so once is enough. */
const checked = new Map();
const WHO = { nod: "Nod found something that doesn't add up", sender: "The sender says something doesn't add up", broken: "Nod won't answer this card", failed: "Nod couldn't check this card" };
function odd(c) {
  if (c.broken) return [{ by: "broken", says: c.broken, more: "Ask whoever sent it to send it again." }];
  const text = c.card || JSON.stringify(c);
  if (!checked.has(text)) {
    let found;
    try { found = Check.card(c); } catch { found = [{ by: "failed", says: "Something in its text stopped the check, so read it with care.", more: "Nod looks for misleading links, addresses and hidden text. Here it couldn't." }]; }
    checked.set(text, found);
  }
  return checked.get(text);
}

/* ---------- talking to the shell ---------- */
async function api(method, path, body) {
  const reply = await nod.call("api", { method, path, body });
  if (reply.status === 401) { trouble = "This device was removed from the server. Pair it again."; shell.paired = null; page = "pair"; draw(); }
  if (reply.status >= 400) throw new Error(reply.body?.message || `The server answered ${reply.status}.`);
  return reply.body;
}
let loading = null, again = false;
function load() {
  if (!shell.paired) return;
  if (loading) { again = true; return loading; }
  loading = (async () => {
    try {
      const [list, me, all] = await Promise.all(["requests?limit=60", "users/me", "channels"].map((path) => api("GET", "/api/v1/" + path)));
      const done = list.requests.filter((r) => r.status !== "pending"), end = done.at(-1)?.created_at || "";
      // A new card pushes the oldest off the first page, so keep it with the older ones.
      if (older.of !== null) older.cards = [...older.cards, ...data.cards.filter((r) => r.status !== "pending" && r.created_at <= end && !older.cards.some((o) => o.id === r.id))].sort((a, b) => (a.created_at < b.created_at ? 1 : -1));
      data = { cards: list.requests, next: list.next_cursor || null, channels: all.channels, device: me.current_device, at: Date.now() };
      online(true);
      nod.call("save", { text: JSON.stringify(data) });
      if (!again) count(); // counting removes the alerts of cards not in the list, and a newer card may be missing from it
    } catch (error) { if (shell.paired) online(false, error); }
    loading = null;
    draw();
    if (unread) { const id = unread; unread = null; if (open === id && cards().some((c) => c.id === id)) show(id); }
    if (again) { again = false; load(); }
  })();
  return loading;
}
async function more() {
  const of = only || "";
  if (older.of !== of) older = { of, cards: [], next: data.next };
  const { next } = older;
  try {
    const list = await api("GET", `/api/v1/requests?limit=60&before=${encodeURIComponent(next)}${of && `&channel_id=${encodeURIComponent(of)}`}`);
    if (older.of !== of || older.next !== next) return; // on to another channel, or a second tap got here first
    older = { of, cards: [...older.cards, ...list.requests], next: list.next_cursor || null };
  } catch (error) { say(error.message); }
  draw();
}
const count = () => { const ids = data.cards.map(read).filter(waiting).map((c) => c.id); nod.call("badge", { count: ids.length, body: ids }); };
/* Opening the app always starts with a reconnect, so it is worth a word only when it lasts. */
function online(yes) {
  if (yes) { clearTimeout(offlineTimer); offlineTimer = null; if (offline) { offline = false; draw(); } }
  else if (!offlineTimer && !offline) offlineTimer = setTimeout(() => { offline = true; offlineTimer = null; draw(); load(); }, 8000);
}
async function answer(card, option, text, keep = false) {
  if (busy.has(card.id)) return;
  busy.add(card.id); draw();
  try {
    const reply = await nod.call("answer", { id: card.id, card: card.card || null, option: option.id, text: text || null });
    if (reply.cancelled) return;
    if (reply.status >= 400) { say(reply.body?.message ? sentence(reply.body.message) : `The server answered ${reply.status}.`); load(); return; }
    delete draft[card.id];
    replace(reply.body.request);
    if (!keep && wide() && open === card.id) open = null;
    load();
  } catch (error) { say(error.message); }
  finally { busy.delete(card.id); armed = null; draw(); }
}
const sentence = (s) => { s = s.replace(/^(bad request|conflict): /i, ""); return s[0].toUpperCase() + s.slice(1) + (/[.!?]$/.test(s) ? "" : "."); };
function replace(request) {
  for (const list of [data.cards, older.cards, found]) { const at = list.findIndex((r) => r.id === request.id); if (at >= 0) list[at] = request; }
}
let sayTimer;
function say(text) { const box = document.getElementById("say"); box.textContent = text; box.className = "on"; clearTimeout(sayTimer); sayTimer = setTimeout(() => (box.className = ""), 5000); }

let findTimer;
function search(text) {
  find = text; clearTimeout(findTimer);
  const needle = text.trim().toLowerCase();
  found = data.cards.filter((r) => (r.title + " " + r.body_markdown).toLowerCase().includes(needle));
  if (needle) findTimer = setTimeout(async () => {
    try { const list = await api("GET", `/api/v1/requests?limit=60&include_cleared=true&search=${encodeURIComponent(text.trim())}`); if (find === text) { found = list.requests; draw(); } }
    catch (error) { say(error.message); }
  }, 250);
  draw();
}

/* ---------- parts ---------- */
const btn = (label, onclick, cls = "btn", props = {}) => h("button", { type: "button", class: cls, onclick, ...props }, label);
const act = (label, onclick) => btn(label, onclick, "act");
const iconBtn = (name, label, onclick) => btn(ICON[name](), onclick, "ic", { "aria-label": label });
const key = () => (shell.platform === "ios" ? ICON.face : ICON.touch)();
const section = (title, side) => h("div", { class: "sec" }, h("h2", {}, title), side);
const flag = (c) => odd(c).length > 0 && h("span", { class: "flag" }, ICON.odd(), odd(c)[0].by === "failed" ? "Not checked" : "Doesn't add up");
const facts = (c, named) => h("span", { class: "meta" }, named ? [emoji(c.channel_id, true), `${channelName(c.channel_id)} · ${when(c.created_at)}`] : when(c.created_at), waiting(c) && c.expires_at && h("span", { class: "due" }, left(c.expires_at)));
/* An alert asks for nothing, so opening it is enough: it clears here and on every other device. */
function show(id) {
  open = id; page = "card"; armed = null; draw();
  const c = cards().find((x) => x.id === id);
  if (!c) unread = id; else if (alerts(c)) answer(c, { id: "dismiss" }, null, true);
}

/* The channels, one to a line however many there are: the Mac's sidebar, and what a phone opens from the title. */
function channelList() {
  const due = (id) => data.cards.map(read).filter((c) => waiting(c) && (!id || c.channel_id === id)).length;
  return [{ id: null, name: "All cards" }, ...data.channels.filter((c) => c.subscribed)].map((c) =>
    btn([c.id ? emoji(c.id, true) : h("span", { class: "em" }, ICON.all()), h("span", {}, c.name), due(c.id) > 0 && h("i", {}, due(c.id))], () => {
      only = c.id; picking = false;
      if (wide() && page !== "settings") { open = listed()[0]?.id || null; page = "card"; }
      draw();
    }, "channel", { "aria-current": only === c.id && page !== "settings" ? "true" : null }));
}
function railPane() {
  return h("nav", { class: "pane rail", "aria-label": "Channels" }, h("div", { class: "scroll", "data-scroll": "rail" }, channelList()),
    btn([h("span", { class: "em" }, ICON.settings()), h("span", {}, "Settings")], openSettings, "channel", { "aria-current": page === "settings" ? "true" : null }));
}
function listPane() {
  const all = shown(), a = all.filter(asks), b = all.filter(alerts), done = all.filter((c) => !waiting(c));
  const tint = (c) => (odd(c).length ? " red" : ""), mark = (c) => (wide() && page === "card" && open === c.id ? "true" : null);
  return h("section", { class: "pane list" },
    h("header", {}, rail() ? h("h1", {}, only ? channelName(only) : "All cards")
      : h("h1", {}, btn([only && emoji(only, true), h("span", {}, only ? channelName(only) : "All cards"), ICON.down()], () => { picking = !picking; draw(); }, "title", { "aria-expanded": String(picking), "aria-label": `${only ? channelName(only) : "All cards"}, choose a channel` })), iconBtn("search", "Search", () => { find === null ? search("") : (find = null, found = []); draw(); document.querySelector("[data-key=find]")?.focus(); }), !rail() && iconBtn("settings", "Settings", openSettings)),
    picking && !rail() && h("div", { class: "over", onclick: (e) => { if (e.target === e.currentTarget) { picking = false; draw(); } } }, h("nav", { class: "menu", "aria-label": "Channels" }, channelList())),
    h("div", { class: "scroll", "data-scroll": "list" },
      offline && h("p", { class: "note" }, data.at ? `Offline. Last updated ${clock(data.at)}.` : "Can't reach the server."),
      shell.alerts === "off" && h("p", { class: "note" }, "Alerts are off for Nod. ", act("Turn on", () => nod.call("alerts"))),
      find !== null && h("div", { class: "say" }, h("input", { type: "search", placeholder: "Search all cards", "aria-label": "Search all cards", value: find, "data-key": "find", oninput: (e) => search(e.target.value) }), act("Done", () => { find = null; found = []; draw(); })),
      a.length > 0 && [section("Needs an answer"), a.map((c) => btn([emoji(c.channel_id), h("span", { class: "open" }, h("b", {}, c.title), flag(c), facts(c))], () => show(c.id), "row ask" + tint(c), { "aria-current": mark(c) }))],
      b.length > 0 && [section("Alerts", b.length > 1 && act("Clear all", () => b.forEach((c) => answer(c, { id: "dismiss" })))), b.map((c) => h("div", { class: "row alert" + tint(c), "aria-current": mark(c) },
        btn([emoji(c.channel_id), h("span", { class: "open" }, h("b", {}, c.title), flag(c), facts(c))], () => show(c.id), "open lead"), btn(ICON.tick(), () => answer(c, { id: "dismiss" }), "tick", { "aria-label": `Clear ${c.title}`, disabled: busy.has(c.id) })))],
      !a.length && !b.length && h("p", { class: "empty" }, find ? (done.length ? "" : "No cards match.") : data.at ? "Nothing needs you." : "Loading…"),
      (done.length > 0 || !find && paged().next) && [find ? section("Handled") : h("div", { class: "sec" }, h("h2", {}, btn(["Handled", ICON.down()], () => { past = !past; draw(); }, "fold", { "aria-expanded": String(past) }))), (past || find) && done.map((c) => { const [word, tint] = outcome(c); return btn([emoji(c.channel_id), h("b", {}, c.title), h("span", { class: "out " + tint }, word)], () => show(c.id), "row done", { "aria-current": mark(c) }); }), past && !find && paged().next && btn("Show older", more, "act older", { "data-key": "older" })]));
}

const near = (url) => { const at = new URL(url).hostname; return at === host().split(":")[0] || at.endsWith(".ts.net"); };
const ui = {
  open: (url) => nod.call("open", { url }).catch((error) => say(error.message)),
  /* Your own machines' pictures just show. Loading any other tells that site you looked. */
  image(url, alt) {
    if (!url?.startsWith("https:")) return null;
    const words = alt && h("span", { class: "note" }, alt);
    if (!near(url) && !pictures.has(url)) return [btn(`Load picture from ${new URL(url).hostname}`, () => { pictures.add(url); draw(); }, "act picture"), words];
    return [h("img", { src: url, alt: alt || "", loading: "lazy", onclick: () => ui.open(url), onerror: (e) => e.target.replaceWith(h("span", { class: "note" }, `The picture from ${new URL(url).hostname} didn't load.`)) }), words];
  },
  code(text) {
    const copy = act("Copy", async () => { await nod.call("copy", { text }); copy.textContent = "Copied"; });
    return h("div", { class: "code" }, h("pre", {}, h("code", {}, text)), copy);
  },
};

/* Stays in view above the card, as the answer does below it. It is outside the sender's text, and says whose finding it is. */
function warning(c) {
  const all = odd(c), who = (f) => WHO[f.by], unfolded = whys === c.id, most = unfolded ? 20 : 1;
  if (!all.length) return null;
  return h("section", { class: "odd", "aria-label": "Warning" },
    btn([ICON.odd(), h("span", { id: "odd" }, h("b", {}, who(all[0])), " ", h("span", {}, all[0].says)), ICON.down()], () => { whys = unfolded ? null : c.id; draw(); }, "why", { "aria-expanded": String(unfolded) }),
    unfolded && all.slice(0, most).map((f, n) => h("div", { class: "more-why" }, n > 0 && [h("b", {}, who(f)), h("p", {}, f.says)], h("p", {}, f.more))),
    all.length > most && h("p", { class: "more-why" }, `And ${all.length - most} more.`));
}
function cardPane() {
  const c = cards().find((x) => x.id === open);
  const back = !wide() && iconBtn("back", "Back", () => { page = "list"; draw(); });
  if (!c) return h("section", { class: "pane card" }, h("header", {}, back), h("p", { class: "empty" }, open ? "This card is no longer here." : ""));
  const repeats = !c.body_markdown || c.body_markdown.split("\n")[0].trim().startsWith(c.summary);
  return h("section", { class: "pane card" + (odd(c).length ? " red" : "") },
    h("header", {}, back, facts(c, true)),
    warning(c),
    h("div", { class: "scroll", "data-scroll": c.id }, h("article", {},
      h("h1", {}, c.title),
      c.summary && !repeats && h("p", {}, c.summary),
      c.image_url && ui.image(Markdown.safe(c.image_url), ""),
      h("div", { class: "md" }, Markdown.render(c.body_markdown || c.summary || "", ui)),
      c.fields.length > 0 && h("dl", {}, c.fields.map((f) => h("div", {}, h("dt", {}, f.label), h("dd", {}, f.value)))),
      c.links.length > 0 && h("div", { class: "links" }, c.links.map((l) => btn([l.label, Markdown.goes(l.url)], () => ui.open(l.url), "btn", { title: l.url }))),
      rows(c), h("div", { class: "end" }))),
    footer(c));
}
/* A lone Approve and Reject sit at the bottom, under the thumb, and either can carry a note. Every other choice is a
   row with room for its description or a reply. */
function split(c) {
  const plain = (o) => !o.requires_text && !o.description;
  if (c.options.length === 1 && plain(c.options[0])) return { bar: c.options, rest: [] };
  // "With text" beside its plain twin is a choice of its own. Alone, it is the button, and the note is its text.
  const pick = (kind) => { const some = c.options.filter((o) => o.kind === kind && plain(o)); return some.length ? some : c.options.filter((o) => o.kind === kind + "_with_text" && !o.description); };
  const yes = pick("approve"), no = pick("reject");
  const bar = [...(no.length === 1 ? no : []), ...(yes.length === 1 ? yes : [])];
  return { bar, rest: c.options.filter((o) => !bar.includes(o)) };
}
const can = (c) => waiting(c) && !c.broken && !c.answer_field;
function choose(c, o) {
  if (o.destructive && !signs(o) && armed !== c.id + o.id) { armed = c.id + o.id; draw(); return; }
  const d = draft[c.id];
  answer(c, o, d && (!d.option || d.option === o.id) ? d.text.trim() : null);
}
/* The server refuses a label that doesn't say what gets signed. A button never relies on that. */
const says = (o) => grants(o) && !/^approve\b(?![^]*reject)/i.test(o.label) ? "Approve" : refuses(o) && !/^reject\b(?![^]*approv)/i.test(o.label) ? "Reject" : o.label;
const label = (c, o) => (armed === c.id + o.id ? `Tap again: ${says(o)}` : says(o));
function write(c, option) { draft[c.id] = draft[c.id] && draft[c.id].option === option ? undefined : { option, text: "" }; draw(); document.querySelector("[data-key=reply]")?.focus(); }
const reply = (c, hint, typed) => h("textarea", { rows: 2, placeholder: hint, "aria-label": hint, "data-key": "reply",
  oninput: (e) => { draft[c.id].text = e.target.value; e.target.style.height = "auto"; e.target.style.height = e.target.scrollHeight + "px"; typed?.(e.target); } }, draft[c.id].text);
function rows(c) {
  if (!can(c)) return null;
  const { rest } = split(c), d = draft[c.id];
  return rest.length > 0 && h("div", { class: "choices" }, rest.map((o) => {
    const writing = o.requires_text && d?.option === o.id;
    return h("div", { class: "choice" + (refuses(o) || o.destructive ? " no" : "") },
      btn([h("span", {}, h("b", {}, label(c, o)), o.style === "recommended" && h("i", {}, "Recommended"), o.description && h("small", {}, o.description)), signs(o) && key()],
        () => { if (!o.requires_text) return choose(c, o); write(c, o.id); },
        "pick", { disabled: busy.has(c.id), "aria-describedby": grants(o) && odd(c).length ? "odd" : null, "aria-expanded": o.requires_text ? String(!!writing) : null }),
      writing && h("div", { class: "say" }, reply(c, o.text_placeholder || "Type your answer", (box) => (box.nextSibling.disabled = !d.text.trim())),
        btn("Send", () => choose(c, o), "act", { disabled: !d.text.trim() || busy.has(c.id) })));
  }));
}
function footer(c) {
  if (!waiting(c)) {
    const [word, tint] = outcome(c), n = next(), said = c.decision?.option_label;
    return h("footer", {}, h("p", { class: "said " + tint }, tint && !/^(approve|reject)$/i.test(said) ? `${word}: ${said}` : word, c.decision?.text && h("q", {}, c.decision.text), c.decision && h("small", {}, clock(c.decision.resolved_at) + (new Date(c.decision.resolved_at).toDateString() === new Date().toDateString() ? "" : ", " + when(c.decision.resolved_at)))),
      n && btn(["Next: ", h("span", {}, n.title)], () => show(n.id), "btn wide"));
  }
  if (c.broken) return null;
  if (c.answer_field) return h("footer", {}, h("p", { class: "note" }, "This version of Nod can't answer this kind of card."));
  if (!c.options.length) return h("footer", {}, btn("Clear", () => answer(c, { id: "dismiss" }), "btn wide", { disabled: busy.has(c.id) }));
  const { bar, rest } = split(c), noting = draft[c.id] && !draft[c.id].option;
  return h("footer", { class: bar.length > 1 ? "two" : bar.length ? null : "bare" },
    btn(!rest.length ? "More of this card below" : bar.length ? `${rest.length} more ${rest.length > 1 ? "choices" : "choice"} below` : `See ${rest.length} choices`, () => { const at = document.querySelector(rest.length ? ".choices" : ".card .scroll"); rest.length ? at.scrollIntoView({ block: "end", behavior: "smooth" }) : at.scrollTo({ top: at.scrollHeight, behavior: "smooth" }); }, "act more", { hidden: true }),
    bar.some(signs) && h("div", { class: "say" }, noting ? [reply(c, "Sent with whichever you pick"), act("Remove", () => write(c, null))] : act("Add a note", () => write(c, null))),
    bar.map((o) =>
    btn([signs(o) && key(), label(c, o)], () => choose(c, o), "btn wide" + (grants(o) ? " main" : refuses(o) || o.destructive ? " no" : ""), { disabled: busy.has(c.id), "aria-describedby": grants(o) && odd(c).length ? "odd" : null })));
}

function openSettings() {
  page = "settings"; picking = false; draw();
  // System Settings can change this one too.
  if (shell.login !== undefined) nod.call("login").then((now) => { if (now !== shell.login) { shell.login = now; draw(); } }).catch(() => {});
}
function settingsPane() {
  const p = data.device?.notification_preferences || { hide_content: false, muted_channels: [], snoozed_until: null };
  const set = async (change) => {
    const before = data.device.notification_preferences;
    data.device.notification_preferences = { ...p, ...change }; draw();
    try { await api("PUT", "/api/v1/devices/me/notification-preferences", data.device.notification_preferences); }
    catch (error) { data.device.notification_preferences = before; say(error.message); draw(); }
  };
  const follow = async (c, was, to) => {
    const others = p.muted_channels.filter((id) => id !== c.id);
    if ((was === "off") !== (to === "off")) {
      try { await api("PUT", `/api/v1/devices/me/subscriptions/${c.id}`, { subscribed: to !== "off" }); c.subscribed = to !== "off"; older = { of: null, cards: [], next: null }; if (only === c.id) only = null; }
      catch (error) { say(error.message); return draw(); }
    }
    await set({ muted_channels: to === "quiet" ? [...others, c.id] : others });
    load();
  };
  const paused = p.snoozed_until && new Date(p.snoozed_until) > Date.now();
  const morning = () => { const t = new Date(); if (t.getHours() >= 7) t.setDate(t.getDate() + 1); t.setHours(7, 0, 0, 0); return t; };
  const toggle = (text, on, change) => h("input", { type: "checkbox", role: "switch", "aria-label": text, checked: on, onchange: change });
  const line = (...kids) => h("div", { class: "set" }, kids);
  return h("section", { class: "pane settings" },
    h("header", {}, iconBtn("back", "Back", () => { page = wide() && open ? "card" : "list"; draw(); }), h("h1", {}, "Settings")),
    h("div", { class: "scroll", "data-scroll": "settings" }, h("article", {},
      section("Channels"),
      data.channels.map((c) => {
        const now = !c.subscribed ? "off" : p.muted_channels.includes(c.id) ? "quiet" : "on";
        return line(emoji(c.id, true), h("span", {}, c.name), h("select", { "aria-label": c.name, onchange: (e) => follow(c, now, e.target.value) },
          [["on", "Alert me"], ["quiet", "No alerts here"], ["off", "Off everywhere"]].map(([value, label]) => h("option", { value, selected: value === now }, label))));
      }),
      h("p", { class: "note" }, "Off everywhere: you get none of that channel's cards, on any device."),
      section("Alerts"),
      paused ? line(h("span", {}, `Paused until ${clock(p.snoozed_until)}`), act("Resume", () => set({ snoozed_until: null })))
        : line(h("span", {}, "Pause"), act("1 hour", () => set({ snoozed_until: new Date(Date.now() + HOUR).toISOString() })), act("Until morning", () => set({ snoozed_until: morning().toISOString() }))),
      line(h("span", {}, "Hide what cards say"), toggle("Hide what cards say", p.hide_content, (e) => set({ hide_content: e.target.checked }))),
      section("This device"),
      shell.login !== undefined && line(h("span", {}, "Open Nod when this Mac starts"), toggle("Open Nod when this Mac starts", shell.login, async (e) => {
        const was = shell.login; shell.login = e.target.checked;
        try { shell.login = await nod.call("login", { on: shell.login }); } catch (error) { shell.login = was; say(error.message); } draw(); })),
      line(h("input", { class: "name", "aria-label": "Device name", value: data.device?.name || "", "data-key": "name", onchange: async (e) => {
        try { data.device = (await api("PUT", `/api/v1/users/me/devices/${data.device.id}`, { name: e.target.value.trim() })).device; say("Renamed."); } catch (error) { say(error.message); } draw(); } })),
      line(h("span", {}, host()), act(armed === "leave" ? "Tap again to disconnect" : "Disconnect", () => { if (armed !== "leave") { armed = "leave"; return draw(); } leave(); })),
      h("p", { class: "note" }, `Nod ${shell.version}`))));
}
async function leave() {
  armed = null;
  try { await api("DELETE", `/api/v1/users/me/devices/${data.device.id}`); } catch { /* It may be gone already, or offline: forget it here either way. */ }
  await nod.call("unpair");
  shell.paired = null; trouble = ""; data = { cards: [], channels: [], device: null, at: null }; older = { of: null, cards: [], next: null }; open = null; only = null; page = "pair"; draw();
}
let pairing = false;
function pairPane() {
  const field = (text, name, value, props = {}) => h("label", {}, text, h("input", { name, value, "data-key": name, autocapitalize: "off", autocorrect: "off", spellcheck: "false", ...props }));
  return h("section", { class: "pane pair" }, h("form", { onsubmit: async (e) => {
    e.preventDefault();
    const f = Object.fromEntries(new FormData(e.target)); link = { server: f.server.trim(), code: f.code.trim() };
    pairing = true; trouble = ""; draw();
    try { const done = await nod.call("pair", { ...link, name: f.device.trim() }); shell = { ...shell, ...done }; link = null; page = "list"; load(); }
    catch (error) { trouble = sentence(error.message); }
    pairing = false; draw();
  } }, h("img", { src: "icon.png", alt: "", class: "logo" }), h("h1", {}, "Pair this device"),
    h("p", { class: "soft" }, shell.platform === "ios" ? "In Nod's admin page, choose Add device and scan the code it shows." : "In Nod's admin page, choose Add device and type the code it shows."),
    shell.platform === "ios" && btn([ICON.scan(), "Scan the code"], async () => { try { const got = await nod.call("scan"); if (got) { link = got; trouble = ""; draw(); } } catch (error) { trouble = error.message; draw(); } }, "btn wide"),
    trouble && h("p", { class: "note bad", role: "alert" }, trouble),
    field("Server", "server", link?.server || "", { required: true, placeholder: "nod.example.net", inputmode: "url" }),
    field("Code", "code", link?.code || "", { required: true, maxlength: 8, autocapitalize: "characters", class: "mono" }),
    field("Device name", "device", shell.deviceName || "", { required: true, autocapitalize: "words" }),
    h("button", { class: "btn wide main", disabled: pairing }, pairing ? "Pairing…" : "Pair")));
}

/* ---------- screen ---------- */
const wide = () => innerWidth >= 640, rail = () => innerWidth >= 820;
/* Drawing replaces every button, so it waits while a finger is down, and a moment longer for the click. The browser may
   still send the click to what has since come to lie there. That is not what was pressed, so it doesn't count. */
let pressed = null, held = 0, late = false;
const hold = (ms) => { clearTimeout(held); held = setTimeout(release, ms); };
function release() { clearTimeout(held); held = 0; setTimeout(() => { if (late) draw(); }); }
addEventListener("pointerdown", (e) => { if (!e.isPrimary || e.button) return; pressed = e.target; if (!pressed.closest("select")) hold(5000); }, true); // a menu may never say it closed
addEventListener("pointerup", (e) => { if (held && e.isPrimary) hold(500); }, true);
for (const name of ["pointercancel", "contextmenu"]) addEventListener(name, release, true);
addEventListener("click", (e) => { if (e.detail && pressed && !pressed.isConnected) { e.stopPropagation(); e.preventDefault(); } pressed = null; release(); }, true);
function draw() {
  late = held > 0;
  if (late) return;
  const root = document.getElementById("app"), was = document.activeElement, focus = was?.dataset?.key, at = focus && was.selectionStart, end = focus && was.selectionEnd;
  const scrolls = Object.fromEntries([...document.querySelectorAll("[data-scroll]")].map((el) => [el.dataset.scroll, el.scrollTop]));
  if (!shell.paired) page = "pair";
  if (wide() && page === "list" || open && !cards().some((c) => c.id === open) && data.at && page === "card" && wide()) { open = listed()[0]?.id || null; page = "card"; }
  const main = page === "pair" ? pairPane() : page === "settings" ? settingsPane() : page === "card" ? cardPane() : null;
  root.className = page === "pair" ? "one" : rail() ? "two three" : wide() ? "two" : "one";
  root.replaceChildren(...(page === "pair" ? [main] : rail() ? [railPane(), listPane(), main] : wide() ? [listPane(), main] : [main || listPane()]));
  for (const el of root.querySelectorAll("[data-scroll]")) if (scrolls[el.dataset.scroll]) el.scrollTop = scrolls[el.dataset.scroll];
  for (const table of root.querySelectorAll(".table")) if (table.scrollWidth > table.clientWidth) table.classList.add("tall");
  // On a long card the choices, or the end of its text, start out of sight, so say so until they are seen.
  const choices = root.querySelector(".choices"), goal = choices || root.querySelector(".card .end"), more = root.querySelector(".more");
  if (goal && more) new IntersectionObserver(([seen]) => (more.hidden = seen.isIntersecting), { root: root.querySelector(".card .scroll"), rootMargin: choices ? "0px 0px -40px" : "0px" }).observe(goal);
  if (focus) { const el = root.querySelector(`[data-key="${focus}"]`); if (el) { el.focus(); if (at != null) try { el.setSelectionRange(at, end); } catch { /* not a text field */ } } }
}
addEventListener("keydown", (e) => {
  if (/INPUT|TEXTAREA/.test(e.target.tagName)) { if (e.key === "Escape") e.target.blur(); return; }
  if (e.key === "Escape" && picking) { picking = false; return draw(); }
  if (e.key === "Escape" && !wide() && page !== "list" && shell.paired) { page = "list"; draw(); }
  if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || !wide() || page !== "card") return;
  const order = listed().map((c) => c.id), to = order[order.indexOf(open) + (e.key === "ArrowDown" ? 1 : -1)];
  if (to) { e.preventDefault(); show(to); document.querySelector("[aria-current=true]")?.scrollIntoView({ block: "nearest" }); }
});
let shape = String([wide(), rail()]);
addEventListener("resize", () => { const now = String([wide(), rail()]); if (now !== shape) { shape = now; draw(); } });
setInterval(() => { if (shell.paired && !busy.size) draw(); }, 30000);

/* ---------- the shell calls in ---------- */
window.nodEvent = (name, value) => {
  if (name === "changed" || name === "resume") load();
  else if (name === "online") { online(value); if (value) load(); }
  else if (name === "alerts") { shell.alerts = value; draw(); }
  else if (name === "show") { only = null; find = null; show(value); load(); }
  else if (name === "link") { if (shell.paired) say("This device is already paired. Disconnect it in Settings first."); else { link = value; trouble = ""; draw(); } }
};
(async () => {
  shell = await nod.call("start");
  if (shell.saved) try { data = JSON.parse(shell.saved); } catch { /* start empty */ }
  document.documentElement.dataset.platform = shell.platform;
  if (shell.show) { open = unread = shell.show; page = "card"; }
  if (shell.link) link = shell.link;
  draw(); load();
})();
