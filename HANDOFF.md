# WinPaste — note de reprise

Gestionnaire de presse-papier pour Windows : historique, dossiers, édition (texte brut / enrichi), recherche, synchronisation chiffrée. Le code de l'app est dans `winpaste/`. Le plan initial est dans `docs/plan-winpaste.html`.

## Démarrer sur un nouveau PC

Prérequis : Node.js, Rust (rustup), Visual Studio Build Tools (charge de travail « Développement Desktop en C++ »), WebView2 (déjà présent sous Windows 11).

```powershell
cd winpaste
npm install
npm run tauri dev      # lancement en développement
npm run tauri build    # installateur NSIS -> src-tauri/target/release/bundle/nsis/
cargo test --manifest-path src-tauri/Cargo.toml   # tests Rust
```

La première compilation Rust est longue (plusieurs minutes).

## Stack et décisions

- Tauri 2 (Rust + WebView2) et React 19 + TypeScript + Vite. Design « Aurora » : verre dépoli, accent teal `#0F766E`, halos pêche, menthe et ciel.
- Rust : rusqlite (SQLite WAL, FTS5), arboard et clipboard-win (texte, HTML, fichiers, images), `windows` (SendInput, focus, DPAPI), argon2 + chacha20poly1305 (chiffrement de la synchronisation).
- Plugins Tauri : global-shortcut, autostart, dialog, single-instance, opener.
- Suppressions logiques (`deleted`), fusion par `updated_at` (le plus récent gagne).
- Le hash SHA-256 se formate avec `db::sha_hex` (sha2 0.11 n'a pas `LowerHex`).

## Fichiers clés

| Fichier | Rôle |
|---|---|
| `src-tauri/src/lib.rs` | État de l'app, commandes Tauri, géométrie de fenêtre, tray, événements de fenêtre |
| `src-tauri/src/clip.rs` | Écoute du presse-papier, capture, écriture, collage (Ctrl+V simulé), suivi du focus |
| `src-tauri/src/db.rs` | Schéma SQLite, upsert, liste, purge, tests |
| `src-tauri/src/settings.rs` | Réglages (JSON), valeurs par défaut, migrations |
| `src-tauri/src/sync.rs` | Synchronisation par dossier cloud (+ 4 tests) |
| `src-tauri/src/i18n.rs` | Langue Windows, textes du tray |
| `src/App.tsx` | Interface principale (liste, dossiers, menus contextuels, modes de collage) |
| `src/Settings.tsx` | Réglages, garde « modifications non enregistrées » |
| `src/Editor.tsx`, `src/sanitize.ts` | Éditeur enrichi et liste blanche HTML |
| `src/i18n.ts` | Textes FR/EN. Les erreurs Rust sont renvoyées sous la forme `E:code` |
| `src-tauri/tauri.conf.json` | Fenêtre, bundle NSIS (`installerIcon`, hooks) |
| `src-tauri/installer-hooks.nsh` | Lance l'app après installation |
| `design/icons/` | Propositions d'icônes ; l'icône retenue est `icon-w-1024.png` (le W « Double V ») |

## Comportements à connaître

- Raccourci global par défaut : `Alt+Shift+V` (modifiable dans les réglages).
- Dispositions : popup (fenêtre redimensionnable et déplaçable, taille mémorisée jusqu'à la fermeture de l'app), compact (près du curseur), et barres en bas, en haut, à gauche ou à droite.
- La fenêtre se masque à la perte de focus, sauf pendant la première exécution, pendant l'ouverture des réglages, avec `hold_open`, ou si l'option « garder la fenêtre affichée après collage » est active. Dans ce dernier cas l'app apparaît dans la barre des tâches et peut être réduite.
- Actions sur un élément : Coller, Coller en texte brut, Épingler, Supprimer. « Ranger » et « Modifier » sont dans le clic droit.
- Couleur de dossier : clic droit, palette ou saisie `#RRGGBB`.
- Synchronisation : chaque appareil écrit son propre `devices/<id>.wps` chiffré, plus `blobs/` et `meta.json`, dans un dossier choisi (OneDrive, Google Drive ou Dropbox, via leur client de bureau) sous `WinPaste-Sync`. La clé est dérivée d'une phrase secrète (argon2) et conservée avec DPAPI (`sync.key`). Il n'y a pas encore d'API OAuth directe.

## Pièges rencontrés

- **Icône non mise à jour** : cargo met en cache l'icône intégrée à l'exécutable. Après un changement d'icône, faire `cargo clean -p winpaste` (et `--release`), puis reconstruire. L'icône de l'installateur vient de `bundle.windows.nsis.installerIcon`. Windows peut afficher l'ancienne icône en cache ; `ie4uinit.exe -show` la rafraîchit.
- **Ombre de fenêtre** : elle ajoute une bordure invisible qui fait déborder les barres ; elle n'est activée que pour popup et compact.
- **Arguments d'invoke** : les noms sont en camelCase côté JS (`folderId`).
- **Tests de l'interface** : lancer `npm run tauri dev` avec `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` permet de piloter l'interface via le protocole CDP. Les clics souris synthétiques sont peu fiables ; passer par le DOM ou `SetWindowPos`.
- **Raccourci utilisé pour les tests** : lire le vrai raccourci dans `settings.json` plutôt que de supposer la valeur par défaut.

## Idées non réalisées

- Application Android (le format de synchronisation est prévu pour).
- Synchronisation directe via OAuth Google Drive / Microsoft Graph.
- Installateur signé.
