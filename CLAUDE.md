# EditPDF — Guide de développement

Application de bureau Windows légère d'édition avancée de fichiers PDF (**Tauri v2 + Rust + TypeScript + Vite**).

## Architecture
- **Frontend (`src/`)** : TypeScript strict, `pdfjs-dist` (rendu canvas avec `isEvalSupported: false`), aucun chemin système manipulé dans la WebView.
  - `src/main.ts` : orchestration UI, calques interactifs, raccourcis clavier.
  - `src/history.ts` : pile d'historique Annuler / Rétablir (`Ctrl+Z` / `Ctrl+Y`).
  - `src/pages_utils.ts` : fonctions pures utilitaires (plages de pages, ordre, tailles, robustesse mot de passe).
  - `src/types.ts` : contrats IPC partagés avec Rust.
- **Backend (`src-tauri/src/`)** :
  - `lib.rs` : commandes Tauri `async fn` sur `spawn_blocking`, dialogues natifs, sessions document en mémoire, transfert binaire `tauri::ipc::Response`.
  - `path_registry.rs` : registre d'identifiants opaques CSPRNG 128 bits, séparation des rôles (lecture seule / document actif / cible `.pdf` / dossier split), mots de passe conservés uniquement côté Rust.
  - `pdf_engine.rs` : moteur PDF (`lopdf 0.48`), suppression réelle des opérateurs texte, formulaires AcroForm, encodage UTF-16BE / PDFDocEncoding, chiffrement AES-256, fusion/extraction/découpage, annotations, écriture atomique avec `sync_all`.

## Règles de sécurité
- **CSP stricte** dans `src-tauri/tauri.conf.json`, pas de `dialog:default` côté WebView.
- **Jamais d'`innerHTML` avec des données issues d'un PDF** : utiliser `createElement` + `textContent`.
- **Jamais de chemin disque accepté depuis la WebView** : passer par les jetons opaques de `PathRegistry`.
- **Jamais de `fs::remove_file` sur la cible avant `fs::rename`**.

## Commandes
```powershell
npm test                  # Tests unitaires TypeScript (Vitest)
npm run build             # Vérification TypeScript + build Vite
cd src-tauri; cargo test  # Tests unitaires et d'intégration Rust
npm run tauri dev         # Lancement en développement (port 1425)
npm run tauri build       # Build installeur Windows (NSIS)
```
