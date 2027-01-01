# WinPaste

A clipboard manager for Windows: searchable history, folders, editing, and encrypted sync between your PCs.

Built with [Tauri 2](https://tauri.app) (Rust + WebView2), React 19 and TypeScript. The interface is available in English and French and follows your Windows language.

<p align="center">
  <img src="docs/images/history.png" alt="WinPaste history with images, code, links, files and colored folders" width="860">
</p>

<p align="center">
  <a href="../../releases/latest/download/WinPaste-setup.exe">
    <img src="docs/images/download-button.svg" alt="Download WinPaste for Windows" width="360">
  </a>
</p>

## Features

### Find and paste

- **Clipboard history** of text, rich text (HTML), images, links and files, with the source application.
- **Fast search** across the whole history (SQLite FTS5).
- **Global shortcut** (`Alt+V` by default) to open the window; pick an item to paste it straight into the app you were using.
- **Rich or plain paste**: paste with formatting, or as plain text. `Shift+Enter` uses the other format.
- **Preview on hover**: rest the mouse on an item to see a larger image or a longer excerpt of the text.

### Organize

- **Folders and subfolders** (one level) with colors; pin the items you reuse.
- **Edit and create items**: double-click an item to view or edit it (plain or rich text), give it a title, or add an item by hand from inside a folder.
- **Automatic cleanup** of old history (6 months by default; pinned items and items in folders are kept).

### Make it yours

- **Flexible window**: floating popup, compact window next to the text cursor, or a bar docked to any screen edge. Optionally keep the window open after pasting, as a normal window with a taskbar entry.
- **Light and dark themes**, or follow Windows.
- **Copy, cut and paste notifications** (optional): a small “Copied”, “Cut” or “Pasted” label next to the text cursor.
- **Copy and paste sounds** (optional), with a separate switch for each.

### Stay in sync and up to date

- **Encrypted sync** between PCs through any cloud-synced folder (Google Drive, OneDrive, Dropbox desktop clients). Settings, folders and items follow you.
- **Built-in updates** from GitHub Releases: an orange dot on the tray icon and a banner tell you when a new version is ready.

## Screenshots

| Preview on hover | Folders and subfolders |
|---|---|
| <img src="docs/images/preview.png" alt="Enlarged preview of a copied image" width="420"> | <img src="docs/images/folders.png" alt="Folder view with a subfolder" width="420"> |
| **Dark theme** | **Copy notification** |
| <img src="docs/images/dark.png" alt="WinPaste history in the dark theme" width="420"> | <img src="docs/images/notification.png" alt="Copied notification next to the selected text" width="420"> |
| **Rich text editor with titles** | **Window layouts, theme and language** |
| <img src="docs/images/editor.png" alt="Item editor with title, plain and rich text tabs" width="420"> | <img src="docs/images/settings.png" alt="Settings: window layouts, theme and language" width="420"> |

<p align="center">
  <img src="docs/images/bar.png" alt="WinPaste docked as a bar at the bottom of the screen" width="860"><br>
  <b>Bottom bar layout</b>
</p>

The screenshots show the WinPaste interface with sample data.

## Install

1. Download `WinPaste_x.y.z_x64-setup.exe` from the [latest release](../../releases/latest).
2. Run it. WinPaste installs for the current user (no administrator rights) and starts in the system tray.
3. Press `Alt+V` to open it.

Once installed, WinPaste checks for new versions shortly after startup and then every hour, and you can update from **Settings → Updates**.

## Privacy

- Everything is stored locally in a SQLite database on your PC.
- Copies that password managers flag as sensitive (`ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`) are **not** recorded by default. An option lets you capture them anyway.
- Sync is off by default. When enabled, each device writes an encrypted snapshot (XChaCha20-Poly1305, key derived from your passphrase with Argon2) into the folder you choose. The key is kept on each PC with Windows DPAPI.
- Capture can be paused at any time.

## Sync

Pick a folder that your cloud client already syncs, choose a passphrase, and enable sync in **Settings**. Repeat on your other PCs with the same folder and passphrase. Changes are merged automatically (the most recent edit wins, deletions are propagated) and a file watcher picks up changes from other devices within seconds.

## Development

Requirements: Node.js, Rust (rustup), Visual Studio Build Tools with the "Desktop development with C++" workload, and WebView2 (included with Windows 11).

```powershell
cd winpaste
npm install
npm run tauri dev        # run in development
npm run tauri build      # NSIS installer in src-tauri/target/release/bundle/nsis/
cargo test --manifest-path src-tauri/Cargo.toml
```

Set the `WINPASTE_DATA_DIR` environment variable to run the app on a separate data folder (handy for demos, screenshots and tests without touching your real history).

See [HANDOFF.md](HANDOFF.md) for the architecture, key files and known pitfalls.

## Releasing

Releases are built by GitHub Actions and signed so the in-app updater can verify them.

1. Bump the version in `winpaste/src-tauri/tauri.conf.json`, `winpaste/src-tauri/Cargo.toml` and `winpaste/package.json`.
2. Commit, then push a tag: `git tag v0.2.1 && git push origin v0.2.1`.
3. The workflow in `.github/workflows/release.yml` builds the installer and publishes the release with `latest.json`.

The repository needs the secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (generated with `npx tauri signer generate`). Keep the private key out of the repository.

## Roadmap

- Android app (the sync format is designed for it).
- Direct sync through Google Drive / Microsoft Graph OAuth.
- Authenticode-signed installer.
