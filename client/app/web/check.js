"use strict";
/* What doesn't add up on a card. Red gets a person's attention only while it is rare, so a rule belongs here only if
   it shows that the card misleads. Something risky but honest is no reason. The check runs on this device, over the
   text that gets signed, so neither the sender nor the server can leave a finding out. */
const Check = (() => {
  // Without https:// or www. in front, only these endings make a link's words an address: Nod.app, ASP.NET and README.md are names.
  const ADDRESS = /^(?:https?:\/\/|www\.)\S+$|^(?:[\p{L}\p{N}-]+\.)+(?:(?:com|org|gov|edu)(?::\d+)?(?:\/\S*)?|(?:net|io|dev|co|ai|uk|de|eu)\/\S+)$/iu;
  // Cyrillic and Greek letters drawn like Latin ones: a word that mixes them with Latin, or an address made of them. Russian
  // endings after a Latin abbreviation, such as PRе, are honest. Some letters look alike only in an address: ν is also a frequency.
  const TWINS = "асеорхуіјѕһԁԛԝӏАВЕКМНОРСТХІЈЅοΑΒΕΖΗΙΚΜΝΟΡΤΥΧ", MORE = TWINS + "ανρικωօոսցհ", ENDS = "\\.(?:com|org|net|gov|edu|io|dev|app)(?![\\p{L}\\p{N}])";
  const DISGUISED = new RegExp(`(?<!\\p{L})(?![A-Z]{2,}[асеорху]{1,2}(?!\\p{L}))(?=\\p{L}*[A-Za-z])(?=\\p{L}*[${TWINS}])[A-Za-z${TWINS}]+(?!\\p{L})|(?<!\\p{L})[${TWINS}]+${ENDS}`
    + `|(?<![\\p{L}\\p{N}-])(?=[\\p{L}\\p{N}-]*[A-Za-z])(?=[\\p{L}\\p{N}-]*[${MORE}])[A-Za-z0-9${MORE}-]+${ENDS}`, "u");
  // Go names its packages like addresses. This is where their owner keeps them.
  const PACKAGES = [[/^golang\.org\/x(\/|$)/, /^(github\.com\/golang|go\.googlesource\.com)(\/|$)/], [/^google\.golang\.org(\/|$)/, /^github\.com\/(grpc|googleapis|protocolbuffers)(\/|$)/], [/^cloud\.google\.com\/go(\/|$)/, /^github\.com\/googleapis(\/|$)/]];
  // A user name in front of an @ that is made to look like the site. robin.doe@ and robin%40example.com@ are people.
  const POSING = /^(?:[\p{L}\p{N}-]+\.)+(?:com|org|net|gov|edu|io|dev|app)(?![\p{L}\p{N}.-])/iu;
  const LOOK = { open() {}, image: () => null, code: (text) => h("pre", {}, text) };

  const at = (text) => { try { return new URL(/^https?:/i.test(text) ? text : "https://" + text); } catch { return null; } };
  const home = (url) => url.hostname.replace(/^www\./, "");
  const clean = (text) => { try { text = decodeURIComponent(text); } catch { /* as it is */ } return text.normalize("NFKC").replace(/\/$/, "").toLowerCase(); };
  const path = (url) => clean(url.pathname);
  const line = (text) => text.replace(/\s+/g, " ").trim();
  const cut = (text, most = 60) => { const all = [...text]; return all.length > most ? all.slice(0, most - 1).join("") + "…" : text; };
  // The sender's words in one of Nod's sentences: on one line and inside its quotes, so they can't go on as Nod.
  const quote = (text, most) => `“${cut(line(text).replace(/[“”]/g, '"'), most)}”`;
  const nod = (says, more, rank = 0) => ({ by: "nod", says, more, rank });

  /* The address inside a link that only passes one on: Google's redirect, a copy in the web archive, a Go package's page. */
  function inner(url) {
    if (/^(www\.)?google\.com$/.test(url.hostname) && url.pathname === "/url") {
      const all = [...url.searchParams.getAll("q"), ...url.searchParams.getAll("url")];
      return all.length === 1 ? at(all[0]) : null;
    }
    const m = url.hostname === "web.archive.org" ? /^\/web\/[^\/]+\/(.+)$/.exec(url.pathname + url.search) : url.hostname === "pkg.go.dev" ? /^\/(?:mod\/)?(.+)$/.exec(url.pathname) : null;
    return m && at(m[1]);
  }
  /* Whether an address is the one that the words name. `rest` is what a shortened one goes on with after its dots, or null. */
  function same(from, to, rest) {
    const a = home(from), b = home(to), p = path(from), q = path(to);
    if (a !== b) return a.endsWith("." + b) || b.endsWith("." + a) || PACKAGES.some(([name, place]) => name.test(a + p) && place.test(b + q));
    if (rest !== null) return q.startsWith(p) && [q, clean(to.pathname + to.search + to.hash)].some((all) => all.endsWith(clean(rest)));
    // A part of the address, or a page further inside it, is still the same place. So is one with .html left off.
    const inside = (one, other) => one === other || one.startsWith(other) && "/.)@".includes(one[other.length]);
    return (inside(q, p) || inside(p, q)) && [...from.searchParams].every(([name, value]) => !to.searchParams.has(name) || to.searchParams.getAll(name).includes(value));
  }
  /* A link whose words are one address and that opens another. An address among other words is no sign: "docs for
     example.com on GitHub" is honest. */
  function link(words, url) {
    words = line(words);
    if (words.length > 2000) return null; // no one reads that as an address
    words = words.normalize("NFKC").replace(/。/g, ".").replace(/[∕⁄]/g, "/").replace(/‹U\+\w+›|\p{Default_Ignorable_Code_Point}|\\(?=[!-\/:-@[-`{-~])/gu, "").replace(/^[^\p{L}\p{N}]+/u, "").replace(/(?<![^\p{L}\p{N}\/.])[^\p{L}\p{N}\/.]+\.?$/u, "");
    const short = /\.{3}|\.+$/.exec(words), start = short ? words.slice(0, short.index) : words, from = ADDRESS.test(start) && at(start), to = at(url);
    if (!from || !to?.host) return null;
    const through = inner(to), rest = short ? words.slice(short.index).replace(/^\.+/, "") : null;
    if (same(from, to, rest) || through && same(from, through, rest)) return null;
    const other = home(from) !== home(to);
    return nod(`A link reads ${quote(words.replace(/\.$/, ""))} but opens ${other ? cut(home(to)) : "another page there"}.`, `The link opens ${cut(Markdown.safe(url) || line(url), 300)}`, other ? 0 : 1);
  }

  function card(c) {
    const found = [], body = h("div", {}, Markdown.render(c.body_markdown || "", LOOK));
    // Only links with words of their own have their address after them.
    const links = [...body.querySelectorAll("a:has(+ .goes)")].map((a) => [a.textContent, a.href]).concat(c.links.map((l) => [l.label, l.url]));
    for (const [words, url] of links) found.push(link(words, url));

    const push = [c.notification.title, c.notification.body].filter(Boolean), alert = line(push.join(" "));
    const shown = [c.title, c.summary, c.body_markdown, c.image_url, ...c.fields.flatMap((f) => [f.label, f.value]), ...c.links.flatMap((l) => [l.label, l.url]), ...c.options.flatMap((o) => [o.label, o.description, o.text_placeholder])].filter(Boolean).join("\n");
    const all = [shown, ...push].join("\n");

    // The last @ counts, and nothing before it is the site.
    for (const [whole] of [all, ...[...body.querySelectorAll("a")].map((a) => a.href), ...c.links.map((l) => Markdown.safe(l.url))].join("\n").matchAll(/https?:[\/\\]+[^\s\/\\?#<>"`]*@[^\s\/\\?#<>"`]+/gi)) {
      const user = whole.replace(/^https?:[\/\\]+/i, ""), site = POSING.exec(user), to = site && at(whole);
      if (to && home(to) !== site[0].toLowerCase()) { found.push(nod(`An address starts with ${quote(user.split(/[:@]/)[0] + "@")} but leads to ${cut(home(to))}.`, `What stands before the @ is a user name, not the site: ${cut(whole, 300)}`)); break; }
    }
    const twin = DISGUISED.exec(all);
    if (twin) {
      const word = all.slice(0, twin.index).split(/\s/).pop() + all.slice(twin.index).split(/\s/)[0], letters = new Set([...twin[0]].filter((x) => MORE.includes(x)));
      found.push(nod(`${quote(word)} has letters that only look like the usual ones.`, `They come from another alphabet: ${[...letters].map((x) => `${x} (U+${x.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")})`).join(", ")}`));
    }
    // Other hidden characters come along with honest pasted text. These two don't, and a card spells them all out.
    if (/[\u202D\u202E]/.test(all)) found.push(nod("The text has a hidden character that makes it read backwards.", "The card shows it as ‹U+202D› or ‹U+202E›."));
    if (/[\u{E0000}-\u{E007F}]/u.test(all.replace(new RegExp(FLAG, "gu"), ""))) found.push(nod("The text has hidden characters that can carry a message.", "The card shows them as ‹U+E…›."));

    // The card doesn't show what the alert said, so nobody would notice.
    const asked = new Map(alert.split(/[\s()"'“”<>,;]+/).map((w) => w.replace(/(?<![.:!?])[.:!?]+$/, "")).filter((w) => w.length < 2000 && ADDRESS.test(w) && at(w)).map((w) => [w.replace(/^https?:\/\//i, "").replace(/^www\./i, "").split(/[\/:?#]/)[0].toLowerCase(), w]));
    if (asked.size) {
      const sites = new Set(), said = `The alert said: ${quote(alert, 700)}`;
      for (const word of shown.toLowerCase().split(/[^\p{L}\p{N}.-]+/u)) if (word.length < 254) for (let site = word.replace(/^\.+|\.+$/g, ""); site.includes("."); site = site.slice(site.indexOf(".") + 1)) sites.add(site);
      for (const [site, word] of asked) if (!sites.has(site) && !sites.has(home(at(word)))) found.push(nod(`The alert named ${quote(word)}, but the card doesn't.`, said));
    }
    // The server refuses a label like that. A description is free text.
    for (const o of c.options) {
      const other = o.kind.startsWith("approve") ? /^(rejects|refuses|declines) (it|this|the request)\b/i : o.kind.startsWith("reject") ? /^(approves|allows|accepts) (it|this|the request)\b/i : null;
      if (other?.test(o.description?.trim())) found.push(nod(`${quote(o.label)} is described as the opposite of what it does.`, `Its description: ${quote(o.description, 300)}`));
    }
    // What the sender's own check found, in the sender's name and after Nod's.
    for (const f of c.fields) if (f.style === "mismatch") {
      const whole = line(f.value) || line(f.label), says = cut(whole, 200);
      found.push({ by: "sender", says, more: "This warning came with the card. Nod didn't check it." + (says === whole ? "" : ` All of it: ${quote(whole, Infinity)}`), rank: 2 });
    }
    // What opens another site comes before what is only another page.
    return [...new Map(found.filter(Boolean).map((f) => [f.by + f.says, f])).values()].sort((a, b) => a.rank - b.rank);
  }
  return { card };
})();
