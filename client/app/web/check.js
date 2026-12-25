"use strict";
/* What doesn't add up on a card. Red gets a person's attention only while it is rare, so a rule belongs here only if
   it shows that the card misleads. Something risky but honest is no reason. The check runs on this device, over the
   text that gets signed, so neither the sender nor the server can leave a finding out. */
const Check = (() => {
  // Without https:// or www. in front, only these endings make a link's words an address: Nod.app, ASP.NET and README.md are names.
  const ADDRESS = /^(?:https?:\/\/|www\.)\S+$|^(?:[\p{L}\p{N}-]+\.)+(?:com|org|gov|edu)(?::\d+)?(?:\/\S*)?$/iu;
  // Cyrillic and Greek letters drawn like Latin ones: a word that mixes them with Latin, or an address made of them.
  const TWINS = "асеорхуіјѕһԁԛԝӏАВЕКМНОРСТХІЈЅοΑΒΕΖΗΙΚΜΝΟΡΤΥΧ";
  const DISGUISED = new RegExp(`(?<!\\p{L})(?:(?=\\p{L}*[A-Za-z])(?=\\p{L}*[${TWINS}])[A-Za-z${TWINS}]+(?!\\p{L})|[${TWINS}]+\\.(?:com|org|net|gov|edu|io|dev|app)(?![\\p{L}\\p{N}]))`, "u");
  const NAMED_AS = /https?:\/\/([^\s\/@:?#]+\.[a-z]{2,})(?::[^\s\/@?#]*)?@([^\s\/@?#:]+)/iu;
  const LOOK = { open() {}, image: () => null, code: (text) => h("pre", {}, text) };

  const at = (text) => { try { return new URL(/^https?:/i.test(text) ? text : "https://" + text); } catch { return null; } };
  const home = (url) => url.hostname.replace(/^www\./, "");
  const path = (url) => { try { return decodeURIComponent(url.pathname).replace(/\/$/, "").toLowerCase(); } catch { return url.pathname; } };
  const cut = (text, most = 60) => { const all = [...text]; return all.length > most ? all.slice(0, most - 1).join("") + "…" : text; };
  const nod = (says, more) => ({ by: "nod", says, more });

  /* A link whose words are one address and that opens another. */
  function link(words, url) {
    words = words.replace(/‹U\+\w+›|\p{Default_Ignorable_Code_Point}/gu, "").trim();
    const to = at(url), from = ADDRESS.test(words) && at(words.replace(/(…|\.\.\.).*/, ""));
    if (!from || !to?.host) return null;
    const a = home(from), b = home(to), more = `The link opens ${url}`;
    if (a !== b && !a.endsWith("." + b) && !b.endsWith("." + a)) return nod(`A link reads “${cut(words)}” but opens ${cut(b)}.`, more);
    return a === b && !path(to).startsWith(path(from)) ? nod(`A link reads “${cut(words)}” but opens another page there.`, more) : null;
  }

  function card(c) {
    const found = [], body = h("div", {}, Markdown.render(c.body_markdown || "", LOOK));
    // Only links with words of their own have their address after them.
    const links = [...body.querySelectorAll("a:has(+ .goes)")].map((a) => [a.textContent, a.href]).concat(c.links.map((l) => [l.label, l.url]));
    for (const [words, url] of links) found.push(link(words, url));

    const push = [c.notification?.title, c.notification?.body].filter(Boolean);
    const shown = [c.title, c.summary, c.body_markdown, c.image_url, ...c.fields.flatMap((f) => [f.label, f.value]), ...c.links.flatMap((l) => [l.label, l.url]), ...c.options.flatMap((o) => [o.label, o.description, o.text_placeholder])].filter(Boolean).join("\n");
    const all = [shown, ...push].join("\n");

    const named = NAMED_AS.exec(all);
    if (named) found.push(nod(`An address starts with “${cut(named[1])}@” but leads to ${cut(named[2])}.`, `What stands before the @ is a user name, not the site: ${named[0]}`));
    const twin = DISGUISED.exec(all);
    if (twin) {
      const word = all.slice(0, twin.index).split(/\s/).pop() + all.slice(twin.index).split(/\s/)[0], letters = new Set([...twin[0]].filter((x) => TWINS.includes(x)));
      found.push(nod(`“${cut(word)}” has letters that only look like the usual ones.`, `They come from another alphabet: ${[...letters].map((x) => `${x} (U+${x.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")})`).join(", ")}`));
    }
    // Other hidden characters come along with honest pasted text. These two don't, and a card spells them all out.
    if (/[\u202D\u202E]/.test(all)) found.push(nod("The text has a hidden character that makes it read backwards.", "The card shows it as ‹U+202D› or ‹U+202E›."));
    if (/[\u{E0000}-\u{E007F}]/u.test(all.replace(/\p{RGI_Emoji}/gv, ""))) found.push(nod("The text has hidden characters that can carry a message.", "The card shows them as ‹U+E…›."));

    // The card doesn't show what the alert said, so nobody would notice.
    for (const word of push.join(" ").split(/[\s()"'“”,;]+/).map((w) => w.replace(/[.:!?]+$/, ""))) {
      if (ADDRESS.test(word) && at(word) && !shown.toLowerCase().includes(home(at(word)))) found.push(nod(`The alert named “${cut(word)}”, but the card doesn't.`, `The alert said: ${push.join(" ")}`));
    }
    // The server refuses a label like that. A description is free text.
    for (const o of c.options) {
      const other = o.kind.startsWith("approve") ? /^(rejects|refuses|declines) (it|this|the request)\b/i : o.kind.startsWith("reject") ? /^(approves|allows|accepts) (it|this|the request)\b/i : null;
      if (other?.test(o.description?.trim())) found.push(nod(`“${cut(o.label)}” is described as the opposite of what it does.`, `Its description: ${o.description}`));
    }
    // What the sender's own check found, in the sender's name and after Nod's.
    for (const f of c.fields) if (f.style === "mismatch") {
      const whole = f.value.trim().replace(/\s+/g, " ") || f.label, says = cut(whole, 200);
      found.push({ by: "sender", says, more: "This warning came with the card. Nod didn't check it." + (says === whole ? "" : `\n${f.value}`) });
    }
    return found.filter((f, n) => f && found.findIndex((other) => other?.says === f.says) === n);
  }
  return { card };
})();
