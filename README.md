# EditPDF

Application de bureau **Windows** légère, native et 100 % locale pour consulter et éditer des fichiers PDF — construite avec **Tauri v2 (Rust + WebView2)**, **TypeScript**, **Vite**, **pdf.js** et **lopdf**.

## Fonctionnalités

- **Édition de texte** : modification directe du texte existant (retrait réel des opérateurs texte sous-jacents), ajout de texte libre, 12 polices PDF standard (`Helvetica`, `Times`, `Courier` + Gras/Italique), texte pivoté et détection automatique de la police/orientation.
- **Formulaires PDF (AcroForm)** : remplissage des champs texte, cases à cocher, boutons radio et listes déroulantes.
- **Caviardage irréversible & nettoyage** : suppression effective du texte sous les zones caviardées avec contrôle post-enregistrement, recherche par mot ou préréglages (e-mails, téléphones, IBAN) et option *Nettoyer le document* (métadonnées Info/XMP, pièces jointes, signets, actions JavaScript, objets orphelins).
- **Pages** : réorganisation par glisser-déposer, sélection multiple (`Ctrl+clic` / `Maj+clic`), rotation ±90°, suppression, insertion de page blanche / image / pages d'un autre PDF, duplication, recadrage (`/CropBox`), redimensionnement A4/Letter, en-tête/pied de page/numérotation/filigrane, fusion, extraction, découpage et vue trieuse en grille.
- **Annotations, signatures & tampons** : surlignage, dessin à main levée, insertion d'images (PNG/JPG/WebP), bibliothèque de signatures manuscrites chiffrée localement via **Windows DPAPI**, action *Parapher tout*, import de scan avec suppression du fond blanc, tampons (`PAYÉ`, `APPROUVÉ`, `COPIE`, date du jour, texte libre) et formes simples (`✓`, `✗`, rectangle, flèche).
  > *Note : une signature manuscrite insérée comme image n'est pas une signature électronique certifiée (PAdES).*
- **Lecture confortable** : mode défilement continu virtualisé, recherche `Ctrl+F` multi-pages, zoom `Ctrl+molette` / ajustement largeur ou page entière, signets PDF (`getOutline`), raccourcis clavier (`T/A/F/H/D/R`, `Ctrl+Z`/`Ctrl+Y`), glisser-déposer et historique des fichiers récents.
- **Sécurité & optimisation** : chiffrement **AES-256** et permissions PDF, édition/vidage complet des métadonnées (Info + XMP), copie de sauvegarde `.bak.pdf`, écriture atomique, déduplication et rééchantillonnage JPEG parallèle (`rayon` + `image`) avec préréglages (*Sans perte* par défaut, *Impression 300 ppp*, *E-mail 150 ppp*, *Écran 96 ppp*).

## Sécurité par conception

- Traitement **100 % hors ligne** : aucun document n'est envoyé sur Internet.
- **CSP stricte** dans `src-tauri/tauri.conf.json`, aucun accès direct au système de fichiers ni aux dialogues depuis la WebView.
- **Jetons opaques CSPRNG 128 bits** (`PathRegistry` côté Rust) : aucun chemin disque ni mot de passe PDF n'est exposé ou accepté depuis le JavaScript.
- **Signatures enregistrées chiffrées avec Windows DPAPI** (`CryptProtectData` / `CryptUnprotectData`), jamais stockées dans `localStorage`.

## Prérequis & développement

- **Node.js** 20+ et **npm**
- **Rust** (toolchain stable) + outils de build Windows (Visual Studio Build Tools / WebView2)

```powershell
# Installer les dépendances frontend
npm install

# Lancer l'application en mode développement
npm run tauri dev

# Lancer les tests
npm test
cd src-tauri; cargo test

# Construire l'exécutable et l'installeur Windows (NSIS)
npm run tauri build
```

L'installeur généré se trouve dans `src-tauri/target/release/bundle/nsis/`.

## Licence

Ce projet est distribué sous licence [MIT](LICENSE).
