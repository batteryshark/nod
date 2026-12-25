"use strict";
/* Markdown to DOM nodes. Card text comes from agents and gets signed, so nothing here parses HTML, and no words are
   dropped: what doesn't fit the format is shown as it was written. Only http(s) addresses become links or images. */

/* Characters nobody can see, or that turn the text around them, are spelled out. Emoji stay whole. */
const UNSEEN = /(\p{RGI_Emoji}|(?<=\p{Extended_Pictographic})[\uFE0E\uFE0F])|[[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]--[\t\n\r]]/gv;
const plain = (text) => text.replace(UNSEEN, (c, emoji) => emoji ?? `‹U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}›`);

function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) el.addEventListener(key.slice(2), value);
    else el.setAttribute(key, value === true ? "" : value);
  }
  // What the person is typing stays as they typed it.
  el.append(...kids.flat(9).filter((kid) => kid != null && kid !== false).map((kid) => (typeof kid === "string" && tag !== "textarea" ? plain(kid) : kid)));
  return el;
}

const Markdown = (() => {
  const safe = (url) => { try { const u = new URL(url); return /^https?:$/.test(u.protocol) ? u.href : null; } catch { return null; } };

  // Earliest match wins; at the same place, the first rule does.
  const INLINE = [
    [/(`+)(.+?)\1/, (m) => h("code", {}, m[2].trim())],
    [/!\[([^\]]*)\]\(\s*<?([^\s)>]+)>?\s*\)/, (m, ui) => ui.image(safe(m[2]), m[1]) || m[0]],
    [/\[([^\]]+)\]\(\s*<?([^\s)>]+)>?\s*\)/, (m, ui) => (safe(m[2]) ? [anchor(m[2], inline(m[1], ui), ui), goes(m[2])] : m[0])],
    [/<(https?:\/\/[^\s>]+)>/, (m, ui) => anchor(m[1], m[1], ui)],
    [/https?:\/\/[^\s<>]*[^\s<>.,;:!?'")\]]/, (m, ui) => anchor(m[0], m[0], ui)],
    // Bold only around whole words, and no italics: the marks are also part of paths, patterns and names.
    [/(?<![\w/*.])\*\*(?=[^\s*/])(.+?)(?<![\s/])\*\*(?![\w/*])/, (m, ui) => h("strong", {}, inline(m[1], ui))],
    [/~~(?=\S)(.+?)~~/, (m, ui) => h("s", {}, inline(m[1], ui))],
  ];
  /* Where a link leads, next to words that may say something else. */
  const goes = (url) => { let to = url; try { const u = new URL(url); to = u.host && /^https?:$/.test(u.protocol) ? u.host : u.protocol.slice(0, -1); } catch { /* shown as it is */ } return h("span", { class: "goes" }, ` ${to}`); };
  function anchor(url, label, ui) {
    const href = safe(url);
    return href && h("a", { href, title: href, onclick: (e) => { e.preventDefault(); ui.open(href); } }, label);
  }
  function inline(text, ui) {
    const out = [];
    while (text) {
      let best = null;
      for (const [rule, make] of INLINE) {
        const m = rule.exec(text);
        if (m && (!best || m.index < best.m.index)) best = { m, make };
      }
      if (!best) { out.push(text); break; }
      if (best.m.index) out.push(text.slice(0, best.m.index));
      out.push(best.make(best.m, ui));
      text = text.slice(best.m.index + best.m[0].length);
    }
    return out;
  }

  const FENCE = /^\s*(```+(?!.*`)|~~~+)/, HEAD = /^\s{0,3}(#{1,6})\s+(.*?)\s*$/, RULE = /^\s*([-*_])(\s*\1){2,}\s*$/;
  const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/, QUOTE = /^\s{0,3}>\s?/, TABLE = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
  const cells = (line) => line.trim().replace(/^\||\|$/g, "").split(/(?<!\\)\|/).map((c) => c.trim().replaceAll("\\|", "|"));

  function render(source, ui, depth = 0) {
    if (depth > 20) return [h("p", {}, source)];
    const lines = source.replaceAll("\r\n", "\n").split("\n"), out = [];
    const starts = (i) => FENCE.test(lines[i]) || HEAD.test(lines[i]) || RULE.test(lines[i]) || ITEM.test(lines[i]) || QUOTE.test(lines[i]);
    for (let i = 0; i < lines.length;) {
      const line = lines[i];
      let m;
      if (!line.trim()) { i++; continue; }
      if ((m = FENCE.exec(line))) {
        const code = [], label = line.slice(m[0].length).trim(), end = new RegExp(`^\\s*${m[1]}${m[1][0]}*\\s*$`);
        for (i++; i < lines.length && !end.test(lines[i]); i++) code.push(lines[i]);
        i++;
        if (label) out.push(h("p", { class: "note" }, label));
        out.push(ui.code(code.join("\n")));
      } else if ((m = HEAD.exec(line))) {
        out.push(h("h" + Math.min(6, m[1].length + 2), {}, inline(m[2], ui))); i++;
      } else if (RULE.test(line)) {
        out.push(h("hr")); i++;
      } else if (QUOTE.test(line)) {
        const quoted = [];
        for (; i < lines.length && QUOTE.test(lines[i]); i++) quoted.push(lines[i].replace(QUOTE, ""));
        out.push(h("blockquote", {}, render(quoted.join("\n"), ui, depth + 1)));
      } else if (ITEM.test(line)) {
        const block = [];
        for (; i < lines.length && (ITEM.test(lines[i]) || /^\s+\S/.test(lines[i])); i++) block.push(lines[i]);
        out.push(list(block, ui, depth + 1));
      } else if (line.includes("|") && i + 1 < lines.length && lines[i + 1].includes("-") && TABLE.test(lines[i + 1])) {
        const head = cells(line), body = [];
        for (i += 2; i < lines.length && lines[i].includes("|"); i++) body.push(cells(lines[i]));
        out.push(h("div", { class: "table" }, h("table", {},
          h("thead", {}, h("tr", {}, head.map((c) => h("th", {}, inline(c, ui))))),
          h("tbody", {}, body.map((row) => h("tr", {}, (row.length > head.length ? row : head).map((_, n) => h("td", {}, inline(row[n] || "", ui)))))))));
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
      const indent = rest.length ? Math.min(...rest.filter((l) => l.trim()).map((l) => l.search(/\S/))) : 0;
      return h("li", { class: box && "task", value: isNaN(start) || isNaN(parseInt(mark, 10)) ? null : parseInt(mark, 10) }, box && h("input", { type: "checkbox", disabled: true, checked: box[1] !== " " }),
        inline(box ? text.slice(box[0].length) : text, ui), rest.length ? render(rest.map((l) => l.slice(indent)).join("\n"), ui, level) : null);
    }));
  }
  return { render, safe, goes };
})();
