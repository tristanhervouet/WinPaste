import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import Settings, { Prefs, DEFAULT_PREFS } from "./Settings";
import Editor from "./Editor";
import { errorText, makeT } from "./i18n";

type Item = {
  id: string;
  kind: "text" | "link" | "image" | "files";
  text: string;
  preview: string;
  meta: string;
  hash: string;
  source: string;
  folder_id: string | null;
  pinned: boolean;
  created_at: number;
  has_html: boolean;
};
type Folder = { id: string; name: string; color: string; count: number };
type Overview = { history: number; pinned: number; folders: Folder[] };
type Scope = "history" | "pinned" | `folder:${string}`;
type SettingsView = { settings: Prefs; images_dir: string; language: string };
type PasteMode = "default" | "plain" | "rich";
type Menu =
  | { kind: "item"; x: number; y: number; item: Item }
  | { kind: "folder"; x: number; y: number; folder: Folder };

const PALETTE = [
  "#0F766E", "#14B8A6", "#16A34A", "#84CC16", "#D4A017", "#F59E0B", "#E0765A", "#DC2626",
  "#DB5C8A", "#EC4899", "#8B5CF6", "#7C3AED", "#4B8FE2", "#0EA5E9", "#64748B", "#111827",
];

function looksLikeCode(t: string): boolean {
  return (
    (/[{};]|=>|<\/?\w+>/.test(t) && t.includes("\n")) ||
    /^\s*(git|npm|npx|cd|pip|cargo|docker)\s/.test(t)
  );
}

function host(url: string): string {
  try {
    return new URL(url.trim()).host;
  } catch {
    return url;
  }
}

function icon(it: Item): string {
  if (it.kind === "link") return "↗";
  if (it.kind === "image") return "▣";
  if (it.kind === "files") return "⎘";
  return looksLikeCode(it.text) ? "{ }" : "Aa";
}

