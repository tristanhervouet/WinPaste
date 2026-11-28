# WinPaste — handoff notes

Windows clipboard manager: history, folders, editing (plain / rich text), search, encrypted sync. The app code lives in `winpaste/`. The original plan is in `docs/plan-winpaste.html` (French).

## Getting started on a new PC

Requirements: Node.js, Rust (rustup), Visual Studio Build Tools ("Desktop development with C++"), WebView2 (already on Windows 11).

```powershell
cd winpaste
npm install
npm run tauri dev      # development
npm run tauri build    # NSIS installer -> src-tauri/target/release/bundle/nsis/
cargo test --manifest-path src-tauri/Cargo.toml   # Rust tests
```

The first Rust build takes several minutes. Building the installer needs `TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) set, because updater artifacts are signed.

## Stack and decisions

- Tauri 2 (Rust + WebView2), React 19 + TypeScript + Vite. "Aurora" design: frosted glass, teal accent `#0F766E`, peach, mint and sky glows.
- Rust: rusqlite (SQLite WAL, FTS5), arboard and clipboard-win (text, HTML, files, images), `windows` (SendInput, focus, DPAPI), argon2 + chacha20poly1305 (sync encryption), notify (sync folder watcher).
- Tauri plugins: global-shortcut, autostart, dialog, single-instance, opener, updater.
- Soft deletes (`deleted`), merge by `updated_at` (most recent wins).
- Format SHA-256 with `db::sha_hex` (sha2 0.11 has no `LowerHex`).
- Snapshot format `v: 2` adds item titles and subfolders; peers older than v2 must not erase them.

## Key files

| File | Role |
|---|---|
| `src-tauri/src/lib.rs` | App state, Tauri commands, window geometry, tray, window events |
| `src-tauri/src/clip.rs` | Clipboard listener, capture, write, paste (simulated Ctrl+V), focus tracking, auto cleanup |
| `src-tauri/src/db.rs` | SQLite schema, upsert, list, prune, folder tree, tests |
| `src-tauri/src/settings.rs` | Settings (JSON), defaults, migrations, synced subset |
| `src-tauri/src/sync.rs` | Folder-based sync, watcher, merge (+ tests) |
| `src-tauri/src/i18n.rs` | Windows language, tray texts |
| `src/App.tsx` | Main UI (list, folder tree, context menus, paste modes) |
| `src/Settings.tsx` | Settings, "unsaved changes" guard, updates section |
| `src/Editor.tsx`, `src/sanitize.ts` | Rich editor and HTML allow-list |
| `src/updater.ts` | Update check shared by startup check and settings |
| `src/i18n.ts` | FR/EN strings. Rust errors are returned as `E:code` |
| `src-tauri/tauri.conf.json` | Window, NSIS bundle, updater endpoint and public key |
| `src-tauri/installer-hooks.nsh` | Starts the app after install |
| `.github/workflows/release.yml` | Builds and publishes a signed release on a `v*` tag |

## Behavior to know

- Default global shortcut: `Alt+V` (configurable).
- Layouts: popup (resizable, movable, size remembered), compact (near the cursor), and bars at the bottom, top, left or right.
- The window hides when it loses focus, except during first run, while settings are open, with `hold_open`, or when "keep window open after paste" is on. In that last case it is a normal window (not always on top) with a taskbar entry.
- Item actions: Paste, Paste as plain text, Pin, Delete. "Move to folder" and "Edit" are in the right-click menu. Double-click opens the editor.
- Folder color: right-click, palette or `#RRGGBB`. Subfolders (one level) inherit the parent color unless they have their own.
- Sync: each device writes its own encrypted `devices/<id>.wps`, plus `blobs/` and `meta.json`, under `WinPaste-Sync` in a cloud-synced folder. The key is derived from a passphrase (argon2) and kept with DPAPI (`sync.key`). There is no direct OAuth API yet.
- Capture ignores copies flagged by password managers unless "capture protected content" is on. History older than the cleanup delay (6 months by default) is soft-deleted, except pinned items and items in folders.

## Pitfalls

- **Stale icon**: cargo caches the icon embedded in the executable. After changing it, run `cargo clean -p winpaste` (and `--release`), then rebuild. The installer icon comes from `bundle.windows.nsis.installerIcon`. Windows may show a cached icon; `ie4uinit.exe -show` refreshes it.
- **Window shadow**: it adds an invisible border that makes bars overflow; it is only enabled for popup and compact.
- **Invoke arguments**: names are camelCase on the JS side (`folderId`).
- **UI testing**: run `npm run tauri dev` with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` to drive the UI over CDP. Synthetic mouse clicks are unreliable; use the DOM or `SetWindowPos`.
- **Test shortcut**: read the real shortcut from `settings.json` rather than assuming the default.
- **Updater key**: the private signing key must never be committed; if it is lost, no further update can be signed.

## Not done

- Android app (the sync format is designed for it).
- Direct sync through Google Drive / Microsoft Graph OAuth.
- Authenticode-signed installer.
