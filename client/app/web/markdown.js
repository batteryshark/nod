"use strict";
/* Markdown to DOM nodes. Card text comes from agents and gets signed, so nothing here parses HTML, and no words are
   dropped: what doesn't fit the format is shown as it was written. Only http(s) addresses become links or images. */

/* Characters nobody can see, or that turn the text around them, are spelled out. Emoji stay whole: the flags of England,
   Scotland and Wales, a keycap, and pictures with a selector or joined to another. preview.rs does nearly the same for
   alerts. In WebKit \p{RGI_Emoji} takes seconds on a long text, and looking behind misses most emoji, so neither is used. */
const FLAG = String.raw`\u{1F3F4}\u{E0067}\u{E0062}(?:\u{E0065}\u{E006E}\u{E0067}|\u{E0073}\u{E0063}\u{E0074}|\u{E0077}\u{E006C}\u{E0073})\u{E007F}`;
const PICTURE = String.raw`\p{Extended_Pictographic}\p{Emoji_Modifier}?[\uFE0E\uFE0F]?`;
const UNSEEN = new RegExp(String.raw`(${FLAG}|[0-9#*]\uFE0F\u20E3|${PICTURE}(?:\u200D${PICTURE})*)|[[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]--[\t\n\r]]`, "gv");
const plain = (text) => text.replace(UNSEEN, (c, emoji) => emoji ?? `‹U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}›`);

/* Laying out one endless line can take minutes, so text far longer than any honest one goes in pieces, laid out once
   they come into view. A piece ends at a line, else at a word, else anywhere but inside a character. */
const PIECE = 4000, ENDLESS = 20000;
function pieces(text) {
  if (text.length <= ENDLESS) return [text];
  const out = [];
  for (let at = 0; at < text.length;) {
    const most = text.slice(at, at + PIECE), rest = at + PIECE < text.length;
    const end = !rest ? most.length : most.lastIndexOf("\n") + 1 || most.lastIndexOf(" ") + 1 || PIECE - (/[\uD800-\uDBFF]$/.test(most) ? 1 : 0);
    const piece = document.createElement("span");
    piece.className = "piece"; piece.append(most.slice(0, end)); out.push(piece); at += end;
  }
  return out;
}
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) el.addEventListener(key.slice(2), value);
    else el.setAttribute(key, value === true ? "" : value);
  }
  // What the person is typing stays as they typed it. One by one: spreading a long list into a call can overflow the stack.
  for (const kid of kids.flat(9)) {
    if (kid == null || kid === false) continue;
    if (typeof kid === "string" && tag !== "textarea") for (const piece of pieces(plain(kid))) el.append(piece);
    else el.append(kid);
  }
  return el;
}

