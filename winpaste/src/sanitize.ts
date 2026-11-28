// Nettoyage du HTML copié depuis d'autres applications avant de l'afficher dans l'éditeur.
// Liste blanche : tout ce qui n'est pas explicitement autorisé est retiré.

const KEEP = new Set([
  "A", "B", "STRONG", "I", "EM", "U", "S", "STRIKE", "P", "BR", "DIV", "SPAN", "UL", "OL", "LI",
  "H1", "H2", "H3", "H4", "H5", "H6", "BLOCKQUOTE", "PRE", "CODE", "TABLE", "THEAD", "TBODY", "TR",
  "TD", "TH", "SUB", "SUP", "HR",
]);
// Éléments retirés avec leur contenu (le reste est « déballé » : on garde le texte).
const DROP = new Set([
  "SCRIPT", "STYLE", "IFRAME", "OBJECT", "EMBED", "LINK", "META", "NOSCRIPT", "FORM", "INPUT",
  "BUTTON", "TEXTAREA", "SELECT", "SVG", "MATH", "IMG", "VIDEO", "AUDIO", "CANVAS", "TEMPLATE", "HEAD",
]);
const STYLE_PROPS = new Set([
  "color", "background-color", "font-weight", "font-style", "text-decoration", "font-size",
  "font-family", "text-align",
]);
const SAFE_VALUE = /^[\w\s#%.,()\-"']+$/;

function cleanStyle(style: string): string {
  return style
    .split(";")
    .map((d) => d.trim())
    .filter(Boolean)
    .map((d) => {
      const i = d.indexOf(":");
      if (i < 0) return "";
      const prop = d.slice(0, i).trim().toLowerCase();
      const value = d.slice(i + 1).trim();
      const bad = /url\s*\(|expression|javascript|@import/i.test(value);
      return STYLE_PROPS.has(prop) && SAFE_VALUE.test(value) && !bad ? `${prop}: ${value}` : "";
    })
    .filter(Boolean)
    .join("; ");
}

export function safeHref(href: string): string | null {
  const h = href.trim();
  return /^(https?:\/\/|mailto:)/i.test(h) ? h : null;
}

function clean(node: Node, doc: Document): void {
  for (const child of Array.from(node.childNodes)) {
    if (child.nodeType === Node.COMMENT_NODE) {
      child.remove();
      continue;
    }
    if (child.nodeType !== Node.ELEMENT_NODE) continue;
    const el = child as Element;
    const tag = el.tagName.toUpperCase();
    if (DROP.has(tag)) {
      el.remove();
      continue;
    }
    clean(el, doc);
    if (!KEEP.has(tag)) {
      el.replaceWith(...Array.from(el.childNodes));
      continue;
    }
    const style = el.getAttribute("style");
    const href = tag === "A" ? el.getAttribute("href") : null;
    for (const a of Array.from(el.attributes)) el.removeAttribute(a.name);
    if (style) {
      const s = cleanStyle(style);
      if (s) el.setAttribute("style", s);
    }
    if (tag === "A") {
      const ok = href ? safeHref(href) : null;
      if (ok) {
        el.setAttribute("href", ok);
        el.setAttribute("rel", "noopener noreferrer");
      }
    }
  }
}

export function sanitizeHtml(html: string): string {
  const doc = new DOMParser().parseFromString(html, "text/html");
  clean(doc.body, doc);
  return doc.body.innerHTML;
}

export function escapeToHtml(text: string): string {
  const esc = text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return esc
    .split(/\r?\n/)
    .map((l) => (l === "" ? "<br>" : `<div>${l}</div>`))
    .join("");
}
