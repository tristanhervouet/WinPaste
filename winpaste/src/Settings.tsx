import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LANGUAGES, errorText, type TFn } from "./i18n";
import { checkForUpdate, pendingUpdate } from "./updater";
import appIcon from "../src-tauri/icons/64x64.png";

export type Layout = "popup" | "compact" | "bottom" | "top" | "left" | "right";
export type Prefs = {
  layout: Layout;
  shortcut: string;
  autostart: boolean;
  max_items: number;
  strip_size: number;
  appearance: "auto" | "light" | "dark";
  keep_open_after_paste: boolean;
  default_paste: "rich" | "plain";
  language: string;
  show_capture_toggle: boolean;
  image_preview: boolean;
  capture_protected: boolean;
  auto_clean_months: number;
  sound_copy: boolean;
  sound_paste: boolean;
  notify_copy: boolean;
  notify_paste: boolean;
};

export const DEFAULT_PREFS: Prefs = {
  layout: "popup",
  shortcut: "Alt+V",
  autostart: false,
  max_items: 1000,
  strip_size: 340,
  appearance: "auto",
  keep_open_after_paste: false,
  default_paste: "rich",
  language: "auto",
  show_capture_toggle: false,
  image_preview: true,
  capture_protected: false,
  auto_clean_months: 6,
  sound_copy: false,
  sound_paste: false,
  notify_copy: false,
  notify_paste: false,
};

const EDITABLE: (keyof Prefs)[] = [
  "layout", "shortcut", "autostart", "max_items", "strip_size", "appearance",
  "keep_open_after_paste", "default_paste", "language",
  "show_capture_toggle", "image_preview", "capture_protected", "auto_clean_months", "sound_copy", "sound_paste", "notify_copy", "notify_paste",
];

type SyncStatus = {
  enabled: boolean;
  dir: string;
  last_sync: number;
  error: string;
  devices: number;
  busy: boolean;
};
type DirSuggestion = { label: string; path: string };

/** Rubriques du menu : titre, icône (tracé SVG 24×24) et synonymes pour la recherche. */
const SECTIONS = {
  display: {
    title: "s_display",
    icon: "M3 4h18v12H3zM8 20h8M12 16v4",
    words: "apparence interface display",
  },
  general: {
    title: "s_general",
    icon: "M3 7h9M18 7h3M15 10a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM3 17h3M12 17h9M9 20a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
    words: "",
  },
  alerts: {
    title: "s_alerts",
    icon: "M6 9a6 6 0 0 1 12 0c0 6 2.5 7 2.5 7h-17S6 15 6 9zM10 20a2.2 2.2 0 0 0 4 0",
    words: "bruit audio alerte",
  },
  history: {
    title: "history",
    icon: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3.5 2",
    words: "stockage nettoyage storage",
  },
  sync: {
    title: "s_sync",
    icon: "M21 12a9 9 0 0 1-15 6.7L3 16M3 12a9 9 0 0 1 15-6.7L21 8M21 3v5h-5M3 21v-5h5",
    words: "cloud onedrive google drive dropbox partage share",
  },
  update: {
    title: "update_title",
    icon: "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3",
    words: "upgrade nouvelle version",
  },
} as const;
type SectionId = keyof typeof SECTIONS;
const SECTION_IDS = Object.keys(SECTIONS) as SectionId[];
type BoolPref = { [K in keyof Prefs]: Prefs[K] extends boolean ? K : never }[keyof Prefs];

const CROSS = "M18 6L6 18M6 6l12 12";
function Icon({ d, size = 16 }: { d: string; size?: number }) {
  return (
    <svg className="set-ico" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
      <path d={d} />
    </svg>
  );
}

/** Sans accents ni majuscules, pour comparer. */
const plain = (x: string) => x.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();

/** Mots cherchés, et mots de la rubrique où se trouve la ligne. */
const Filter = createContext<{ words: string[]; section: string }>({ words: [], section: "" });

