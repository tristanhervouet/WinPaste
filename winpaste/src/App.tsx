import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import Settings, { Prefs, DEFAULT_PREFS } from "./Settings";
import Editor from "./Editor";
import { checkForUpdate, onUpdateFound, pendingUpdate } from "./updater";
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
  title: string;
};
type Folder = {
  id: string;
  name: string;
  color: string;
  count: number;
  parent_id: string | null;
  inherits: boolean;
};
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

const SIDE_MIN = 140;
const SIDE_MAX = 360;
const SIDE_DEFAULT = 188;
const SIDE_KEY = "winpaste.sidebar";
const clampSide = (w: number) =>
  Math.round(Math.max(SIDE_MIN, Math.min(w, SIDE_MAX, Math.max(SIDE_MIN, window.innerWidth * 0.5))));
const savedSide = () => {
  const n = Number(localStorage.getItem(SIDE_KEY));
  return n ? clampSide(n) : SIDE_DEFAULT;
};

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
  const [adding, setAdding] = useState(false);
  // Détail d'une image ou d'une liste de fichiers (pas de texte à modifier : seulement le titre).
  const [viewing, setViewing] = useState<Item | null>(null);
  const [viewTitle, setViewTitle] = useState("");
  const clickTimer = useRef<number | undefined>(undefined);
  const [picking, setPicking] = useState<Item | null>(null);
  const [newFolder, setNewFolder] = useState<string | null>(null);
  // Dossier parent du sous-dossier en cours de création (null : dossier de premier niveau).
  const [newFolderParent, setNewFolderParent] = useState<string | null>(null);
  const [moving, setMoving] = useState<Folder | null>(null);
  const [sideW, setSideW] = useState(savedSide);
  const sideDrag = useRef<{ x: number; w: number } | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [hex, setHex] = useState("");
  const [toast, setToast] = useState("");
  // Aperçu agrandi d'une image survolée : position (en pixels de la fenêtre) calculée au survol.
  const [peek, setPeek] = useState<{ it: Item; left: number; top: number; above: boolean } | null>(null);
  const peekTimer = useRef<number | undefined>(undefined);
  // La liste change (recherche, dossier, nouvel élément) : l'aperçu n'a plus de raison d'être.
  useEffect(() => {
    window.clearTimeout(peekTimer.current);
    setPeek(null);
  }, [items, scope]);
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

  useEffect(() => {
    if (scope.startsWith("folder:") && !ov.folders.some((f) => `folder:${f.id}` === scope)) {
      setScope("history");
    }
  }, [ov.folders, scope]);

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

  // Mise à jour trouvée : point orange sur l'icône de la zone de notification + bandeau cliquable.
  const [updateVersion, setUpdateVersion] = useState(pendingUpdate()?.version ?? "");
  const [bannerHidden, setBannerHidden] = useState(false);
  const [installing, setInstalling] = useState(false);
  const installNow = async () => {
    const u = pendingUpdate();
    if (!u) return;
    setInstalling(true);
    try {
      await u.downloadAndInstall();
      await invoke("restart_app");
    } catch (e) {
      setInstalling(false);
      flash(`${t("update_error")} ${String(e)}`, 6000);
    }
  };

  const flash = (m: string, ms = 1600) => {
    setToast(m);
    window.setTimeout(() => setToast(""), ms);
  };

  // Vérifie les mises à jour au démarrage puis toutes les heures. Toute découverte (y compris
  // via « Rechercher » dans les réglages) allume le point orange et le bandeau.
  useEffect(() => {
    let told = "";
    const off = onUpdateFound((u) => {
      setUpdateVersion(u.version);
      invoke("set_update_badge", { on: true }).catch(() => {});
      if (u.version !== told) {
        told = u.version;
        setBannerHidden(false);
      }
    });
    const run = () =>
      checkForUpdate().catch(() => {
        /* hors ligne ou dépôt injoignable : on réessaiera plus tard */
      });
    const first = window.setTimeout(run, 15_000);
    const every = window.setInterval(run, 3600 * 1000);
    return () => {
      off();
      window.clearTimeout(first);
      window.clearInterval(every);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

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

  // Texte, lien : éditeur complet. Image, fichiers : détail avec titre modifiable.
  const openItem = (it: Item) => {
    if (canEdit(it)) setEditing(it);
    else {
      setViewTitle(it.title);
      setViewing(it);
    }
  };

  // Un clic colle l'élément ; un double-clic l'ouvre. Le collage attend donc un instant
  // pour savoir si un second clic suit.
  const clickItem = (e: React.MouseEvent, it: Item) => {
    window.clearTimeout(clickTimer.current);
    if (e.detail > 1) {
      openItem(it);
      return;
    }
    clickTimer.current = window.setTimeout(() => paste(it), 220);
  };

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
    if (settingsOpen || editing || adding || viewing) return;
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
      if (current) openItem(current);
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
    const parentId = newFolderParent;
    setNewFolder(null);
    setNewFolderParent(null);
    if (!name) return;
    // Un sous-dossier reprend la couleur de son parent ; le Rust ignore la couleur dans ce cas.
    const topLevel = ov.folders.filter((f) => !f.parent_id).length;
    const color = PALETTE[topLevel % PALETTE.length];
    await act(() => invoke("create_folder", { name, color, parentId }));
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
  const folderLabel = (f: Folder) => {
    const parent = f.parent_id ? ov.folders.find((p) => p.id === f.parent_id) : undefined;
    return parent ? `${parent.name} › ${f.name}` : f.name;
  };
  const hidePeek = () => {
    window.clearTimeout(peekTimer.current);
    setPeek(null);
  };
  // Les textes trop longs pour la ligne ont aussi droit à un aperçu (un extrait plus long).
  const peekable = (it: Item) =>
    it.kind === "image" || ((it.kind === "text" || it.kind === "link") && (it.text.length > 40 || it.text.includes("\n")));
  const peekProps = (it: Item) =>
    prefs.image_preview && peekable(it)
      ? {
          onMouseEnter: (e: React.MouseEvent<HTMLElement>) => {
            const r = e.currentTarget.getBoundingClientRect();
            window.clearTimeout(peekTimer.current);
            peekTimer.current = window.setTimeout(() => {
              // Sous la ligne ; au-dessus s'il n'y a pas assez de place.
              const img = it.kind === "image";
              const w = img ? 280 : Math.min(380, window.innerWidth - 16);
              const room = img ? 270 : 220;
              const above = r.bottom + room > window.innerHeight && r.top > room + 10;
              setPeek({ it, left: Math.max(8, Math.min(r.left + 8, window.innerWidth - w - 8)), top: above ? r.top - 4 : r.bottom + 4, above });
            }, 1000);
          },
          onMouseLeave: hidePeek,
        }
      : { onMouseEnter: hidePeek };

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
        className={`nav ${on ? "on" : ""} ${f.parent_id ? "sub" : ""}`}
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
        className={`chip-btn ${on ? "on" : ""} ${f.parent_id ? "sub" : ""}`}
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

  // Chaque dossier est suivi de ses sous-dossiers ; le champ de saisie d'un nouveau
  // sous-dossier s'affiche à la fin du groupe de son parent.
  const folderList = (variant: "nav" | "chip") =>
    ov.folders.map((f, i) => {
      const next = ov.folders[i + 1];
      const group = f.parent_id ?? f.id;
      const endsGroup = !next || (next.parent_id ?? next.id) !== group;
      return (
        <Fragment key={f.id}>
          {folderEntry(f, variant)}
          {endsGroup && newFolder !== null && newFolderParent === group && newFolderInput(variant === "chip")}
        </Fragment>
      );
    });

  const startNewFolder = (parent: string | null) => {
    setNewFolderParent(parent);
    setNewFolder("");
  };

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
          {folderList("chip")}
          {newFolder !== null && newFolderParent === null ? (
            newFolderInput(true)
          ) : (
            <button className="add" title={t("new_folder")} aria-label={t("new_folder")} onClick={() => startNewFolder(null)}>+</button>
          )}
        </div>
      )}
      {activeFolder && (
        <button
          className="gear"
          onClick={() => setAdding(true)}
          title={t("add_item_tip", { name: activeFolder.name })}
          aria-label={t("add_item_tip", { name: activeFolder.name })}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 5v14M5 12h14" />
          </svg>
        </button>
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
        <button className="add" title={t("new_folder")} aria-label={t("new_folder")} onClick={() => startNewFolder(null)}>+</button>
      </div>
      {folderList("nav")}
      {newFolder !== null && newFolderParent === null && newFolderInput(false)}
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
      {activeFolder && !query && (
        <button className="btn" onClick={() => setAdding(true)}>
          {t("add_item")}
        </button>
      )}
    </div>
  );

  const richBadge = (it: Item) => it.has_html && <span className="rich-badge">{t("rich_badge")}</span>;

  const rows = items.map((it, i) => (
    <div
      key={it.id}
      className={`clip ${i === sel ? "on" : ""}`}
      {...peekProps(it)}
      onMouseMove={() => i !== sel && setSel(i)}
      onClick={(e) => clickItem(e, it)}
      onContextMenu={(e) => openItemMenu(e, it)}
    >
      {it.kind === "image" ? (
        <img className="thumb" src={it.preview} alt="" />
      ) : (
        <span className="ico">{icon(it)}</span>
      )}
      <div className="txt">
        <div className={`main ${it.kind === "text" && looksLikeCode(it.text) ? "code" : ""}`}>
          {it.title
            ? it.title
            : it.kind === "image"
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
              {folderOf(it) && folderLabel(folderOf(it)!)}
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
        onClick={(e) => clickItem(e, it)}
        onContextMenu={(e) => openItemMenu(e, it)}
      >
        <div className="card-head">
          <span className="ico sm">{icon(it)}</span>
          <span className="src">{it.source || (it.kind === "image" ? "Image" : "Text")}</span>
          {it.pinned && <span className="star">★</span>}
          {actions(it)}
        </div>
        <div className="card-body">
          {it.title ? (
            <p className="ttl">{it.title}</p>
          ) : it.kind === "image" ? (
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
              {folderOf(it) && folderLabel(folderOf(it)!)}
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
    entries.push({ label: t("cm_edit"), run: () => openItem(it) });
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
    const top = Math.max(6, Math.min(menu.y, window.innerHeight - (menu.kind === "folder" ? 380 : 260)));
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
              {menu.folder.parent_id && !menu.folder.inherits && (
                <button role="menuitem" className="ctx-item" onClick={() => setColor(menu.folder, "")}>
                  {t("fm_inherit")}
                </button>
              )}
              <div className="ctx-sep" />
              {!menu.folder.parent_id && (
                <button
                  role="menuitem"
                  className="ctx-item"
                  onClick={() => {
                    const id = menu.folder.id;
                    close();
                    startNewFolder(id);
                  }}
                >
                  {t("fm_new_sub")}
                </button>
              )}
              <button
                role="menuitem"
                className="ctx-item"
                onClick={() => {
                  const f = menu.folder;
                  close();
                  setMoving(f);
                }}
              >
                {t("fm_move")}
              </button>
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
        {layout === "popup" && !settingsOpen && (
          <div className="dragbar" data-tauri-drag-region title="">
            <span />
          </div>
        )}
        {updateVersion && !bannerHidden && !settingsOpen && (
          <div className="update-banner" role="status">
            <i className="update-dot" aria-hidden="true" />
            <span className="update-text">{t("update_banner", { v: updateVersion })}</span>
            <button className="update-go" onClick={installNow} disabled={installing}>
              {installing ? t("update_installing") : t("update_banner_action")}
            </button>
            {!installing && (
              <button className="update-x" onClick={() => setBannerHidden(true)} title={t("update_dismiss")} aria-label={t("update_dismiss")}>
                ×
              </button>
            )}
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
            <div className="body" style={{ "--side-w": `${sideW}px` } as React.CSSProperties}>
              {sidebar}
              {sidebar && (
                <div
                  className="resizer"
                  role="separator"
                  aria-orientation="vertical"
                  aria-label={t("resize_side")}
                  title={t("resize_side")}
                  aria-valuemin={SIDE_MIN}
                  aria-valuemax={SIDE_MAX}
                  aria-valuenow={sideW}
                  tabIndex={0}
                  onPointerDown={(e) => {
                    e.preventDefault();
                    e.currentTarget.setPointerCapture(e.pointerId);
                    sideDrag.current = { x: e.clientX, w: sideW };
                  }}
                  onPointerMove={(e) => {
                    if (sideDrag.current) setSideW(clampSide(sideDrag.current.w + e.clientX - sideDrag.current.x));
                  }}
                  onPointerUp={() => {
                    sideDrag.current = null;
                    localStorage.setItem(SIDE_KEY, String(sideW));
                  }}
                  onDoubleClick={() => {
                    setSideW(SIDE_DEFAULT);
                    localStorage.setItem(SIDE_KEY, String(SIDE_DEFAULT));
                  }}
                  onKeyDown={(e) => {
                    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
                    e.preventDefault();
                    e.stopPropagation();
                    const w = clampSide(sideW + (e.key === "ArrowRight" ? 16 : -16));
                    setSideW(w);
                    localStorage.setItem(SIDE_KEY, String(w));
                  }}
                />
              )}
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

        {adding && activeFolder && (
          <Editor
            id={null}
            title={t("add_title", { name: activeFolder.name })}
            text=""
            initialTitle=""
            t={t}
            onCancel={() => {
              setAdding(false);
              searchRef.current?.focus();
            }}
            onSave={async (text, html, title) => {
              const folderId = activeFolder.id;
              setAdding(false);
              await act(() => invoke("add_item", { text: text ?? "", html: html ?? "", title, folderId }), t("toast_added"));
              searchRef.current?.focus();
            }}
          />
        )}

        {editing && (
          <Editor
            id={editing.id}
            text={editing.text}
            initialTitle={editing.title}
            t={t}
            onCancel={() => {
              setEditing(null);
              searchRef.current?.focus();
            }}
            onSave={async (text, html, title) => {
              const it = editing;
              setEditing(null);
              await act(
                () =>
                  text === null
                    ? invoke("set_item_title", { id: it.id, title })
                    : invoke("update_item", { id: it.id, text, html: html ?? "", title }),
                t("toast_edited"),
              );
              searchRef.current?.focus();
            }}
          />
        )}

        {viewing && (
          <div className="overlay" onClick={() => setViewing(null)}>
            <div
              className="glass dialog edit"
              onClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === "Escape") setViewing(null);
              }}
            >
              <h2>{t("view_title")}</h2>
              <input
                className="text title-input"
                autoFocus
                value={viewTitle}
                maxLength={200}
                placeholder={t("title_ph")}
                aria-label={t("title_label")}
                onChange={(e) => setViewTitle(e.target.value)}
                spellCheck={false}
              />
              {viewing.kind === "image" ? (
                <div className="view-media">
                  <img src={imageSrc(viewing)} alt="" onError={(e) => ((e.target as HTMLImageElement).src = viewing.preview)} />
                  <span className="hint">{viewing.meta}</span>
                </div>
              ) : (
                <div className="view-files">
                  <strong>{t("view_files")}</strong>
                  <pre>{viewing.text || viewing.preview}</pre>
                </div>
              )}
              <div className="row">
                <button className="btn ghost" onClick={() => setViewing(null)}>{t("close")}</button>
                <button
                  className="btn"
                  disabled={viewTitle.trim() === viewing.title.trim()}
                  onClick={async () => {
                    const it = viewing;
                    setViewing(null);
                    await act(() => invoke("set_item_title", { id: it.id, title: viewTitle }), t("toast_edited"));
                  }}
                >
                  {t("save")}
                </button>
              </div>
            </div>
          </div>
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
                    <span><i className="dot" style={{ background: f.color }} />{f.parent_id ? folderLabel(f) : f.name}</span>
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

        {moving && (
          <div className="overlay" onClick={() => setMoving(null)}>
            <div className="glass dialog" onClick={(e) => e.stopPropagation()}>
              <h2>{t("move_title", { name: moving.name })}</h2>
              <div className="picklist">
                {ov.folders
                  .filter((f) => !f.parent_id && f.id !== moving.id && f.id !== moving.parent_id)
                  .map((f) => (
                    <button
                      key={f.id}
                      className="nav"
                      onClick={async () => {
                        const m = moving;
                        setMoving(null);
                        await act(() => invoke("move_folder", { id: m.id, parentId: f.id }));
                      }}
                    >
                      <span><i className="dot" style={{ background: f.color }} />{f.name}</span>
                    </button>
                  ))}
                {moving.parent_id && (
                  <button
                    className="nav quiet"
                    onClick={async () => {
                      const m = moving;
                      setMoving(null);
                      await act(() => invoke("move_folder", { id: m.id, parentId: null }));
                    }}
                  >
                    {t("move_top")}
                  </button>
                )}
                {!moving.parent_id && ov.folders.filter((f) => !f.parent_id && f.id !== moving.id).length === 0 && (
                  <p className="hint">{t("move_none")}</p>
                )}
              </div>
            </div>
          </div>
        )}

        {renderMenu()}
        {peek && prefs.image_preview && (
          <div className="peek" style={{ left: peek.left, top: peek.top, transform: peek.above ? "translateY(-100%)" : undefined }} aria-hidden="true">
            {peek.it.kind === "image" ? (
              <>
                <img src={imageSrc(peek.it)} alt="" onError={(e) => ((e.target as HTMLImageElement).src = peek.it.preview)} />
                <span>{peek.it.meta}</span>
              </>
            ) : (
              <p className="peek-text">{peek.it.text.length > 700 ? `${peek.it.text.slice(0, 700).trimEnd()}…` : peek.it.text}</p>
            )}
          </div>
        )}
        {toast && <div className="toast" role="status">{toast}</div>}
      </div>
    </div>
  );
}