const Markdown = (() => {
  const safe = (url) => { try { const u = new URL(url); return /^https?:$/.test(u.protocol) ? u.href : null; } catch { return null; } };

  /* A crafted text can make a pattern slow, and nothing can stop one halfway. So a line, a table or a card far larger than any
     honest one is shown as it was written, without marks or links. */
  const LINE = 4000, ALL = 100000, COLUMNS = 100;

  // Earliest match wins; at the same place, the first rule does. The rules marked true make links, and a link holds no other.
  const INLINE = [
    [/(`{1,9})(.+?)\1/g, (m) => h("code", {}, m[2].trim())],
    [/!\[([^\]]*)\]\(\s*<?([^\s)>]+)>?\s*\)/g, (m, ui) => ui.image(safe(m[2]), m[1]) || m[0]],
    [/\[([^\]]+)\]\(\s*<?([^\s)>]+)>?\s*\)/g, (m, ui) => (safe(m[2]) ? [anchor(m[2], inline(m[1], ui, true), ui), goes(m[2])] : m[0]), true],
    [/<(https?:\/\/[^\s>]+)>/g, (m, ui) => anchor(m[1], m[1], ui), true],
    [/https?:\/\/[^\s<>]*[^\s<>.,;:!?'")\]]/g, (m, ui) => anchor(m[0], m[0], ui), true],
    // Bold only around whole words, and no italics: the marks are also part of paths, patterns and names.
    [/(?<![\w/*.])\*\*(?=[^\s*/])(.+?)(?<![\s/])\*\*(?![\w/*])/g, (m, ui, linked) => h("strong", {}, inline(m[1], ui, linked))],
    [/~~(?=\S)(.+?)~~/g, (m, ui, linked) => h("s", {}, inline(m[1], ui, linked))],
  ];
  /* Where a link leads, next to words that may say something else. */
  const goes = (url) => { let to = url; try { const u = new URL(url); to = u.host && /^https?:$/.test(u.protocol) ? u.host : u.protocol.slice(0, -1); } catch { /* shown as it is */ } return h("span", { class: "goes" }, ` ${to}`); };
  function anchor(url, label, ui) {
    const href = safe(url);
    return href && h("a", { href, title: href, onclick: (e) => { e.preventDefault(); ui.open(href); } }, label);
  }
  function inline(text, ui, linked = false) {
    if (text.length > LINE) return [text];
    const out = [], next = INLINE.map(() => ({ index: -1 }));  // each rule's next match, looked for again only once it is passed
    for (let at = 0; at < text.length;) {
      let best = null;
      INLINE.forEach(([rule, make, links], n) => {
        if (linked && links) return;
        if (next[n] && next[n].index < at) { rule.lastIndex = at; next[n] = rule.exec(text); }
        if (next[n] && (!best || next[n].index < best.m.index)) best = { m: next[n], make };
      });
      out.push(text.slice(at, best?.m.index));
      if (!best) break;
      out.push(best.make(best.m, ui, linked));
      at = best.m.index + best.m[0].length;
    }
    return out;
  }

  const FENCE = /^\s*(```+(?!.*`)|~~~+)/, HEAD = /^\s{0,3}(#{1,6})\s+(.*)$/, RULE = /^\s*([-*_])(\s*\1){2,}\s*$/;
  const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/, QUOTE = /^\s{0,3}>\s?/, TABLE = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
  const is = (rule, line) => (line.length > LINE ? null : rule.exec(line));
  const cells = (line) => line.trim().replace(/^\||\|$/g, "").split(/(?<!\\)\|/).map((c) => c.trim().replaceAll("\\|", "|"));

  function render(source, ui, depth = 0) {
    if (source.length > ALL) return [h("p", { class: "note" }, "This text is too long to format, so it's shown as it was written."), h("pre", { class: "raw" }, source)];
    if (depth > 20) return [h("p", {}, source)];
    const lines = source.replaceAll("\r\n", "\n").split("\n"), out = [];
    const starts = (i) => [FENCE, HEAD, RULE, ITEM, QUOTE].some((rule) => is(rule, lines[i]));
    for (let i = 0; i < lines.length;) {
      const line = lines[i];
      let m;
      if (!line.trim()) { i++; continue; }
      if ((m = is(FENCE, line))) {
        const code = [], label = line.slice(m[0].length).trim(), end = new RegExp(`^\\s*${m[1]}${m[1][0]}*\\s*$`);
        for (i++; i < lines.length && !end.test(lines[i]); i++) code.push(lines[i]);
        i++;
        if (label) out.push(h("p", { class: "note" }, label));
        out.push(ui.code(code.join("\n")));
      } else if ((m = is(HEAD, line))) {
        out.push(h("h" + Math.min(6, m[1].length + 2), {}, inline(m[2].trim(), ui))); i++;
      } else if (is(RULE, line)) {
        out.push(h("hr")); i++;
      } else if (is(QUOTE, line)) {
        const quoted = [];
        for (; i < lines.length && QUOTE.test(lines[i]); i++) quoted.push(lines[i].replace(QUOTE, ""));
        out.push(h("blockquote", {}, render(quoted.join("\n"), ui, depth + 1)));
      } else if (is(ITEM, line)) {
        const block = [];
        for (; i < lines.length && (ITEM.test(lines[i]) || /^\s+\S/.test(lines[i])); i++) block.push(lines[i]);
        out.push(list(block, ui, depth + 1));
      } else if (line.includes("|") && i + 1 < lines.length && lines[i + 1].includes("-") && is(TABLE, lines[i + 1]) && line.split("|").length <= COLUMNS) {
        const head = cells(line), body = [];
        for (i += 2; i < lines.length && lines[i].includes("|"); i++) body.push(cells(lines[i]));
        out.push(h("div", { class: "table" }, h("table", {},
          h("thead", {}, h("tr", {}, head.map((c) => h("th", {}, inline(c, ui))))),
          h("tbody", {}, body.map((row) => h("tr", {}, row.map((c) => h("td", {}, inline(c, ui)))))))));
      } else {
        const para = [line];
        for (i++; i < lines.length && lines[i].trim() && !starts(i); i++) para.push(lines[i]);
        // Agents break lines on purpose, so a line break stays one.
        out.push(h("p", {}, para.flatMap((text, n) => [n ? h("br") : null, inline(text.trim(), ui)])));
      }
    }
    return out;
  }
  function list(lines, ui, level) {
    const first = ITEM.exec(lines[0]), depth = first[1].length, items = [];
    for (const line of lines) {
      const m = ITEM.exec(line);
      if (m && m[1].length <= depth) items.push([m[2], m[3]]);
      else items.at(-1).push(line);
    }
    const start = parseInt(first[2], 10);
    return h(isNaN(start) ? "ul" : "ol", { start: start > 1 ? start : null }, items.map(([mark, text, ...rest]) => {
      const box = /^\[([ xX])\]\s+/.exec(text);
      const indent = rest.reduce((least, l) => (l.trim() ? Math.min(least, l.search(/\S/)) : least), Infinity);
      return h("li", { class: box && "task", value: isNaN(start) || isNaN(parseInt(mark, 10)) ? null : parseInt(mark, 10) }, box && h("input", { type: "checkbox", disabled: true, checked: box[1] !== " " }),
        inline(box ? text.slice(box[0].length) : text, ui), rest.length ? render(rest.map((l) => l.slice(indent)).join("\n"), ui, level) : null);
    }));
  }
  return { render, safe, goes };
})();
