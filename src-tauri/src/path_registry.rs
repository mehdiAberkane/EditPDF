use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PickedFileInfo {
    pub id: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PickedFolderInfo {
    pub id: String,
    pub folder_name: String,
}

/// Vérifie qu'un chemin cible bien un fichier `.pdf` (et non un dossier ni une autre extension).
pub fn validate_pdf_file_path(path: &Path) -> Result<(), String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .unwrap_or("");
    if file_name.is_empty() || file_name == ".pdf" {
        return Err("Nom de fichier PDF invalide.".to_string());
    }
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    if !is_pdf {
        return Err("Seuls les fichiers portant l'extension .pdf sont autorisés.".to_string());
    }
    if path.is_dir() {
        return Err("Le chemin cible est un dossier et non un fichier .pdf.".to_string());
    }
    Ok(())
}

/// Vérifie qu'un chemin cible bien un dossier existant.
pub fn validate_split_directory(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err("Le dossier de destination choisi est introuvable ou invalide.".to_string());
    }
    Ok(())
}

fn generate_opaque_token(prefix: &str) -> Result<String, String> {
    let mut random_bytes = [0u8; 16];
    getrandom::fill(&mut random_bytes)
        .map_err(|e| format!("Impossible de générer un identifiant sécurisé: {e}"))?;
    let mut hex = String::with_capacity(prefix.len() + 1 + 32);
    hex.push_str(prefix);
    hex.push('_');
    for b in random_bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

fn display_file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.pdf".to_string())
}

/// Registre côté Rust des chemins explicitement choisis par l'utilisateur via les boîtes de dialogue natives.
/// L'interface WebView ne manipule jamais de chemins système : uniquement ces jetons opaques.
#[derive(Debug, Default)]
pub struct PathRegistry {
    /// Documents ouverts ou enregistrés par l'utilisateur (lecture + enregistrement sur place autorisés).
    active_docs: HashMap<String, PathBuf>,
    /// Fichiers choisis uniquement comme entrées secondaires de fusion (lecture seule).
    read_only_sources: HashMap<String, PathBuf>,
    /// Destinations `.pdf` choisies via une boîte « Enregistrer sous ».
    save_targets: HashMap<String, PathBuf>,
    /// Dossiers choisis via une boîte de sélection de dossier pour le découpage page par page.
    split_dirs: HashMap<String, PathBuf>,
    /// Index inverse pour réutiliser le même jeton lorsqu'un même document actif est réouvert.
    doc_by_path: HashMap<PathBuf, String>,
    /// Mots de passe d'ouverture conservés uniquement en mémoire Rust (jamais dans la WebView).
    doc_passwords: HashMap<String, String>,
}

impl PathRegistry {
    /// Enregistre un fichier `.pdf` existant choisi par l'utilisateur comme document actif.
    pub fn register_active_doc(&mut self, path: PathBuf) -> Result<PickedFileInfo, String> {
        validate_pdf_file_path(&path)?;
        if let Some(existing_id) = self.doc_by_path.get(&path) {
            return Ok(PickedFileInfo {
                id: existing_id.clone(),
                file_name: display_file_name(&path),
            });
        }
        let id = generate_opaque_token("doc")?;
        let file_name = display_file_name(&path);
        self.doc_by_path.insert(path.clone(), id.clone());
        self.active_docs.insert(id.clone(), path);
        Ok(PickedFileInfo { id, file_name })
    }

    /// Enregistre un fichier `.pdf` choisi pour être fusionné (lecture seule : ne permet pas `save_pdf`).
    pub fn register_read_only_source(&mut self, path: PathBuf) -> Result<PickedFileInfo, String> {
        validate_pdf_file_path(&path)?;
        if !path.is_file() {
            return Err("Le fichier PDF sélectionné est introuvable.".to_string());
        }
        let id = generate_opaque_token("src")?;
        let file_name = display_file_name(&path);
        self.read_only_sources.insert(id.clone(), path);
        Ok(PickedFileInfo { id, file_name })
    }

    /// Enregistre une destination d'écriture `.pdf` choisie dans une boîte « Enregistrer sous ».
    /// Si l'utilisateur n'a pas saisi d'extension, `.pdf` est ajouté ; toute autre extension est refusée.
    pub fn register_save_target(&mut self, mut path: PathBuf) -> Result<PickedFileInfo, String> {
        if path.is_dir() {
            return Err("Le chemin cible est un dossier et non un fichier .pdf.".to_string());
        }
        if path.extension().is_none() {
            path.set_extension("pdf");
        }
        validate_pdf_file_path(&path)?;
        let id = generate_opaque_token("out")?;
        let file_name = display_file_name(&path);
        self.save_targets.insert(id.clone(), path);
        Ok(PickedFileInfo { id, file_name })
    }

    /// Enregistre un dossier choisi par l'utilisateur pour le découpage page par page.
    pub fn register_split_dir(&mut self, path: PathBuf) -> Result<PickedFolderInfo, String> {
        validate_split_directory(&path)?;
        let id = generate_opaque_token("dir")?;
        let folder_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        self.split_dirs.insert(id.clone(), path);
        Ok(PickedFolderInfo { id, folder_name })
    }

