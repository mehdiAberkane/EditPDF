# EditPDF

Application de bureau Windows légère d'édition avancée de fichiers PDF (**Tauri v2 + Rust + TypeScript**).

## Fonctionnalités
- **Édition de texte existant in-place** : cliquez sur n'importe quel bloc de texte dans le PDF pour le modifier (texte, taille, couleur, couleur de masquage) avec réécriture dans le PDF via `lopdf`.
- **Ajout de texte libre** : insérez de nouveaux blocs de texte multi-lignes n'importe où sur une page.
- **Formulaires PDF (AcroForm)** : détection automatique des champs (texte, cases à cocher, boutons radio, listes déroulantes), remplissage interactif directement sur la page et sauvegarde dans le PDF (`/V`, `/AS`, `/NeedAppearances`).
- **Manipulation de pages** : vignettes latérales réorganisables par glisser-déposer (`drag & drop`) ou boutons `↑`/`↓`, rotation (`+90°`) et suppression de pages.
- **Fusion, extraction et découpage** : fusion de plusieurs PDF (en conservant les ressources héritées et champs AcroForm), extraction d'une sélection de pages (`1-3, 5, 8-`) vers un nouveau PDF ou découpage d'un fichier par page.
- **Annotations & signatures** : surlignage translucide (`/BM /Multiply`), dessin vectoriel à main levée, insertion d'images (`PNG`, `JPG`, `WebP`) et pad de signature manuscrite sur fond transparent (`/SMask`).
- **Optimisation & sécurité (AES-256)** : compression FlateDecode, nettoyage des objets inutilisés (`prune_objects`), édition/effacement des métadonnées, ouverture des PDF chiffrés et protection par mot de passe **AES-256** avec permissions granulaires.

## Lancer en développement
```powershell
npm install
npm run tauri dev
```

## Compiler l'exécutable Windows
```powershell
npm run tauri build
```
