import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { getVersion } from "@tauri-apps/api/app";
import { LANGUAGES, errorText, type TFn } from "./i18n";
import { checkForUpdate, pendingUpdate } from "./updater";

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

  return (
    <div className="settings">
      <header className="settings-head">
        <h2>{t("settings")}</h2>
        <button className="btn ghost" onClick={requestClose}>{t("s_close")}</button>
      </header>

      <div className="settings-body">
        <section>
          <h3>{t("s_display")}</h3>
          <div className="layouts" role="radiogroup" aria-label={t("s_display")}>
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
          {strip && (
            <label className="field">
              <span>{draft.layout === "left" || draft.layout === "right" ? t("bar_width") : t("bar_height")}</span>
              <input
                type="range"
                min={240}
                max={600}
                step={10}
                value={draft.strip_size}
                onChange={(e) => set("strip_size", Number(e.target.value))}
              />
              <em>{draft.strip_size} px</em>
            </label>
          )}
          <div className="field">
            <span>{t("theme")}</span>
            {segment(draft.appearance, [["auto", t("th_auto")], ["light", t("th_light")], ["dark", t("th_dark")]], (v) =>
              set("appearance", v),
            )}
          </div>
          <div className="field">
            <span>{t("language")}</span>
            {segment(
              draft.language,
              [["auto", t("lang_auto")], ...Object.entries(LANGUAGES).map(([id, l]) => [id, l.label] as [string, string])],
              (v) => set("language", v),
            )}
          </div>
        </section>

        <section>
          <h3>{t("s_general")}</h3>
          <div className="field">
            <span>{t("shortcut")}</span>
            <button className={`shortcut ${capturing ? "cap" : ""}`} onClick={() => setCapturing(true)}>
              {capturing ? t("shortcut_capture") : draft.shortcut.replace(/\+/g, " + ")}
            </button>
          </div>
          <div className="field">
            <span>{t("default_paste")}</span>
            {segment(draft.default_paste, [["rich", t("tab_rich")], ["plain", t("tab_plain")]], (v) =>
              set("default_paste", v),
            )}
          </div>
          <p className="hint">{t("dp_hint")}</p>
          <label className="field">
            <span>{t("keep_open")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.keep_open_after_paste}
              onChange={(e) => set("keep_open_after_paste", e.target.checked)}
            />
          </label>
          <p className="hint">{t("keep_open_hint")}</p>
          <label className="field">
            <span>{t("show_capture")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.show_capture_toggle}
              onChange={(e) => set("show_capture_toggle", e.target.checked)}
            />
          </label>
          <p className="hint">{t("show_capture_hint")}</p>
          <label className="field">
            <span>{t("image_preview")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.image_preview}
              onChange={(e) => set("image_preview", e.target.checked)}
            />
          </label>
          <p className="hint">{t("image_preview_hint")}</p>
          <label className="field">
            <span>{t("sound_copy")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.sound_copy}
              onChange={(e) => set("sound_copy", e.target.checked)}
            />
          </label>
          <p className="hint">{t("sound_copy_hint")}</p>
          <label className="field">
            <span>{t("sound_paste")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.sound_paste}
              onChange={(e) => set("sound_paste", e.target.checked)}
            />
          </label>
          <p className="hint">{t("sound_paste_hint")}</p>
          <label className="field">
            <span>{t("notify_copy")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.notify_copy}
              onChange={(e) => set("notify_copy", e.target.checked)}
            />
          </label>
          <p className="hint">{t("notify_copy_hint")}</p>
          <label className="field">
            <span>{t("notify_paste")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.notify_paste}
              onChange={(e) => set("notify_paste", e.target.checked)}
            />
          </label>
          <p className="hint">{t("notify_paste_hint")}</p>
          <label className="field">
            <span>{t("autostart")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.autostart}
              onChange={(e) => set("autostart", e.target.checked)}
            />
          </label>
          <label className="field">
            <span>{t("max_items")}</span>
            <input
              type="number"
              min={50}
              max={10000}
              step={50}
              value={draft.max_items}
              onChange={(e) => set("max_items", Number(e.target.value))}
            />
          </label>
          <label className="field">
            <span>{t("auto_clean")}</span>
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
          </label>
          <p className="hint">{t("auto_clean_hint")}</p>
          <label className="field">
            <span>{t("capture_protected")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={draft.capture_protected}
              onChange={(e) => set("capture_protected", e.target.checked)}
            />
          </label>
          <p className="hint">{t("capture_protected_hint")}</p>
          <div className="field">
            <span>{t("history_label")}</span>
            <button
              className="btn ghost danger"
              onClick={async () => {
                await invoke("clear_history");
                setCleared(true);
              }}
            >
              {cleared ? t("history_cleared") : t("clear_history")}
            </button>
          </div>
          <p className="hint">{t("keep_hint")}</p>
        </section>

        <section>
          <h3>{t("sync_title")}</h3>
          {sync?.enabled ? (
            <>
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
              <p className="hint">{t("sync_info_on")}</p>
            </>
          ) : (
            <>
              <p className="hint">{t("sync_info_off")}</p>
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
            </>
          )}
        </section>

        <section>
          <h3>{t("update_title")}</h3>
          <p className="hint">{t("update_version", { v: version })}</p>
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
        </section>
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