export default function App() {
  const [prefs, setPrefs] = useState<Prefs>(DEFAULT_PREFS);
  const [lang, setLang] = useState("en");
  const [imagesDir, setImagesDir] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [scope, setScope] = useState<Scope>("history");
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<Item[]>([]);
  const [ov, setOv] = useState<Overview>({ history: 0, pinned: 0, folders: [] });
  const [sel, setSel] = useState(0);
  const [paused, setPaused] = useState(false);
  const [syncOn, setSyncOn] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [editing, setEditing] = useState<Item | null>(null);
  const [picking, setPicking] = useState<Item | null>(null);
  const [newFolder, setNewFolder] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [hex, setHex] = useState("");
  const [toast, setToast] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const settingsDirty = useRef(false);

  const t = useMemo(() => makeT(lang), [lang]);

  const layout = settingsOpen ? "popup" : prefs.layout;
  const horizontal = layout === "bottom" || layout === "top";
  const vertical = layout === "left" || layout === "right";
  const compact = layout === "compact";
  const strip = horizontal || vertical;
  const chipsHeader = strip || compact;

  const loadSettings = useCallback(async () => {
    const v = await invoke<SettingsView>("get_settings");
    setPrefs(v.settings);
    setImagesDir(v.images_dir);
    setLang(v.language);
  }, []);

  useEffect(() => {
    loadSettings();
  }, [loadSettings]);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  // Après l'installation, la fenêtre reste ouverte jusqu'à la première interaction.
  useEffect(() => {
    const ack = () => {
      invoke("ack_interaction");
      window.removeEventListener("pointerdown", ack, true);
      window.removeEventListener("keydown", ack, true);
    };
    window.addEventListener("pointerdown", ack, true);
    window.addEventListener("keydown", ack, true);
    return () => {
      window.removeEventListener("pointerdown", ack, true);
      window.removeEventListener("keydown", ack, true);
    };
  }, []);

  useEffect(() => {
    const root = document.documentElement;
    if (prefs.appearance === "auto") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", prefs.appearance);
  }, [prefs.appearance]);

  const refresh = useCallback(async () => {
    const [list, o] = await Promise.all([
      invoke<Item[]>("list_items", { query, scope }),
      invoke<Overview>("overview"),
    ]);
    setItems(list);
    setOv(o);
    setSel((s) => Math.min(s, Math.max(0, list.length - 1)));
  }, [query, scope]);

  useEffect(() => {
    refresh();
  }, [refresh]);

  const closeSettings = useCallback(async () => {
    setSettingsOpen(false);
    settingsDirty.current = false;
    await invoke("set_window_mode", { popup: false });
    searchRef.current?.focus();
  }, []);

  useEffect(() => {
    invoke<boolean>("is_paused").then(setPaused);
    const loadSync = () =>
      invoke<{ enabled: boolean; busy: boolean }>("sync_status").then((st) => {
        setSyncOn(st.enabled);
        setSyncing(st.busy);
      });
    loadSync();
    const subs = [
      listen("sync-status", loadSync),
      listen("clipboard-changed", () => refresh()),
      listen<boolean>("paused-changed", (e) => setPaused(e.payload)),
      listen("settings-changed", () => loadSettings()),
      listen("popup-shown", () => {
        setQuery("");
        setSel(0);
        setEditing(null);
        setPicking(null);
        setMenu(null);
        // Des réglages non enregistrés restent à l'écran ; sinon on revient à la liste.
        if (!settingsDirty.current) closeSettings();
        loadSettings();
        refresh();
        searchRef.current?.focus();
      }),
    ];
    return () => {
      subs.forEach((p) => p.then((un) => un()));
    };
  }, [refresh, loadSettings, closeSettings]);

  useEffect(() => {
    listRef.current
      ?.querySelector<HTMLElement>(".on")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [sel, items]);

  const flash = (m: string) => {
    setToast(m);
    window.setTimeout(() => setToast(""), 1600);
  };

  const fail = (e: unknown) => flash(errorText(t, e));

  const current = items[sel];
  const otherMode: PasteMode = prefs.default_paste === "rich" ? "plain" : "rich";

  const paste = (it: Item | undefined, mode: PasteMode = "default") => {
    if (it) invoke("paste_item", { id: it.id, mode }).catch(fail);
  };

  const act = async (fn: () => Promise<unknown>, msg?: string) => {
    try {
      await fn();
      if (msg) flash(msg);
    } catch (e) {
      fail(e);
    }
    refresh();
  };

  const canEdit = (it?: Item) => !!it && (it.kind === "text" || it.kind === "link");

  const openSettings = async () => {
    // L'écran s'ouvre d'abord ; le redimensionnement de la fenêtre ne doit pas pouvoir le bloquer.
    setSettingsOpen(true);
    try {
      await invoke("set_window_mode", { popup: true });
    } catch (e) {
      fail(e);
    }
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (settingsOpen || editing) return;
    if (menu) {
      if (e.key === "Escape") setMenu(null);
      return;
    }
    if (picking || newFolder !== null || renaming) {
      if (e.key === "Escape") {
        setPicking(null);
        setNewFolder(null);
        setRenaming(null);
        searchRef.current?.focus();
      }
      return;
    }
    const next = horizontal ? "ArrowRight" : "ArrowDown";
    const prev = horizontal ? "ArrowLeft" : "ArrowUp";
    if (e.ctrlKey && e.key === ",") {
      e.preventDefault();
      openSettings();
    } else if (e.key === "Escape") {
      if (query) setQuery("");
      else invoke("hide_window");
    } else if (e.key === next) {
      e.preventDefault();
      setSel((s) => Math.min(items.length - 1, s + 1));
    } else if (e.key === prev) {
      e.preventDefault();
      setSel((s) => Math.max(0, s - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      paste(current, e.shiftKey ? otherMode : "default");
    } else if (e.ctrlKey && e.key.toLowerCase() === "d") {
      e.preventDefault();
      if (current) setPicking(current);
    } else if (e.ctrlKey && e.key.toLowerCase() === "e") {
      e.preventDefault();
      if (canEdit(current)) setEditing(current);
    } else if (e.ctrlKey && e.key.toLowerCase() === "p") {
      e.preventDefault();
      if (current) act(() => invoke("toggle_pin", { id: current.id }));
    } else if (e.key === "Delete" && current) {
      e.preventDefault();
      act(() => invoke("delete_item", { id: current.id }), t("toast_deleted"));
    }
  };

  const submitFolder = async () => {
    const name = (newFolder ?? "").trim();
    setNewFolder(null);
    if (!name) return;
    const color = PALETTE[ov.folders.length % PALETTE.length];
    await act(() => invoke("create_folder", { name, color }));
  };

  const submitRename = async () => {
    if (!renaming) return;
    const { id, value } = renaming;
    setRenaming(null);
    if (value.trim()) await act(() => invoke("rename_folder", { id, name: value }));
  };

  const scopeTitle = useMemo(() => {
    if (scope === "history") return t("history");
    if (scope === "pinned") return t("pinned");
    return ov.folders.find((f) => `folder:${f.id}` === scope)?.name ?? t("folders");
  }, [scope, ov, t]);

  const activeFolder = ov.folders.find((f) => `folder:${f.id}` === scope);
  const folderOf = (it: Item) => ov.folders.find((f) => f.id === it.folder_id);
  const imageSrc = (it: Item) =>
    imagesDir ? convertFileSrc(`${imagesDir}\\${it.hash}.png`) : it.preview;

  const ago = (ms: number): string => {
    const s = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (s < 60) return t("just_now");
    const m = Math.floor(s / 60);
    if (m < 60) return t("min_ago", { n: m });
    const h = Math.floor(m / 60);
    if (h < 24) return t("hour_ago", { n: h });
    const d = Math.floor(h / 24);
    return d === 1 ? t("yesterday") : t("days_ago", { n: d });
  };

  const metaText = (it: Item): string => {
    const n = parseInt(it.meta, 10) || 0;
    if (it.kind === "image") return it.meta;
    if (it.kind === "files") return n === 1 ? t("file_one") : t("files_n", { n });
    return t("chars", { n });
  };

  const btn = (fn: () => void) => (e: React.MouseEvent) => {
    e.stopPropagation();
    fn();
  };

  const openItemMenu = (e: React.MouseEvent, item: Item) => {
    e.preventDefault();
    setSel(items.findIndex((i) => i.id === item.id));
    setMenu({ kind: "item", x: e.clientX, y: e.clientY, item });
  };

  const openFolderMenu = (e: React.MouseEvent, folder: Folder) => {
    e.preventDefault();
    e.stopPropagation();
    setHex(folder.color);
    setMenu({ kind: "folder", x: e.clientX, y: e.clientY, folder });
  };

  const setColor = async (folder: Folder, color: string) => {
    setMenu(null);
    await act(() => invoke("set_folder_color", { id: folder.id, color: color.toUpperCase() }));
  };

  const actions = (it: Item) => (
    <div className="actions">
      <button title={t("paste_tip")} aria-label={t("paste_tip")} onClick={btn(() => paste(it))}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <rect x="5" y="5" width="14" height="16" rx="3" />
          <path d="M9 5V4.5A1.5 1.5 0 0 1 10.5 3h3A1.5 1.5 0 0 1 15 4.5V5M9 12h6M9 16h4" />
        </svg>
      </button>
      {(it.kind === "text" || it.kind === "link") && (
        <button title={t("paste_plain_tip")} aria-label={t("paste_plain_tip")} onClick={btn(() => paste(it, "plain"))}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M5 7V5h14v2M12 5v14M9 19h6" />
          </svg>
        </button>
      )}
      <button title={t("pin_tip")} aria-label={t("pin_tip")} onClick={btn(() => act(() => invoke("toggle_pin", { id: it.id })))}>
        {it.pinned ? "★" : "☆"}
      </button>
      <button
        title={t("delete_tip")}
        aria-label={t("delete_tip")}
        onClick={btn(() => act(() => invoke("delete_item", { id: it.id }), t("toast_deleted")))}
      >
        ✕
      </button>
    </div>
  );

  // Un dossier dans la barre latérale ou dans la rangée de pastilles.
  const folderEntry = (f: Folder, variant: "nav" | "chip") => {
    if (renaming?.id === f.id) {
      return (
        <input
          key={f.id}
          className={`folder-input ${variant === "chip" ? "inline" : ""}`}
          autoFocus
          value={renaming.value}
          aria-label={t("fm_rename")}
          onChange={(e) => setRenaming({ id: f.id, value: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === "Enter") submitRename();
            if (e.key === "Escape") setRenaming(null);
            e.stopPropagation();
          }}
          onBlur={submitRename}
        />
      );
    }
    const on = scope === `folder:${f.id}`;
    return variant === "nav" ? (
      <button
        key={f.id}
        className={`nav ${on ? "on" : ""}`}
        onClick={() => setScope(`folder:${f.id}`)}
        onContextMenu={(e) => openFolderMenu(e, f)}
      >
        <span>
          <i className="dot" style={{ background: f.color }} />
          {f.name}
        </span>
        <em>{f.count}</em>
      </button>
    ) : (
      <button
        key={f.id}
        className={`chip-btn ${on ? "on" : ""}`}
        onClick={() => setScope(`folder:${f.id}`)}
        onContextMenu={(e) => openFolderMenu(e, f)}
      >
        <i className="dot" style={{ background: f.color }} />
        {f.name} <em>{f.count}</em>
      </button>
    );
  };

  const newFolderInput = (inline: boolean) => (
    <input
      className={`folder-input ${inline ? "inline" : ""}`}
      autoFocus
      value={newFolder ?? ""}
      placeholder={t("folder_name")}
      aria-label={t("folder_name")}
      onChange={(e) => setNewFolder(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") submitFolder();
        if (e.key === "Escape") setNewFolder(null);
        e.stopPropagation();
      }}
      onBlur={submitFolder}
    />
  );

  const header = (
    <header className="top">
      <label className="search">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-3.5-3.5" />
        </svg>
        <input
          ref={searchRef}
          autoFocus
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setSel(0);
          }}
          placeholder={t("search_in", { where: scopeTitle.toLowerCase() })}
          aria-label={t("search_in", { where: scopeTitle.toLowerCase() })}
          spellCheck={false}
        />
      </label>
      {chipsHeader && (
        <div className="chips">
          <button className={`chip-btn ${scope === "history" ? "on" : ""}`} onClick={() => setScope("history")}>
            {t("history")} <em>{ov.history}</em>
          </button>
          <button className={`chip-btn ${scope === "pinned" ? "on" : ""}`} onClick={() => setScope("pinned")}>
            {t("pinned")} <em>{ov.pinned}</em>
          </button>
          {ov.folders.map((f) => folderEntry(f, "chip"))}
          {newFolder !== null ? (
            newFolderInput(true)
          ) : (
            <button className="add" title={t("new_folder")} aria-label={t("new_folder")} onClick={() => setNewFolder("")}>+</button>
          )}
        </div>
      )}
      {prefs.show_capture_toggle && (
        <button
          className={`gear power ${paused ? "off" : "on"}`}
          onClick={async () => {
            await invoke("set_paused", { paused: !paused });
            setPaused(!paused);
          }}
          title={paused ? t("capture_off_tip") : t("capture_on_tip")}
          aria-label={paused ? t("capture_off_tip") : t("capture_on_tip")}
          aria-pressed={!paused}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 3v8" />
            <path d="M6.6 6.6a8 8 0 1 0 10.8 0" />
          </svg>
        </button>
      )}
      {syncOn && (
        <button
          className={`gear ${syncing ? "spin" : ""}`}
          onClick={() =>
            invoke("sync_now")
              .then(() => flash(t("sync_done")))
              .catch(fail)
          }
          disabled={syncing}
          title={t("sync_btn_tip")}
          aria-label={t("sync_btn_tip")}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M20 11a8 8 0 0 0-14.3-4.5L4 8.5" />
            <path d="M4 4v4.5h4.5" />
            <path d="M4 13a8 8 0 0 0 14.3 4.5l1.7-2" />
            <path d="M20 20v-4.5h-4.5" />
          </svg>
        </button>
      )}
      {prefs.keep_open_after_paste && (
        <button className="gear" title={t("minimize")} aria-label={t("minimize")} onClick={() => invoke("minimize_window")}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M6 17h12" />
          </svg>
        </button>
      )}
      <button className="gear" title={t("settings")} onClick={openSettings} aria-label={t("settings")}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="3" />
          <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
        </svg>
      </button>
    </header>
  );

  const sidebar = !strip && !compact && (
    <nav className="side">
      <button className={`nav ${scope === "history" ? "on" : ""}`} onClick={() => setScope("history")}>
        <span>{t("history")}</span>
        <em>{ov.history}</em>
      </button>
      <button className={`nav ${scope === "pinned" ? "on" : ""}`} onClick={() => setScope("pinned")}>
        <span>{t("pinned")}</span>
        <em>{ov.pinned}</em>
      </button>
      <div className="h">
        <span>{t("folders")}</span>
        <button className="add" title={t("new_folder")} aria-label={t("new_folder")} onClick={() => setNewFolder("")}>+</button>
      </div>
      {ov.folders.map((f) => folderEntry(f, "nav"))}
      {newFolder !== null && newFolderInput(false)}
      <div className="spacer" />
      {scope === "history" && (
        <button className="nav quiet" onClick={() => act(() => invoke("clear_history"), t("toast_cleared"))}>
          {t("clear_history")}
        </button>
      )}
      {activeFolder && (
        <button
          className="nav quiet"
          onClick={() => {
            setScope("history");
            act(() => invoke("delete_folder", { id: activeFolder.id }), t("toast_folder_deleted"));
          }}
        >
          {t("delete_folder")}
        </button>
      )}
    </nav>
  );

  const empty = items.length === 0 && (
    <div className="empty">
      <strong>{query ? t("no_results") : t("empty_title")}</strong>
      <span>
        {query ? t("try_other") : scope === "history" ? t("empty_history") : t("empty_folder")}
      </span>
    </div>
  );

  const richBadge = (it: Item) => it.has_html && <span className="rich-badge">{t("rich_badge")}</span>;

  const rows = items.map((it, i) => (
    <div
      key={it.id}
      className={`clip ${i === sel ? "on" : ""}`}
      onMouseMove={() => i !== sel && setSel(i)}
      onClick={() => paste(it)}
      onContextMenu={(e) => openItemMenu(e, it)}
    >
      {it.kind === "image" ? (
        <img className="thumb" src={it.preview} alt="" />
      ) : (
        <span className="ico">{icon(it)}</span>
      )}
      <div className="txt">
        <div className={`main ${it.kind === "text" && looksLikeCode(it.text) ? "code" : ""}`}>
          {it.kind === "image"
            ? t("image_label", { meta: it.meta })
            : it.kind === "files"
              ? it.preview.split("\n").slice(0, 2).join(", ") + (it.preview.split("\n").length > 2 ? "…" : "")
              : it.preview.replace(/\s+/g, " ").trim()}
        </div>
        <div className="meta">
          {it.pinned && <span className="pin">{t("pinned_badge")}</span>}
          {it.source && <span>{it.source}</span>}
          <span>{ago(it.created_at)}</span>
          {it.kind !== "image" && <span>{metaText(it)}</span>}
          {richBadge(it)}
          {folderOf(it) && (
            <span className="chip">
              <i className="dot" style={{ background: folderOf(it)?.color }} />
              {folderOf(it)?.name}
            </span>
          )}
        </div>
      </div>
      {actions(it)}
    </div>
  ));

  const cards = items.map((it, i) => {
    const isCode = it.kind === "text" && looksLikeCode(it.text);
    return (
      <div
        key={it.id}
        className={`card ${i === sel ? "on" : ""} k-${it.kind}`}
        onMouseMove={() => i !== sel && setSel(i)}
        onClick={() => paste(it)}
        onContextMenu={(e) => openItemMenu(e, it)}
      >
        <div className="card-head">
          <span className="ico sm">{icon(it)}</span>
          <span className="src">{it.source || (it.kind === "image" ? "Image" : "Text")}</span>
          {it.pinned && <span className="star">★</span>}
          {actions(it)}
        </div>
        <div className="card-body">
          {it.kind === "image" ? (
            <img src={imageSrc(it)} alt="" onError={(e) => ((e.target as HTMLImageElement).src = it.preview)} />
          ) : it.kind === "link" ? (
            <div className="link-view">
              <strong>{host(it.text)}</strong>
              <span>{it.text.trim()}</span>
            </div>
          ) : (
            <p className={isCode ? "code" : ""}>{it.preview}</p>
          )}
        </div>
        <div className="card-foot">
          <span>{ago(it.created_at)}</span>
          <span>{metaText(it)}</span>
          {richBadge(it)}
          {folderOf(it) && (
            <span className="chip">
              <i className="dot" style={{ background: folderOf(it)?.color }} />
              {folderOf(it)?.name}
            </span>
          )}
        </div>
      </div>
    );
  });

  const itemMenuEntries = (it: Item) => {
    const entries: { label: string; run: () => void; danger?: boolean }[] = [
      { label: t("cm_paste"), run: () => paste(it) },
    ];
    if (it.kind === "text" || it.kind === "link") {
      if (it.has_html) entries.push({ label: t("cm_paste_rich"), run: () => paste(it, "rich") });
      entries.push({ label: t("cm_paste_plain"), run: () => paste(it, "plain") });
    }
    entries.push(
      { label: it.pinned ? t("cm_unpin") : t("cm_pin"), run: () => act(() => invoke("toggle_pin", { id: it.id })) },
      { label: t("cm_file"), run: () => setPicking(it) },
    );
    if (canEdit(it)) entries.push({ label: t("cm_edit"), run: () => setEditing(it) });
    entries.push({
      label: t("cm_delete"),
      danger: true,
      run: () => act(() => invoke("delete_item", { id: it.id }), t("toast_deleted")),
    });
    return entries;
  };

  const renderMenu = () => {
    if (!menu) return null;
    const left = Math.max(6, Math.min(menu.x, window.innerWidth - 250));
    const top = Math.max(6, Math.min(menu.y, window.innerHeight - (menu.kind === "folder" ? 270 : 260)));
    const close = () => setMenu(null);
    return (
      <div className="ctx-overlay" onMouseDown={close} onContextMenu={(e) => { e.preventDefault(); close(); }}>
        <div
          className="ctx glass"
          role="menu"
          style={{ left, top }}
          onMouseDown={(e) => e.stopPropagation()}
          onContextMenu={(e) => e.preventDefault()}
        >
          {menu.kind === "item" ? (
            itemMenuEntries(menu.item).map((en) => (
              <button
                key={en.label}
                role="menuitem"
                className={`ctx-item ${en.danger ? "danger" : ""}`}
                onClick={() => {
                  close();
                  en.run();
                }}
              >
                {en.label}
              </button>
            ))
          ) : (
            <>
              <div className="ctx-title">{t("fm_color")}</div>
              <div className="swatches">
                {PALETTE.map((c) => (
                  <button
                    key={c}
                    className={`swatch ${menu.folder.color.toUpperCase() === c ? "on" : ""}`}
                    style={{ background: c }}
                    aria-label={c}
                    title={c}
                    onClick={() => setColor(menu.folder, c)}
                  />
                ))}
              </div>
              <div className="hex-row">
                <i className="dot" style={{ background: /^#[0-9a-fA-F]{6}$/.test(hex) ? hex : "transparent" }} />
                <input
                  className="text"
                  value={hex}
                  aria-label={t("fm_hex")}
                  placeholder="#RRGGBB"
                  maxLength={7}
                  spellCheck={false}
                  onChange={(e) => setHex(e.target.value)}
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter" && /^#[0-9a-fA-F]{6}$/.test(hex)) setColor(menu.folder, hex);
                    if (e.key === "Escape") close();
                  }}
                />
              </div>
              <div className="ctx-sep" />
              <button
                role="menuitem"
                className="ctx-item"
                onClick={() => {
                  close();
                  setRenaming({ id: menu.folder.id, value: menu.folder.name });
                }}
              >
                {t("fm_rename")}
              </button>
              <button
                role="menuitem"
                className="ctx-item danger"
                onClick={() => {
                  const f = menu.folder;
                  close();
                  if (scope === `folder:${f.id}`) setScope("history");
                  act(() => invoke("delete_folder", { id: f.id }), t("toast_folder_deleted"));
                }}
              >
                {t("fm_delete")}
              </button>
            </>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className={`shell layout-${layout}`} onKeyDown={onKey}>
      <div className="glass window">
        {layout === "popup" && (
          <div className="dragbar" data-tauri-drag-region title="">
            <span />
          </div>
        )}
        {settingsOpen ? (
          <Settings
            prefs={prefs}
            t={t}
            onClose={closeSettings}
            onDirty={(d) => {
              settingsDirty.current = d;
            }}
            onSaved={async (p) => {
              await invoke("set_settings", { settings: p });
              await loadSettings();
            }}
          />
        ) : (
          <>
            {header}
            <div className="body">
              {sidebar}
              <main
                className={`list ${strip ? "cards" : ""}`}
                ref={listRef}
                onWheel={(e) => {
                  if (horizontal && listRef.current) listRef.current.scrollLeft += e.deltaY;
                }}
              >
                {empty}
                {strip ? cards : rows}
              </main>
            </div>
          </>
        )}

        {editing && (
          <Editor
            id={editing.id}
            text={editing.text}
            t={t}
            onCancel={() => {
              setEditing(null);
              searchRef.current?.focus();
            }}
            onSave={async (text, html) => {
              setEditing(null);
              await act(() => invoke("update_item", { id: editing.id, text, html }), t("toast_edited"));
              searchRef.current?.focus();
            }}
          />
        )}

        {picking && (
          <div className="overlay" onClick={() => setPicking(null)}>
            <div className="glass dialog" onClick={(e) => e.stopPropagation()}>
              <h2>{t("file_title")}</h2>
              <div className="picklist">
                {ov.folders.map((f) => (
                  <button
                    key={f.id}
                    className="nav"
                    onClick={async () => {
                      const it = picking;
                      setPicking(null);
                      await act(() => invoke("move_item", { id: it.id, folderId: f.id }), t("toast_filed", { name: f.name }));
                    }}
                  >
                    <span><i className="dot" style={{ background: f.color }} />{f.name}</span>
                  </button>
                ))}
                {ov.folders.length === 0 && <p className="hint">{t("create_folder_first")}</p>}
                {picking.folder_id && (
                  <button
                    className="nav quiet"
                    onClick={async () => {
                      const it = picking;
                      setPicking(null);
                      await act(() => invoke("move_item", { id: it.id, folderId: null }));
                    }}
                  >
                    {t("remove_from_folder")}
                  </button>
                )}
              </div>
            </div>
          </div>
        )}

        {renderMenu()}
        {toast && <div className="toast" role="status">{toast}</div>}
      </div>
    </div>
  );
}