type RowProps = {
  title: string;
  hint?: string;
  /** Synonymes et choix proposés, pour la recherche. */
  words?: string;
  /** Contenu sous le titre, sur toute la largeur. */
  col?: boolean;
  /** Toute la ligne active le contrôle. */
  label?: boolean;
  children?: React.ReactNode;
};
/** Une ligne de réglage, masquée si elle ne contient pas tous les mots cherchés. */
function Row({ title, hint, words = "", col, label, children }: RowProps) {
  const f = useContext(Filter);
  if (f.words.length) {
    const hay = plain([title, hint, words, f.section].join(" "));
    if (!f.words.every((w) => hay.includes(w))) return null;
  }
  const Tag = label ? "label" : "div";
  return (
    <Tag className={`set-row ${col ? "col" : ""}`}>
      <span className="set-label">
        <b>{title}</b>
        {hint && <small>{hint}</small>}
      </span>
      {col ? children : <span className="set-ctl">{children}</span>}
    </Tag>
  );
}

function Thumb({ kind }: { kind: Layout }) {
  return (
    <span className={`lt lt-${kind}`} aria-hidden="true">
      <i />
      <i />
      <i />
    </span>
  );
}

function keyName(e: KeyboardEvent): string | null {
  const c = e.code;
  if (/^Key[A-Z]$/.test(c)) return c.slice(3);
  if (/^Digit[0-9]$/.test(c)) return c.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(c)) return c;
  if (c === "Space") return "Space";
  return null;
}

type Props = {
  prefs: Prefs;
  t: TFn;
  onClose: () => void;
  onSaved: (p: Prefs) => Promise<void>;
  onDirty: (dirty: boolean) => void;
};