    /// Résout un jeton pour lecture (`open_pdf`, sources de `merge_pdfs`, source de `extract_pages`).
    pub fn resolve_read(&self, id: &str) -> Result<PathBuf, String> {
        let path = self
            .active_docs
            .get(id)
            .or_else(|| self.read_only_sources.get(id))
            .cloned()
            .ok_or_else(|| "Accès refusé : identifiant de document non approuvé.".to_string())?;
        validate_pdf_file_path(&path)?;
        Ok(path)
    }

    /// Résout un jeton de document actif autorisé à être réenregistré sur place (`Ctrl+S`).
    pub fn resolve_writable_doc(&self, id: &str) -> Result<PathBuf, String> {
        let path = self
            .active_docs
            .get(id)
            .cloned()
            .ok_or_else(|| "Accès refusé : ce document n'est pas autorisé en écriture.".to_string())?;
        validate_pdf_file_path(&path)?;
        Ok(path)
    }

    /// Résout un jeton de destination « Enregistrer sous ».
    pub fn resolve_save_target(&self, id: &str) -> Result<PathBuf, String> {
        let path = self
            .save_targets
            .get(id)
            .cloned()
            .ok_or_else(|| {
                "Accès refusé : destination d'enregistrement non approuvée par boîte de dialogue."
                    .to_string()
            })?;
        validate_pdf_file_path(&path)?;
        Ok(path)
    }

    /// Enregistre ou efface le mot de passe d'ouverture associé à un document (côté Rust uniquement).
    pub fn set_password(&mut self, id: &str, password: Option<String>) {
        match password {
            Some(p) => {
                self.doc_passwords.insert(id.to_string(), p);
            }
            None => {
                self.doc_passwords.remove(id);
            }
        }
    }

    /// Récupère le mot de passe d'ouverture mémorisé côté Rust pour un document.
    pub fn get_password(&self, id: &str) -> Option<String> {
        self.doc_passwords.get(id).cloned()
    }

    /// Résout un jeton de dossier de découpage.
    pub fn resolve_split_dir(&self, id: &str) -> Result<PathBuf, String> {
        let path = self.split_dirs.get(id).cloned().ok_or_else(|| {
            "Accès refusé : dossier de destination non approuvé par boîte de dialogue.".to_string()
        })?;
        validate_split_directory(&path)?;
        Ok(path)
    }
}

/// Construit un nom de fichier `.pdf` suggéré sûr (sans séparateur de chemin) à partir d'un chemin source.
pub fn suggested_pdf_filename(base_path: &Path, suffix: &str) -> String {
    let raw_stem = base_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".to_string());
    let clean_stem: String = raw_stem
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let clean_suffix: String = suffix
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let stem = if clean_stem.trim().is_empty() {
        "document"
    } else {
        clean_stem.trim()
    };
    format!("{stem}{clean_suffix}.pdf")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rejects_unapproved_paths_and_non_pdf_extensions() {
        let mut reg = PathRegistry::default();
        let dir = std::env::temp_dir();

        // Un chemin brut passé comme identifiant est toujours refusé
        let forged = dir.join("secret.pdf").to_string_lossy().to_string();
        assert!(reg.resolve_read(&forged).is_err());
        assert!(reg.resolve_writable_doc(&forged).is_err());
        assert!(reg.resolve_save_target(&forged).is_err());
        assert!(reg.resolve_split_dir(&forged).is_err());

        // Toute extension autre que .pdf est refusée
        assert!(reg.register_active_doc(dir.join("payload.exe")).is_err());
        assert!(reg.register_save_target(dir.join("payload.bat")).is_err());
        assert!(reg.register_save_target(dir.join("script.js")).is_err());
        assert!(reg.register_save_target(dir.clone()).is_err());

        // Sans extension dans « Enregistrer sous », .pdf est ajouté automatiquement
        let auto_pdf = reg.register_save_target(dir.join("rapport_final")).unwrap();
        assert_eq!(auto_pdf.file_name, "rapport_final.pdf");
        assert!(reg
            .resolve_save_target(&auto_pdf.id)
            .unwrap()
            .ends_with("rapport_final.pdf"));
    }

    #[test]
    fn test_role_separation_between_read_only_active_and_targets() {
        let mut reg = PathRegistry::default();
        let dir = std::env::temp_dir().join("editpdf_registry_test");
        let _ = std::fs::create_dir_all(&dir);
        let src_file = dir.join("merge_input.pdf");
        std::fs::write(&src_file, b"%PDF-1.4\n").unwrap();

        let ro = reg.register_read_only_source(src_file.clone()).unwrap();
        assert!(reg.resolve_read(&ro.id).is_ok());
        // Une source de fusion ne peut PAS être écrasée via save_pdf ni utilisée comme save_target
        assert!(reg.resolve_writable_doc(&ro.id).is_err());
        assert!(reg.resolve_save_target(&ro.id).is_err());
        assert!(reg.resolve_split_dir(&ro.id).is_err());

        // Un dossier de split ne peut pas servir de cible fichier ni de source de lecture
        let split = reg.register_split_dir(dir.clone()).unwrap();
        assert!(reg.resolve_split_dir(&split.id).is_ok());
        assert!(reg.resolve_save_target(&split.id).is_err());
        assert!(reg.resolve_read(&split.id).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
