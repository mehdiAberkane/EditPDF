mod path_registry;
mod pdf_engine;

use path_registry::{
    suggested_pdf_filename, validate_pdf_file_path, PathRegistry, PickedFileInfo, PickedFolderInfo,
};
use pdf_engine::{
    extract_pages_from_doc, merge_pdf_documents, open_document_session, save_document_from_session,
    DrawingOp, EncryptionPermissionsInfo, FormFieldInfo, FormFieldUpdate, HighlightOp, ImageOp,
    MergeSource, OpenDocumentSession, PageOperation, PdfMetadata, PdfSecurityOptions,
    SavePdfRequest, TextEditOp,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State, Window};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

#[derive(Default)]
struct RegistryState {
    registry: Mutex<PathRegistry>,
    sessions: Mutex<HashMap<String, OpenDocumentSession>>,
    busy: AtomicBool,
}

struct BusyGuard<'a>(&'a AtomicBool);
impl<'a> BusyGuard<'a> {
    fn acquire(flag: &'a AtomicBool) -> Result<Self, String> {
        if flag.swap(true, Ordering::AcqRel) {
            return Err("Une opération est déjà en cours sur le document.".to_string());
        }
        Ok(Self(flag))
    }
}
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone, Serialize)]
struct ProgressPayload {
    stage: String,
    current: u32,
    total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendPdfPayload {
    pub doc_id: String,
    pub file_name: String,
    pub page_count: u32,
    pub file_size_bytes: u64,
    pub is_encrypted: bool,
    pub permissions: EncryptionPermissionsInfo,
    pub metadata: PdfMetadata,
    pub form_fields: Vec<FormFieldInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendSavePdfRequest {
    pub source_id: String,
    pub output_id: Option<String>,
    pub text_edits: Vec<TextEditOp>,
    #[serde(default)]
    pub highlights: Vec<HighlightOp>,
    #[serde(default)]
    pub drawings: Vec<DrawingOp>,
    #[serde(default)]
    pub images: Vec<ImageOp>,
    pub form_updates: Vec<FormFieldUpdate>,
    pub page_ops: Option<PageOperation>,
    pub metadata: Option<PdfMetadata>,
    #[serde(default)]
    pub clear_metadata: bool,
    #[serde(default)]
    pub create_backup: bool,
    pub compress: bool,
    pub optimize: bool,
    pub security: Option<PdfSecurityOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendSavePdfResult {
    pub doc_id: String,
    pub file_name: String,
    pub page_count: u32,
    pub file_size_bytes: u64,
    pub previous_size_bytes: u64,
    pub is_encrypted: bool,
    pub permissions: EncryptionPermissionsInfo,
    pub form_fields: Vec<FormFieldInfo>,
    pub metadata: PdfMetadata,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendMergeSource {
    pub doc_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendExtractResult {
    pub created_count: u32,
    pub page_count: u32,
    pub output_doc_id: Option<String>,
    pub output_file_name: Option<String>,
}

fn lock_registry<'a>(
    state: &'a State<'_, RegistryState>,
) -> Result<std::sync::MutexGuard<'a, PathRegistry>, String> {
    state
        .registry
        .lock()
        .map_err(|_| "Erreur interne : verrou du registre de fichiers corrompu.".to_string())
}

fn lock_sessions<'a>(
    state: &'a State<'_, RegistryState>,
) -> Result<std::sync::MutexGuard<'a, HashMap<String, OpenDocumentSession>>, String> {
    state
        .sessions
        .lock()
        .map_err(|_| "Erreur interne : verrou des sessions document corrompu.".to_string())
}

#[tauri::command]
async fn pick_open_pdf(
    window: Window,
    state: State<'_, RegistryState>,
) -> Result<Option<PickedFileInfo>, String> {
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Ouvrir un fichier PDF")
        .add_filter("Fichiers PDF", &["pdf"])
        .blocking_pick_file();

    let Some(fp) = picked else {
        return Ok(None);
    };
    let path = fp
        .into_path()
        .map_err(|e| format!("Chemin de fichier invalide: {e}"))?;
    validate_pdf_file_path(&path)?;
    if !path.is_file() {
        return Err("Le fichier PDF sélectionné est introuvable.".to_string());
    }

    let mut reg = lock_registry(&state)?;
    let info = reg.register_active_doc(path)?;
    Ok(Some(info))
}

#[tauri::command]
async fn pick_merge_pdfs(
    window: Window,
    state: State<'_, RegistryState>,
    title: Option<String>,
) -> Result<Vec<PickedFileInfo>, String> {
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(title.unwrap_or_else(|| "Sélectionner des fichiers PDF à fusionner".to_string()))
        .add_filter("Fichiers PDF", &["pdf"])
        .blocking_pick_files();

    let Some(files) = picked else {
        return Ok(Vec::new());
    };

    let mut reg = lock_registry(&state)?;
    let mut out = Vec::with_capacity(files.len());
    for fp in files {
        let path = fp
            .into_path()
            .map_err(|e| format!("Chemin de fichier invalide: {e}"))?;
        out.push(reg.register_read_only_source(path)?);
    }
    Ok(out)
}

#[tauri::command]
async fn pick_save_pdf(
    window: Window,
    state: State<'_, RegistryState>,
    base_doc_id: Option<String>,
    suffix: Option<String>,
    title: Option<String>,
) -> Result<Option<PickedFileInfo>, String> {
    let suggested = {
        let reg = lock_registry(&state)?;
        base_doc_id
            .as_deref()
            .and_then(|id| reg.resolve_read(id).ok())
    };

    let mut builder = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(title.unwrap_or_else(|| "Enregistrer le fichier PDF".to_string()))
        .add_filter("Fichier PDF", &["pdf"]);

    let suf = suffix.as_deref().unwrap_or("");
    if let Some(base_path) = &suggested {
        if let Some(parent) = base_path.parent() {
            if parent.is_dir() {
                builder = builder.set_directory(parent);
            }
        }
        builder = builder.set_file_name(suggested_pdf_filename(base_path, suf));
    } else {
        builder = builder.set_file_name(format!("document{suf}.pdf"));
    }

    let picked = builder.blocking_save_file();
    let Some(fp) = picked else {
        return Ok(None);
    };
    let path = fp
        .into_path()
        .map_err(|e| format!("Chemin de destination invalide: {e}"))?;

    let mut reg = lock_registry(&state)?;
    let info = reg.register_save_target(path)?;
    Ok(Some(info))
}

#[tauri::command]
async fn pick_split_folder(
    window: Window,
    state: State<'_, RegistryState>,
) -> Result<Option<PickedFolderInfo>, String> {
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Dossier où enregistrer les pages découpées")
        .blocking_pick_folder();

    let Some(fp) = picked else {
        return Ok(None);
    };
    let path = fp
        .into_path()
        .map_err(|e| format!("Dossier sélectionné invalide: {e}"))?;

    let mut reg = lock_registry(&state)?;
    let info = reg.register_split_dir(path)?;
    Ok(Some(info))
}

#[tauri::command]
async fn confirm_dialog(
    window: Window,
    message: String,
    title: String,
    ok_label: String,
    cancel_label: String,
    is_warning: bool,
) -> Result<bool, String> {
    let kind = if is_warning {
        MessageDialogKind::Warning
    } else {
        MessageDialogKind::Info
    };
    let confirmed = window
        .dialog()
        .message(message)
        .title(title)
        .parent(&window)
        .kind(kind)
        .buttons(MessageDialogButtons::OkCancelCustom(ok_label, cancel_label))
        .blocking_show();
    Ok(confirmed)
}

/// Renvoie les octets bruts du PDF ouvert (sans base64 ni sérialisation JSON) via `tauri::ipc::Response`.
#[tauri::command]
async fn get_pdf_bytes(
    doc_id: String,
    state: State<'_, RegistryState>,
) -> Result<Response, String> {
    let bytes = {
        let sessions = lock_sessions(&state)?;
        sessions
            .get(&doc_id)
            .map(|s| s.display_bytes.clone())
            .ok_or_else(|| "Session document introuvable ou expirée.".to_string())?
    };
    Ok(Response::new(bytes))
}

#[tauri::command]
async fn open_pdf(
    doc_id: String,
    password: Option<String>,
    state: State<'_, RegistryState>,
) -> Result<FrontendPdfPayload, String> {
    let _guard = BusyGuard::acquire(&state.busy)?;
    let path = {
        let reg = lock_registry(&state)?;
        reg.resolve_read(&doc_id)?
    };
    let path_str = path.to_string_lossy().to_string();
    let pwd_clone = password.clone();

    let (session, summary) =
        tauri::async_runtime::spawn_blocking(move || open_document_session(&path_str, pwd_clone.as_deref()))
            .await
            .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    let active_info = {
        let mut reg = lock_registry(&state)?;
        let info = reg.register_active_doc(path)?;
        if summary.is_encrypted {
            reg.set_password(&info.id, Some(password.unwrap_or_default()));
        } else {
            reg.set_password(&info.id, None);
        }
        info
    };

    {
        let mut sessions = lock_sessions(&state)?;
        sessions.insert(active_info.id.clone(), session);
    }

    Ok(FrontendPdfPayload {
        doc_id: active_info.id,
        file_name: summary.file_name,
        page_count: summary.page_count,
        file_size_bytes: summary.file_size_bytes,
        is_encrypted: summary.is_encrypted,
        permissions: summary.permissions,
        metadata: summary.metadata,
        form_fields: summary.form_fields,
    })
}

#[tauri::command]
async fn save_pdf(
    request: FrontendSavePdfRequest,
    state: State<'_, RegistryState>,
) -> Result<FrontendSavePdfResult, String> {
    let _guard = BusyGuard::acquire(&state.busy)?;
    let (source_path, output_path, source_password) = {
        let reg = lock_registry(&state)?;
        let src = reg.resolve_writable_doc(&request.source_id)?;
        let out = match &request.output_id {
            Some(out_id) => reg.resolve_save_target(out_id)?,
            None => src.clone(),
        };
        let pwd = reg.get_password(&request.source_id);
        (src, out, pwd)
    };

    let existing_session = {
        let sessions = lock_sessions(&state)?;
        sessions.get(&request.source_id).cloned()
    };

    let next_password = match request.security.as_ref().map(|s| s.mode.as_str()) {
        Some("protect") => {
            let sec = request.security.as_ref().unwrap();
            Some(if !sec.user_password.is_empty() {
                sec.user_password.clone()
            } else {
                String::new()
            })
        }
        Some("remove") => None,
        _ => source_password.clone(),
    };

    let engine_req = SavePdfRequest {
        source_path: source_path.to_string_lossy().to_string(),
        output_path: output_path.to_string_lossy().to_string(),
        source_password: source_password.clone(),
        text_edits: request.text_edits,
        highlights: request.highlights,
        drawings: request.drawings,
        images: request.images,
        form_updates: request.form_updates,
        page_ops: request.page_ops,
        metadata: request.metadata,
        clear_metadata: request.clear_metadata,
        create_backup: request.create_backup,
        compress: request.compress,
        optimize: request.optimize,
        security: request.security,
    };

    let (next_session, summary, previous_size_bytes, warnings) =
        tauri::async_runtime::spawn_blocking(move || {
            let session = match existing_session {
                Some(s) => s,
                None => open_document_session(&engine_req.source_path, source_password.as_deref())?.0,
            };
            save_document_from_session(&session, engine_req)
        })
        .await
        .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    let active_info = {
        let mut reg = lock_registry(&state)?;
        let info = reg.register_active_doc(output_path)?;
        if summary.is_encrypted {
            reg.set_password(&info.id, next_password.or_else(|| Some(String::new())));
        } else {
            reg.set_password(&info.id, None);
        }
        info
    };

    {
        let mut sessions = lock_sessions(&state)?;
        sessions.insert(active_info.id.clone(), next_session);
    }

    Ok(FrontendSavePdfResult {
        doc_id: active_info.id,
        file_name: summary.file_name,
        page_count: summary.page_count,
        file_size_bytes: summary.file_size_bytes,
        previous_size_bytes,
        is_encrypted: summary.is_encrypted,
        permissions: summary.permissions,
        form_fields: summary.form_fields,
        metadata: summary.metadata,
        warnings,
    })
}

#[tauri::command]
async fn merge_pdfs(
    app: AppHandle,
    sources: Vec<FrontendMergeSource>,
    output_id: String,
    state: State<'_, RegistryState>,
) -> Result<FrontendPdfPayload, String> {
    let _guard = BusyGuard::acquire(&state.busy)?;
    let (resolved_sources, output_path) = {
        let reg = lock_registry(&state)?;
        let mut list = Vec::with_capacity(sources.len());
        for src in sources {
            let p = reg.resolve_read(&src.doc_id)?;
            let pwd = reg.get_password(&src.doc_id);
            list.push(MergeSource {
                path: p.to_string_lossy().to_string(),
                password: pwd,
            });
        }
        let out = reg.resolve_save_target(&output_id)?;
        (list, out)
    };

    let out_str = output_path.to_string_lossy().to_string();
    let total = resolved_sources.len() as u32;
    let _ = app.emit(
        "editpdf:progress",
        ProgressPayload {
            stage: "Fusion des fichiers PDF…".to_string(),
            current: 0,
            total,
        },
    );

    let (session, summary) = tauri::async_runtime::spawn_blocking(move || {
        merge_pdf_documents(&resolved_sources, &out_str)?;
        open_document_session(&out_str, None)
    })
    .await
    .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    let _ = app.emit(
        "editpdf:progress",
        ProgressPayload {
            stage: "Fusion terminée".to_string(),
            current: total,
            total,
        },
    );

    let active_info = {
        let mut reg = lock_registry(&state)?;
        let info = reg.register_active_doc(output_path)?;
        reg.set_password(&info.id, None);
        info
    };

    {
        let mut sessions = lock_sessions(&state)?;
        sessions.insert(active_info.id.clone(), session);
    }

    Ok(FrontendPdfPayload {
        doc_id: active_info.id,
        file_name: summary.file_name,
        page_count: summary.page_count,
        file_size_bytes: summary.file_size_bytes,
        is_encrypted: summary.is_encrypted,
        permissions: summary.permissions,
        metadata: summary.metadata,
        form_fields: summary.form_fields,
    })
}

#[tauri::command]
async fn extract_pages(
    app: AppHandle,
    source_id: String,
    ranges: String,
    mode: String,
    target_id: String,
    state: State<'_, RegistryState>,
) -> Result<FrontendExtractResult, String> {
    let _guard = BusyGuard::acquire(&state.busy)?;
    let (source_path, target_path, source_password) = {
        let reg = lock_registry(&state)?;
        let src = reg.resolve_read(&source_id)?;
        let pwd = reg.get_password(&source_id);
        let tgt = if mode == "split" {
            reg.resolve_split_dir(&target_id)?
        } else {
            reg.resolve_save_target(&target_id)?
        };
        (src, tgt, pwd)
    };

    let cached_doc = {
        let sessions = lock_sessions(&state)?;
        sessions.get(&source_id).map(|s| s.doc.clone())
    };

    let src_str = source_path.to_string_lossy().to_string();
    let tgt_str = target_path.to_string_lossy().to_string();
    let mode_clone = mode.clone();
    let app_clone = app.clone();

    let res = tauri::async_runtime::spawn_blocking(move || {
        let doc = match cached_doc {
            Some(d) => d,
            None => open_document_session(&src_str, source_password.as_deref())?.0.doc,
        };
        extract_pages_from_doc(&doc, &src_str, &ranges, &mode_clone, &tgt_str, |cur, tot| {
            let _ = app_clone.emit(
                "editpdf:progress",
                ProgressPayload {
                    stage: if mode_clone == "split" {
                        format!("Découpage page {cur}/{tot}…")
                    } else {
                        "Extraction des pages…".to_string()
                    },
                    current: cur,
                    total: tot,
                },
            );
        })
    })
    .await
    .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    if mode == "split" {
        Ok(FrontendExtractResult {
            created_count: res.output_paths.len() as u32,
            page_count: res.page_count,
            output_doc_id: None,
            output_file_name: None,
        })
    } else {
        let info = {
            let mut reg = lock_registry(&state)?;
            reg.register_active_doc(target_path)?
        };
        Ok(FrontendExtractResult {
            created_count: 1,
            page_count: res.page_count,
            output_doc_id: Some(info.id),
            output_file_name: Some(info.file_name),
        })
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(RegistryState::default())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            pick_open_pdf,
            pick_merge_pdfs,
            pick_save_pdf,
            pick_split_folder,
            confirm_dialog,
            get_pdf_bytes,
            open_pdf,
            save_pdf,
            merge_pdfs,
            extract_pages
        ])
        .run(tauri::generate_context!())
        .expect("Erreur lors du lancement d'EditPDF");
}