export default function Settings({ prefs, t, onClose, onSaved, onDirty }: Props) {
  const [draft, setDraft] = useState<Prefs>(prefs);
  const [capturing, setCapturing] = useState(false);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [cleared, setCleared] = useState(false);
  const [version, setVersion] = useState("");
  const [upd, setUpd] = useState<"idle" | "checking" | "uptodate" | "available" | "installing" | "error">(
    pendingUpdate() ? "available" : "idle",
  );
  const [updVersion, setUpdVersion] = useState(pendingUpdate()?.version ?? "");
  const [updError, setUpdError] = useState("");
  useEffect(() => {
    getVersion().then(setVersion).catch(() => {});
  }, []);
  const checkUpdate = async () => {
    setUpd("checking");
    setUpdError("");
    try {
      const u = await checkForUpdate();
      setUpdVersion(u?.version ?? "");
      setUpd(u ? "available" : "uptodate");
    } catch (e) {
      setUpdError(String(e));
      setUpd("error");
    }
  };
  const installUpdate = async () => {
    const u = pendingUpdate();
    if (!u) return;
    setUpd("installing");
    try {
      await u.downloadAndInstall();
      await invoke("restart_app");
    } catch (e) {
      setUpdError(String(e));
      setUpd("error");
    }
  };
  const [confirmExit, setConfirmExit] = useState(false);
  const [savedToast, setSavedToast] = useState(false);

  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [dirs, setDirs] = useState<DirSuggestion[]>([]);
  const [syncDir, setSyncDir] = useState("");
  const [pass, setPass] = useState("");
  const [syncBusy, setSyncBusy] = useState(false);
  const [syncError, setSyncError] = useState("");

  // Une seule rubrique à la fois, sauf pendant une recherche : toutes celles qui ont un résultat s'affichent.
  // Les rubriques restent montées, donc rien de ce qui est saisi ne se perd en changeant de rubrique.
  const [section, setSection] = useState<SectionId>("display");
  const [query, setQuery] = useState("");
  const words = plain(query).split(/\s+/).filter(Boolean);
  const [found, setFound] = useState<SectionId[]>(SECTION_IDS);
  const search = useRef<HTMLInputElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const refs = useRef<Partial<Record<SectionId, HTMLElement | null>>>({});
  useLayoutEffect(() => {
    const next = SECTION_IDS.filter((id) => refs.current[id]?.querySelector(".set-row"));
    setFound((p) => (p.join() === next.join() ? p : next));
  });
  useEffect(() => {
    panel.current?.scrollTo({ top: 0 });
  }, [query, section]);
  useEffect(() => {
    const onFind = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey || e.key.toLowerCase() !== "f") return;
      e.preventDefault();
      search.current?.focus();
      search.current?.select();
    };
    window.addEventListener("keydown", onFind);
    return () => window.removeEventListener("keydown", onFind);
  }, []);

  const dirty = useMemo(() => EDITABLE.some((k) => draft[k] !== prefs[k]), [draft, prefs]);
  const strip = ["bottom", "top", "left", "right"].includes(draft.layout);

  // Tant que des réglages ne sont pas enregistrés, la fenêtre ne doit pas se fermer.
  const onDirtyRef = useRef(onDirty);
  onDirtyRef.current = onDirty;
  useEffect(() => {
    onDirtyRef.current(dirty);
    invoke("set_hold_open", { on: dirty });
  }, [dirty]);
  // En quittant l'écran des réglages, la fenêtre peut de nouveau se fermer toute seule.
  useEffect(
    () => () => {
      invoke("set_hold_open", { on: false });
    },
    [],
  );

  const requestClose = useCallback(() => {
    if (dirty) setConfirmExit(true);
    else onClose();
  }, [dirty, onClose]);

  const set = <K extends keyof Prefs>(k: K, v: Prefs[K]) => setDraft((d) => ({ ...d, [k]: v }));

  const since = (ms: number): string => {
    if (!ms) return t("never");
    const s = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (s < 60) return t("just_now");
    const m = Math.floor(s / 60);
    if (m < 60) return t("min_ago", { n: m });
    const h = Math.floor(m / 60);
    return h < 24 ? t("hour_ago", { n: h }) : t("days_ago", { n: Math.floor(h / 24) });
  };

  const loadSync = useCallback(async () => {
    setSync(await invoke<SyncStatus>("sync_status"));
  }, []);

  useEffect(() => {
    loadSync();
    invoke<DirSuggestion[]>("suggest_sync_dirs").then(setDirs);
    const un = listen("sync-status", () => loadSync());
    return () => {
      un.then((f) => f());
    };
  }, [loadSync]);

  // Échap demande à fermer (avec confirmation s'il y a des modifications).
  useEffect(() => {
    if (capturing) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (confirmExit) setConfirmExit(false);
      else requestClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [capturing, confirmExit, requestClose]);

  // Saisie du raccourci : le raccourci global est suspendu pendant ce temps.
  useEffect(() => {
    if (!capturing) return;
    invoke("set_capturing", { on: true });
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setCapturing(false);
        return;
      }
      const key = keyName(e);
      if (!key) return;
      const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift"].filter(Boolean);
      if (mods.length === 0) {
        setError(t("E:shortcut_mods"));
        return;
      }
      setError("");
      set("shortcut", [...mods, key].join("+"));
      setCapturing(false);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      invoke("set_capturing", { on: false });
    };
  }, [capturing, t]);

  const browse = async () => {
    const picked = await open({ directory: true, multiple: false, title: t("pick_dialog") });
    if (typeof picked === "string") setSyncDir(picked);
  };

  const enableSync = async () => {
    setSyncBusy(true);
    setSyncError("");
    try {
      await invoke("sync_enable", { dir: syncDir.trim(), passphrase: pass });
      setPass("");
      await loadSync();
    } catch (e) {
      setSyncError(errorText(t, e));
    } finally {
      setSyncBusy(false);
    }
  };

  const syncNow = async () => {
    setSyncBusy(true);
    setSyncError("");
    try {
      await invoke("sync_now");
    } catch (e) {
      setSyncError(errorText(t, e));
    } finally {
      setSyncBusy(false);
      loadSync();
    }
  };

  const save = async (): Promise<boolean> => {
    setSaving(true);
    setError("");
    try {
      await onSaved(draft);
      return true;
    } catch (e) {
      setError(errorText(t, e));
      setConfirmExit(false);
      return false;
    } finally {
      setSaving(false);
    }
  };

  const layouts: { id: Layout; label: string; hint: string }[] = [
    { id: "popup", label: t("l_popup"), hint: t("l_popup_hint") },
    { id: "compact", label: t("l_compact"), hint: t("l_compact_hint") },
    { id: "bottom", label: t("l_bottom"), hint: t("l_h_hint") },
    { id: "top", label: t("l_top"), hint: t("l_h_hint") },
    { id: "left", label: t("l_left"), hint: t("l_v_hint") },
    { id: "right", label: t("l_right"), hint: t("l_v_hint") },
  ];

  const segment = <V extends string>(value: V, options: [V, string][], onPick: (v: V) => void) => (
    <div className="seg">
      {options.map(([id, label]) => (
        <button key={id} className={value === id ? "on" : ""} onClick={() => onPick(id)}>
          {label}
        </button>
      ))}
    </div>
  );

  // Choisir une rubrique dans le menu quitte la recherche et n'affiche plus qu'elle.
  const go = (id: SectionId) => {
    setCapturing(false);
    setQuery("");
    setSection(id);
  };

  const group = (id: SectionId, children: React.ReactNode) => (
    <section ref={(el) => { refs.current[id] = el; }} hidden={words.length ? !found.includes(id) : section !== id}>
      <h3>{t(SECTIONS[id].title)}</h3>
      <div className="set-card">
        <Filter.Provider value={{ words, section: `${t(SECTIONS[id].title)} ${SECTIONS[id].words}` }}>{children}</Filter.Provider>
      </div>
    </section>
  );

  const toggle = (k: BoolPref, title: string, hint?: string, words?: string) => (
    <Row title={title} hint={hint} words={words} label>
      <input
        type="checkbox"
        className="switch"
        aria-label={title}
        checked={draft[k]}
        onChange={(e) => set(k, e.target.checked)}
      />
    </Row>
  );

  return (
    <div className="settings">
      <header className="titlebar">
        <div className="brand">
          <img src={appIcon} alt="" />
          WinPaste
          <span>{t("settings")}</span>
        </div>
        <div className="drag" data-tauri-drag-region />
        <div className="winbtns">
          <button title={t("minimize")} aria-label={t("minimize")} onClick={() => invoke("minimize_window")}>
            <Icon d="M5 12h14" />
          </button>
          <button title={t("maximize")} aria-label={t("maximize")} onClick={() => getCurrentWindow().toggleMaximize()}>
            <Icon d="M5 5h14v14H5z" size={14} />
          </button>
          <button className="close" title={t("s_close")} aria-label={t("s_close")} onClick={requestClose}>
            <Icon d={CROSS} />
          </button>
        </div>
      </header>

      <div className="settings-main">
        <nav className="set-nav" aria-label={t("settings")}>
          <div className="set-filter">
            <Icon d="M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4" size={15} />
            <input
              ref={search}
              value={query}
              placeholder={t("set_filter")}
              aria-label={t("set_filter")}
              title="Ctrl+F"
              spellCheck={false}
              onFocus={() => setCapturing(false)}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                // Échap vide d'abord la recherche ; une seconde fois, il ferme les réglages.
                if (e.key !== "Escape" || !query) return;
                e.stopPropagation();
                setQuery("");
              }}
            />
            {query && (
              <button
                title={t("set_filter_clear")}
                aria-label={t("set_filter_clear")}
                onClick={() => {
                  setQuery("");
                  search.current?.focus();
                }}
              >
                <Icon d={CROSS} size={14} />
              </button>
            )}
          </div>
          {SECTION_IDS.filter((id) => found.includes(id)).map((id) => {
            const on = !words.length && section === id;
            return (
              <button key={id} className={`set-link ${on ? "on" : ""}`} aria-current={on} onClick={() => go(id)}>
                <Icon d={SECTIONS[id].icon} />
                <span>{t(SECTIONS[id].title)}</span>
              </button>
            );
          })}
        </nav>

        <div className="settings-body" ref={panel}>
          {found.length === 0 && <p className="hint" role="status">{t("set_filter_none", { q: query.trim() })}</p>}

          {group("display", <>
            <Row title={t("s_layout")} words={layouts.map((l) => `${l.label} ${l.hint}`).join(" ")} col>
              <div className="layouts" role="radiogroup" aria-label={t("s_layout")}>
                {layouts.map((l) => (
                  <button
                    key={l.id}
                    role="radio"
                    aria-checked={draft.layout === l.id}
                    className={`layout-card ${draft.layout === l.id ? "on" : ""}`}
                    onClick={() => set("layout", l.id)}
                  >
                    <Thumb kind={l.id} />
                    <strong>{l.label}</strong>
                    <span>{l.hint}</span>
                  </button>
                ))}
              </div>
            </Row>
            {strip && (
              <Row title={draft.layout === "left" || draft.layout === "right" ? t("bar_width") : t("bar_height")} label>
                <input
                  type="range"
                  min={240}
                  max={600}
                  step={10}
                  value={draft.strip_size}
                  onChange={(e) => set("strip_size", Number(e.target.value))}
                />
                <em>{draft.strip_size} px</em>
              </Row>
            )}
            <Row title={t("theme")} words={[t("th_auto"), t("th_light"), t("th_dark")].join(" ")}>
              {segment(draft.appearance, [["auto", t("th_auto")], ["light", t("th_light")], ["dark", t("th_dark")]], (v) =>
                set("appearance", v),
              )}
            </Row>
            {toggle("image_preview", t("image_preview"), t("image_preview_hint"))}
            {toggle("show_capture_toggle", t("show_capture"), t("show_capture_hint"))}
          </>)}

          {group("general", <>
            <Row title={t("shortcut")} words="touche clavier hotkey keyboard">
              <button className={`shortcut ${capturing ? "cap" : ""}`} onClick={() => setCapturing(true)}>
                {capturing ? t("shortcut_capture") : draft.shortcut.replace(/\+/g, " + ")}
              </button>
            </Row>
            <Row title={t("default_paste")} hint={t("dp_hint")} words={`${t("tab_rich")} ${t("tab_plain")}`}>
              {segment(draft.default_paste, [["rich", t("tab_rich")], ["plain", t("tab_plain")]], (v) =>
                set("default_paste", v),
              )}
            </Row>
            {toggle("keep_open_after_paste", t("keep_open"), t("keep_open_hint"))}
            {toggle("autostart", t("autostart"), undefined, "demarrage startup boot")}
            <Row title={t("language")} words={Object.values(LANGUAGES).map((l) => l.label).join(" ") + " language langue"}>
              {segment(
                draft.language,
                [["auto", t("lang_auto")], ...Object.entries(LANGUAGES).map(([id, l]) => [id, l.label] as [string, string])],
                (v) => set("language", v),
              )}
            </Row>
          </>)}

          {group("alerts", <>
            {toggle("sound_copy", t("sound_copy"), t("sound_copy_hint"))}
            {toggle("sound_paste", t("sound_paste"), t("sound_paste_hint"))}
            {toggle("notify_copy", t("notify_copy"), t("notify_copy_hint"))}
            {toggle("notify_paste", t("notify_paste"), t("notify_paste_hint"))}
          </>)}

          {group("history", <>
            <Row title={t("max_items")} label>
              <input
                type="number"
                min={50}
                max={10000}
                step={50}
                value={draft.max_items}
                onChange={(e) => set("max_items", Number(e.target.value))}
              />
            </Row>
            <Row title={t("auto_clean")} hint={t("auto_clean_hint")} label>
              <select
                value={draft.auto_clean_months}
                onChange={(e) => set("auto_clean_months", Number(e.target.value))}
              >
                {[0, 1, 3, 6, 12, 24].map((m) => (
                  <option key={m} value={m}>
                    {m === 0 ? t("auto_clean_never") : t("auto_clean_months", { n: m })}
                  </option>
                ))}
              </select>
            </Row>
            {toggle("capture_protected", t("capture_protected"), t("capture_protected_hint"))}
            <Row title={t("clear_history")} hint={t("keep_hint")} words="supprimer effacer delete erase">
              <button
                className="btn ghost danger"
                onClick={async () => {
                  await invoke("clear_history");
                  setCleared(true);
                }}
              >
                {cleared ? t("history_cleared") : t("clear_history")}
              </button>
            </Row>
          </>)}

          {group("sync", sync?.enabled ? (
            <Row title={t("sync_title")} hint={t("sync_info_on")} words={`${t("sync_folder")} ${t("sync_now")} ${t("disable")}`} col>
              <div className="sync-card">
                <div className="sync-line"><span>{t("sync_folder")}</span><code>{sync.dir}</code></div>
                <div className="sync-line">
                  <span>{t("sync_others")}</span>
                  <b>{sync.devices === 0 ? t("sync_none") : sync.devices}</b>
                </div>
                <div className="sync-line"><span>{t("sync_last")}</span><b>{since(sync.last_sync)}</b></div>
              </div>
              {(sync.error || syncError) && (
                <p className="error-line">{syncError || errorText(t, sync.error)}</p>
              )}
              <div className="row start">
                <button className="btn" onClick={syncNow} disabled={syncBusy || sync.busy}>
                  {syncBusy || sync.busy ? t("syncing") : t("sync_now")}
                </button>
                <button
                  className="btn ghost danger"
                  onClick={async () => {
                    await invoke("sync_disable");
                    loadSync();
                  }}
                >
                  {t("disable")}
                </button>
              </div>
            </Row>
          ) : (
            <Row title={t("sync_title")} hint={t("sync_info_off")} words={`${t("dir_aria")} ${t("pass_aria")} ${t("enable_sync")}`} col>
              {dirs.length > 0 && (
                <div className="chips wrap">
                  {dirs.map((d) => (
                    <button
                      key={d.path}
                      className={`chip-btn ${syncDir === d.path ? "on" : ""}`}
                      onClick={() => setSyncDir(d.path)}
                      title={d.path}
                    >
                      {d.label}
                    </button>
                  ))}
                </div>
              )}
              <div className="field">
                <input
                  id="sync-dir"
                  className="text"
                  placeholder="C:\Users\you\OneDrive"
                  value={syncDir}
                  onChange={(e) => setSyncDir(e.target.value)}
                  spellCheck={false}
                  aria-label={t("dir_aria")}
                />
                <button className="btn ghost" onClick={browse}>{t("browse")}</button>
              </div>
              <div className="field">
                <input
                  id="sync-pass"
                  className="text"
                  type="password"
                  placeholder={t("pass_ph")}
                  value={pass}
                  onChange={(e) => setPass(e.target.value)}
                  aria-label={t("pass_aria")}
                  autoComplete="off"
                />
              </div>
              <p className="hint">{t("pass_warn")}</p>
              {syncError && <p className="error-line">{syncError}</p>}
              <div className="row start">
                <button className="btn" onClick={enableSync} disabled={syncBusy || !syncDir.trim() || pass.length < 8}>
                  {syncBusy ? t("enabling") : t("enable_sync")}
                </button>
              </div>
            </Row>
          ))}

          {group("update", (
            <Row title={t("update_version", { v: version })} words={t("update_check")} col>
              {upd === "uptodate" && <p className="hint">{t("update_none")}</p>}
              {upd === "available" && <p className="hint">{t("update_available", { v: updVersion })}</p>}
              {upd === "installing" && <p className="hint">{t("update_installing")}</p>}
              {upd === "error" && <p className="error-line">{t("update_error")} {updError}</p>}
              <div className="row start">
                {upd === "available" || upd === "installing" ? (
                  <button className="btn" onClick={installUpdate} disabled={upd === "installing"}>
                    {t("update_install")}
                  </button>
                ) : (
                  <button className="btn ghost" onClick={checkUpdate} disabled={upd === "checking"}>
                    {upd === "checking" ? t("update_checking") : t("update_check")}
                  </button>
                )}
              </div>
            </Row>
          ))}
        </div>
      </div>

      <footer className="settings-foot">
        {error && <span className="error">{error}</span>}
        <button className="btn ghost" onClick={requestClose}>{t("cancel")}</button>
        <button
          className="btn"
          onClick={async () => {
            // On reste dans les réglages : une simple notification confirme l'enregistrement.
            if (await save()) {
              setSavedToast(true);
              window.setTimeout(() => setSavedToast(false), 2200);
            }
          }}
          disabled={saving || !dirty}
        >
          {t("save")}
        </button>
      </footer>

      {savedToast && (
        <div className="toast" role="status">
          ✓ {t("settings_saved")}
        </div>
      )}

      {confirmExit && (
        <div className="overlay" role="alertdialog" aria-modal="true" aria-labelledby="unsaved-title">
          <div className="glass dialog unsaved">
            <h2 id="unsaved-title">{t("u_title")}</h2>
            <p>{t("u_text")}</p>
            <div className="col">
              <button className="btn" autoFocus onClick={async () => { if (await save()) onClose(); }}>
                {t("u_save")}
              </button>
              <button className="btn ghost danger" onClick={onClose}>{t("u_discard")}</button>
              <button className="btn ghost" onClick={() => setConfirmExit(false)}>{t("u_keep")}</button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
