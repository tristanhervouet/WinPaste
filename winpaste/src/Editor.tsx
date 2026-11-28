import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TFn } from "./i18n";
import { escapeToHtml, safeHref, sanitizeHtml } from "./sanitize";

type Props = {
  /** Identifiant de l'élément à modifier ; null pour en saisir un nouveau. */
  id: string | null;
  title?: string;
  text: string;
  t: TFn;
  onCancel: () => void;
  /** Titre actuel de l'élément. */
  initialTitle?: string;
  /** `text` et `html` valent null quand seul le titre a changé. */
  onSave: (text: string | null, html: string | null, title: string) => void;
};

/** Éditeur d'un élément : onglet texte brut et onglet texte enrichi. */
export default function Editor({ id, title, initialTitle = "", text, t, onCancel, onSave }: Props) {
  const [itemTitle, setItemTitle] = useState(initialTitle);
  const [ready, setReady] = useState(false);
  const [hadHtml, setHadHtml] = useState(false);
  const [tab, setTab] = useState<"plain" | "rich">("plain");
  const [plain, setPlain] = useState(text);
  const [edited, setEdited] = useState<null | "plain" | "rich">(null);
  const [linkOpen, setLinkOpen] = useState(false);
  const [link, setLink] = useState("https://");
  const richRef = useRef<HTMLDivElement>(null);
  // Dernière version enrichie connue (HTML nettoyé), utilisée pour remplir l'onglet enrichi.
  const richHtml = useRef("");
  const savedRange = useRef<Range | null>(null);

  useEffect(() => {
    if (id === null) {
      richHtml.current = "";
      setReady(true);
      return;
    }
    invoke<string>("get_item_html", { id }).then((h) => {
      const clean = h ? sanitizeHtml(h) : "";
      richHtml.current = clean || escapeToHtml(text);
      setHadHtml(!!clean);
      setTab(clean ? "rich" : "plain");
      setReady(true);
    });
  }, [id, text]);

  // Remplit la zone enrichie à chaque arrivée sur l'onglet.
  useEffect(() => {
    if (tab === "rich" && richRef.current) richRef.current.innerHTML = richHtml.current;
  }, [tab, ready]);

  const leaveRich = () => {
    const el = richRef.current;
    if (!el) return;
    richHtml.current = sanitizeHtml(el.innerHTML);
    if (edited === "rich") setPlain(el.innerText.replace(/ /g, " ").replace(/\n{3,}/g, "\n\n").trimEnd());
  };

  const switchTab = (next: "plain" | "rich") => {
    if (next === tab) return;
    if (tab === "rich") leaveRich();
    else if (edited === "plain") richHtml.current = escapeToHtml(plain);
    setTab(next);
  };

  const save = () => {
    if (tab === "rich") leaveRich();
    if (edited === null) {
      if (id !== null && itemTitle.trim() !== initialTitle.trim()) return onSave(null, null, itemTitle);
      return onCancel();
    }
    if (edited === "rich") {
      const el = richRef.current;
      const textOut = el
        ? el.innerText.replace(/ /g, " ").replace(/\n{3,}/g, "\n\n").trimEnd()
        : plain;
      onSave(tab === "rich" ? textOut : plain, richHtml.current, itemTitle);
    } else {
      onSave(plain, "", itemTitle);
    }
  };

  const exec = (cmd: string, value?: string) => {
    richRef.current?.focus();
    document.execCommand(cmd, false, value);
    setEdited("rich");
  };

  const openLink = () => {
    const sel = window.getSelection();
    savedRange.current = sel && sel.rangeCount ? sel.getRangeAt(0).cloneRange() : null;
    setLinkOpen(true);
  };

  const applyLink = () => {
    const href = safeHref(link);
    setLinkOpen(false);
    if (!href) return;
    const sel = window.getSelection();
    if (savedRange.current && sel) {
      sel.removeAllRanges();
      sel.addRange(savedRange.current);
    }
    exec("createLink", href);
  };

  const tbBtn = (label: string, glyph: React.ReactNode, onClick: () => void) => (
    <button
      type="button"
      className="tb"
      title={label}
      aria-label={label}
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
    >
      {glyph}
    </button>
  );

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === "Escape") onCancel();
    else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      save();
    }
  };

  return (
    <div className="overlay" onClick={onCancel}>
      <div className="glass dialog edit" onClick={(e) => e.stopPropagation()} onKeyDown={onKeyDown}>
        <h2>{title ?? t("edit_title")}</h2>
        <input
          className="text title-input"
          value={itemTitle}
          maxLength={200}
          placeholder={t("title_ph")}
          aria-label={t("title_label")}
          onChange={(e) => setItemTitle(e.target.value)}
          spellCheck={false}
        />
        <div className="seg" role="tablist">
          <button role="tab" aria-selected={tab === "plain"} className={tab === "plain" ? "on" : ""} onClick={() => switchTab("plain")}>
            {t("tab_plain")}
          </button>
          <button role="tab" aria-selected={tab === "rich"} className={tab === "rich" ? "on" : ""} onClick={() => switchTab("rich")}>
            {t("tab_rich")}
          </button>
        </div>

        {tab === "plain" ? (
          <>
            <textarea
              autoFocus
              value={plain}
              onChange={(e) => {
                setPlain(e.target.value);
                setEdited("plain");
              }}
              spellCheck={false}
              aria-label={t("tab_plain")}
            />
            {(hadHtml || edited === "rich") && <p className="hint warn-hint">{t("plain_edit_warn")}</p>}
          </>
        ) : (
          <>
            <div className="toolbar">
              {tbBtn(t("tb_bold"), <b>B</b>, () => exec("bold"))}
              {tbBtn(t("tb_italic"), <i>I</i>, () => exec("italic"))}
              {tbBtn(t("tb_underline"), <u>U</u>, () => exec("underline"))}
              {tbBtn(t("tb_list"), "•≡", () => exec("insertUnorderedList"))}
              {tbBtn(t("tb_link"), "↗", openLink)}
              {tbBtn(t("tb_clear"), "Tx", () => exec("removeFormat"))}
            </div>
            {linkOpen && (
              <div className="link-bar">
                <input
                  className="text"
                  autoFocus
                  value={link}
                  aria-label={t("link_url")}
                  placeholder={t("link_url")}
                  onChange={(e) => setLink(e.target.value)}
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter") applyLink();
                    if (e.key === "Escape") setLinkOpen(false);
                  }}
                />
                <button className="btn" onClick={applyLink}>{t("link_apply")}</button>
              </div>
            )}
            <div
              ref={richRef}
              className="rich"
              contentEditable
              suppressContentEditableWarning
              role="textbox"
              aria-multiline="true"
              aria-label={t("tab_rich")}
              onInput={() => setEdited("rich")}
              onPaste={(e) => {
                // Colle en texte simple pour ne pas réintroduire du HTML non nettoyé.
                e.preventDefault();
                document.execCommand("insertText", false, e.clipboardData.getData("text/plain"));
              }}
            />
            {!hadHtml && <p className="hint">{t("rich_empty_hint")}</p>}
          </>
        )}

        <div className="row">
          <button className="btn ghost" onClick={onCancel}>{t("cancel")}</button>
          <button className="btn" onClick={save}>
            {t("save")} <kbd>Ctrl ↵</kbd>
          </button>
        </div>
      </div>
    </div>
  );
}
