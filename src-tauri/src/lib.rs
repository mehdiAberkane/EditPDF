mod path_registry;
mod pdf_engine;
mod signature_store;

use base64::Engine as _;
use path_registry::{
    suggested_pdf_filename, validate_pdf_file_path, PathRegistry, PickedFileInfo, PickedFolderInfo,
};
use pdf_engine::{
    apply_page_tool_to_session, estimate_compression_sizes, extract_pages_from_doc,
    merge_pdf_documents, open_document_session, save_document_from_session, CompressionEstimate,
    DrawingOp, EncryptionPermissionsInfo, FormFieldInfo, FormFieldUpdate, HighlightOp, ImageOp,
    MergeSource, OpenDocumentSession, PageOperation, PageToolAction, PdfMetadata,
    PdfSecurityOptions, RedactionOp, SavePdfRequest, TextEditOp,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::ipc::Response;
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, PhysicalPosition, PhysicalSize, State, Window,
    WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WindowGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

#[derive(Default)]
struct RegistryState {
    registry: Mutex<PathRegistry>,
    sessions: Mutex<HashMap<String, OpenDocumentSession>>,
    startup_doc: Mutex<Option<PickedFileInfo>>,
    window_geom: Mutex<Option<WindowGeometry>>,
    busy: AtomicBool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRecentEntry {
    path: String,
    opened_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecentFileInfo {
    pub id: String,
    pub file_name: String,
    pub opened_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
struct DroppedImagePayload {
    file_name: String,
    mime: String,
    data_base64: String,
}

const MAX_RECENT_FILES: usize = 10;
const MAX_DROPPED_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Vérifie qu'un chemin est un fichier ordinaire contenant l'en-tête `%PDF-` dans ses 1024 premiers octets (EDI-29).
fn validate_pdf_header_and_regular_file(path: &Path) -> Result<(), String> {
    let meta =
        fs::metadata(path).map_err(|_| "Fichier introuvable ou inaccessible.".to_string())?;
    if !meta.is_file() {
        return Err("Seuls les fichiers ordinaires sont acceptés.".to_string());
    }
    let mut file =
        fs::File::open(path).map_err(|e| format!("Impossible d'ouvrir le fichier: {e}"))?;
    let mut head = [0u8; 1024];
    let n = file
        .read(&mut head)
        .map_err(|e| format!("Lecture impossible: {e}"))?;
    let slice = &head[..n];
    if !slice.windows(5).any(|w| w == b"%PDF-") {
        return Err("Ce fichier ne possède pas d'en-tête PDF valide (%PDF-).".to_string());
    }
    Ok(())
}

fn recents_file_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_local_data_dir().ok()?;
    let _ = fs::create_dir_all(&dir);
    Some(dir.join("recents.json"))
}

fn record_recent_file(app: &AppHandle, path: &Path) {
    let Some(store_path) = recents_file_path(app) else {
        return;
    };
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path_str = canonical.to_string_lossy().to_string();
    let mut entries: Vec<StoredRecentEntry> = fs::read_to_string(&store_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    entries.retain(|e| !e.path.eq_ignore_ascii_case(&path_str));
    entries.insert(
        0,
        StoredRecentEntry {
            path: path_str,
            opened_at_ms: now_unix_ms(),
        },
    );
    entries.truncate(MAX_RECENT_FILES);
    if let Ok(json) = serde_json::to_string_pretty(&entries) {
        let _ = fs::write(store_path, json);
    }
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
    #[serde(default)]
    pub redactions: Vec<RedactionOp>,
    pub form_updates: Vec<FormFieldUpdate>,
    pub page_ops: Option<PageOperation>,
    pub metadata: Option<PdfMetadata>,
    #[serde(default)]
    pub clear_metadata: bool,
    #[serde(default)]
    pub sanitize_document: bool,
    #[serde(default)]
    pub create_backup: bool,
    pub compress: bool,
    pub optimize: bool,
    #[serde(default)]
    pub image_preset: Option<String>,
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
    app: AppHandle,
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

    let (session, summary) = tauri::async_runtime::spawn_blocking(move || {
        open_document_session(&path_str, pwd_clone.as_deref())
    })
    .await
    .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    let active_info = {
        let mut reg = lock_registry(&state)?;
        let info = reg.register_active_doc(path.clone())?;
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
    record_recent_file(&app, &path);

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
    app: AppHandle,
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
        redactions: request.redactions,
        form_updates: request.form_updates,
        page_ops: request.page_ops,
        metadata: request.metadata,
        clear_metadata: request.clear_metadata,
        sanitize_document: request.sanitize_document,
        create_backup: request.create_backup,
        compress: request.compress,
        optimize: request.optimize,
        image_preset: request.image_preset,
        security: request.security,
    };

    let (next_session, summary, previous_size_bytes, warnings) =
        tauri::async_runtime::spawn_blocking(move || {
            let session = match existing_session {
                Some(s) => s,
                None => {
                    open_document_session(&engine_req.source_path, source_password.as_deref())?.0
                }
            };
            save_document_from_session(&session, engine_req)
        })
        .await
        .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    let active_info = {
        let mut reg = lock_registry(&state)?;
        let info = reg.register_active_doc(output_path.clone())?;
        if summary.is_encrypted {
            reg.set_password(&info.id, next_password.or_else(|| Some(String::new())));
        } else {
            reg.set_password(&info.id, None);
        }
        info
    };
    record_recent_file(&app, &output_path);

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
            None => {
                open_document_session(&src_str, source_password.as_deref())?
                    .0
                    .doc
            }
        };
        extract_pages_from_doc(
            &doc,
            &src_str,
            &ranges,
            &mode_clone,
            &tgt_str,
            |cur, tot| {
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
            },
        )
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

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrontendPageToolAction {
    InsertBlank {
        after_page: u32,
    },
    Duplicate {
        page_number: u32,
    },
    InsertImagePage {
        after_page: u32,
        pixel_width: u32,
        pixel_height: u32,
        rgb_base64: String,
        #[serde(default)]
        jpeg_base64: Option<String>,
    },
    InsertPdfPages {
        after_page: u32,
        source_doc_id: String,
        ranges: String,
    },
    CropOrResize {
        ranges: String,
        margin_left: f32,
        margin_bottom: f32,
        margin_right: f32,
        margin_top: f32,
        resize_preset: String,
    },
    DecoratePages {
        ranges: String,
        header: String,
        footer: String,
        watermark: String,
        page_numbers: bool,
    },
}

#[tauri::command]
async fn apply_page_tool(
    doc_id: String,
    action: FrontendPageToolAction,
    state: State<'_, RegistryState>,
) -> Result<FrontendPdfPayload, String> {
    let _guard = BusyGuard::acquire(&state.busy)?;
    let (file_name, engine_action) = {
        let reg = lock_registry(&state)?;
        let cur_path = reg.resolve_writable_doc(&doc_id)?;
        let fname = cur_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "document.pdf".to_string());
        let act = match action {
            FrontendPageToolAction::InsertBlank { after_page } => {
                PageToolAction::InsertBlank { after_page }
            }
            FrontendPageToolAction::Duplicate { page_number } => {
                PageToolAction::Duplicate { page_number }
            }
            FrontendPageToolAction::InsertImagePage {
                after_page,
                pixel_width,
                pixel_height,
                rgb_base64,
                jpeg_base64,
            } => PageToolAction::InsertImagePage {
                after_page,
                pixel_width,
                pixel_height,
                rgb_base64,
                jpeg_base64,
            },
            FrontendPageToolAction::InsertPdfPages {
                after_page,
                source_doc_id,
                ranges,
            } => {
                let sp = reg.resolve_read(&source_doc_id)?;
                let spwd = reg.get_password(&source_doc_id);
                PageToolAction::InsertPdfPages {
                    after_page,
                    source_path: sp.to_string_lossy().to_string(),
                    source_password: spwd,
                    ranges,
                }
            }
            FrontendPageToolAction::CropOrResize {
                ranges,
                margin_left,
                margin_bottom,
                margin_right,
                margin_top,
                resize_preset,
            } => PageToolAction::CropOrResize {
                ranges,
                margin_left,
                margin_bottom,
                margin_right,
                margin_top,
                resize_preset,
            },
            FrontendPageToolAction::DecoratePages {
                ranges,
                header,
                footer,
                watermark,
                page_numbers,
            } => PageToolAction::DecoratePages {
                ranges,
                header,
                footer,
                watermark,
                page_numbers,
            },
        };
        (fname, act)
    };

    let existing_session = {
        let sessions = lock_sessions(&state)?;
        sessions
            .get(&doc_id)
            .cloned()
            .ok_or_else(|| "Session document introuvable.".to_string())?
    };

    let (next_session, summary) = tauri::async_runtime::spawn_blocking(move || {
        apply_page_tool_to_session(&existing_session, engine_action, file_name)
    })
    .await
    .map_err(|e| format!("Erreur interne de tâche: {e}"))??;

    {
        let mut sessions = lock_sessions(&state)?;
        sessions.insert(doc_id.clone(), next_session);
    }

    Ok(FrontendPdfPayload {
        doc_id,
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
fn estimate_compression(
    doc_id: String,
    state: State<'_, RegistryState>,
) -> Result<CompressionEstimate, String> {
    let sessions = lock_sessions(&state)?;
    let session = sessions
        .get(&doc_id)
        .ok_or_else(|| "Document non chargé en mémoire.".to_string())?;
    Ok(estimate_compression_sizes(session))
}

#[tauri::command]
fn take_startup_file(state: State<'_, RegistryState>) -> Result<Option<PickedFileInfo>, String> {
    let mut guard = state
        .startup_doc
        .lock()
        .map_err(|_| "Verrou interne indisponible".to_string())?;
    Ok(guard.take())
}

#[tauri::command]
fn list_recent_files(
    app: AppHandle,
    state: State<'_, RegistryState>,
) -> Result<Vec<RecentFileInfo>, String> {
    let Some(store_path) = recents_file_path(&app) else {
        return Ok(Vec::new());
    };
    let entries: Vec<StoredRecentEntry> = fs::read_to_string(&store_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut reg = lock_registry(&state)?;
    let mut out = Vec::new();
    for entry in entries.into_iter().take(MAX_RECENT_FILES) {
        let p = PathBuf::from(&entry.path);
        if validate_pdf_header_and_regular_file(&p).is_ok() {
            if let Ok(info) = reg.register_active_doc(p) {
                out.push(RecentFileInfo {
                    id: info.id,
                    file_name: info.file_name,
                    opened_at_ms: entry.opened_at_ms,
                });
            }
        }
    }
    Ok(out)
}

fn signatures_file_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "Dossier de données local introuvable.".to_string())?;
    let _ = fs::create_dir_all(&dir);
    Ok(dir.join("signatures.dpapi"))
}

#[tauri::command]
fn list_saved_signatures(app: AppHandle) -> Result<Vec<signature_store::SavedSignature>, String> {
    let path = signatures_file_path(&app)?;
    signature_store::load_signatures(&path)
}

#[tauri::command]
fn save_signature_item(
    app: AppHandle,
    name: String,
    png_data_url: String,
) -> Result<Vec<signature_store::SavedSignature>, String> {
    if !png_data_url.starts_with("data:image/png;base64,") || png_data_url.len() > 2 * 1024 * 1024 {
        return Err("Signature PNG invalide ou trop volumineuse.".to_string());
    }
    let path = signatures_file_path(&app)?;
    let mut list = signature_store::load_signatures(&path).unwrap_or_default();
    let clean_name = if name.trim().is_empty() {
        format!("Signature {}", list.len() + 1)
    } else {
        name.trim().to_string()
    };
    list.push(signature_store::SavedSignature {
        id: format!("sig_{}", now_unix_ms()),
        name: clean_name,
        png_data_url,
    });
    if list.len() > 20 {
        list.drain(0..list.len() - 20);
    }
    signature_store::save_signatures(&path, &list)?;
    Ok(list)
}

#[tauri::command]
fn delete_signature_item(
    app: AppHandle,
    id: String,
) -> Result<Vec<signature_store::SavedSignature>, String> {
    let path = signatures_file_path(&app)?;
    let mut list = signature_store::load_signatures(&path).unwrap_or_default();
    list.retain(|s| s.id != id);
    signature_store::save_signatures(&path, &list)?;
    Ok(list)
}

#[tauri::command]
fn clear_recent_files(app: AppHandle) -> Result<(), String> {
    if let Some(store_path) = recents_file_path(&app) {
        let _ = fs::remove_file(store_path);
    }
    Ok(())
}

fn handle_dropped_paths(window: &Window, paths: Vec<PathBuf>) {
    let state = window.state::<RegistryState>();
    let mut pdf_infos: Vec<PickedFileInfo> = Vec::new();
    let mut image_candidate: Option<(PathBuf, &'static str)> = None;

    for p in paths {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "pdf" {
            if validate_pdf_header_and_regular_file(&p).is_ok() {
                if let Ok(mut reg) = state.registry.lock() {
                    if let Ok(info) = reg.register_active_doc(p) {
                        pdf_infos.push(info);
                    }
                }
            }
        } else if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
            && image_candidate.is_none()
        {
            let mime = match ext.as_str() {
                "png" => "image/png",
                "webp" => "image/webp",
                _ => "image/jpeg",
            };
            if let Ok(meta) = fs::metadata(&p) {
                if meta.is_file() && meta.len() <= MAX_DROPPED_IMAGE_BYTES {
                    image_candidate = Some((p, mime));
                }
            }
        }
    }

    if pdf_infos.len() == 1 {
        let _ = window.emit("editpdf:drop-pdf", &pdf_infos[0]);
    } else if pdf_infos.len() >= 2 {
        let _ = window.emit("editpdf:drop-merge-pdfs", &pdf_infos);
    } else if let Some((img_path, mime)) = image_candidate {
        if let Ok(bytes) = fs::read(&img_path) {
            let file_name = img_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "image".to_string());
            let payload = DroppedImagePayload {
                file_name,
                mime: mime.to_string(),
                data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            };
            let _ = window.emit("editpdf:drop-image", payload);
        }
    }
}

fn window_state_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_local_data_dir().ok()?;
    let _ = fs::create_dir_all(&dir);
    Some(dir.join("window_state.json"))
}

fn is_rect_visible_on_monitors(
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    monitors: &[(i32, i32, u32, u32)],
) -> bool {
    if w < 400 || h < 300 || monitors.is_empty() {
        return false;
    }
    let rx2 = x.saturating_add(w as i32);
    let ry2 = y.saturating_add(h as i32);
    monitors.iter().any(|&(mx, my, mw, mh)| {
        let mx2 = mx.saturating_add(mw as i32);
        let my2 = my.saturating_add(mh as i32);
        let overlap_w = rx2.min(mx2) - x.max(mx);
        let overlap_h = ry2.min(my2) - y.max(my);
        overlap_w >= 120 && overlap_h >= 80
    })
}

fn restore_window_geometry(app: &AppHandle) {
    let Some(path) = window_state_path(app) else {
        return;
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(geom) = serde_json::from_str::<WindowGeometry>(&raw) else {
        return;
    };
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    let monitors: Vec<(i32, i32, u32, u32)> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let p = m.position();
            let s = m.size();
            (p.x, p.y, s.width, s.height)
        })
        .collect();

    if is_rect_visible_on_monitors(geom.x, geom.y, geom.width, geom.height, &monitors) {
        let _ = window.set_size(PhysicalSize::new(geom.width, geom.height));
        let _ = window.set_position(PhysicalPosition::new(geom.x, geom.y));
    }
    if geom.maximized {
        let _ = window.maximize();
    }
    if let Ok(mut guard) = app.state::<RegistryState>().window_geom.lock() {
        *guard = Some(geom);
    }
}

fn update_and_optionally_save_window_geometry(window: &Window, persist: bool) {
    if window.label() != "main" {
        return;
    }
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let state = window.state::<RegistryState>();
    let snapshot = {
        let Ok(mut guard) = state.window_geom.lock() else {
            return;
        };
        if maximized {
            if let Some(prev) = guard.as_mut() {
                prev.maximized = true;
            } else if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                *guard = Some(WindowGeometry {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                    maximized: true,
                });
            }
        } else if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
            // Sur Windows, une fenêtre minimisée peut remonter (-32000, -32000) avant is_minimized
            if pos.x > -16000 && pos.y > -16000 && size.width >= 400 && size.height >= 300 {
                *guard = Some(WindowGeometry {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                    maximized: false,
                });
            }
        }
        guard.clone()
    };

    if persist {
        if let (Some(geom), Some(path)) = (snapshot, window_state_path(window.app_handle())) {
            if let Ok(json) = serde_json::to_string_pretty(&geom) {
                let _ = fs::write(path, json);
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(RegistryState::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Restaure la dernière position et taille de fenêtre enregistrées
            restore_window_geometry(app.handle());

            // Ouverture via argument CLI / « Ouvrir avec EditPDF » (EDI-29)
            for arg in std::env::args_os().skip(1) {
                let p = PathBuf::from(arg);
                if validate_pdf_header_and_regular_file(&p).is_ok() {
                    let state = app.state::<RegistryState>();
                    let registered = state
                        .registry
                        .lock()
                        .ok()
                        .and_then(|mut reg| reg.register_active_doc(p).ok());
                    if let Some(info) = registered {
                        if let Ok(mut startup) = state.startup_doc.lock() {
                            *startup = Some(info);
                        }
                        break;
                    }
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                handle_dropped_paths(window, paths.clone());
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                update_and_optionally_save_window_geometry(window, false);
            }
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
                update_and_optionally_save_window_geometry(window, true);
            }
            _ => {}
        })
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
            extract_pages,
            apply_page_tool,
            estimate_compression,
            take_startup_file,
            list_recent_files,
            clear_recent_files,
            list_saved_signatures,
            save_signature_item,
            delete_signature_item
        ])
        .run(tauri::generate_context!())
        .expect("Erreur lors du lancement d'EditPDF");
}

#[cfg(test)]
mod lib_tests {
    use super::*;

    #[test]
    fn test_validate_pdf_header_rejects_non_pdf_and_dirs() {
        let dir = std::env::temp_dir().join("editpdf_header_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert!(validate_pdf_header_and_regular_file(&dir).is_err());

        let fake = dir.join("fake.pdf");
        fs::write(&fake, b"NOT A PDF FILE").unwrap();
        assert!(validate_pdf_header_and_regular_file(&fake).is_err());

        let ok = dir.join("ok.pdf");
        fs::write(&ok, b"%PDF-1.7\n%%EOF").unwrap();
        assert!(validate_pdf_header_and_regular_file(&ok).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_window_geometry_visibility_and_serde() {
        let monitors = vec![(0, 0, 1920, 1080)];
        assert!(is_rect_visible_on_monitors(100, 100, 1280, 840, &monitors));
        assert!(!is_rect_visible_on_monitors(
            3000, 100, 1280, 840, &monitors
        ));
        assert!(!is_rect_visible_on_monitors(100, 100, 200, 200, &monitors));

        let g = WindowGeometry {
            x: 120,
            y: 80,
            width: 1400,
            height: 900,
            maximized: true,
        };
        let json = serde_json::to_string(&g).unwrap();
        let parsed: WindowGeometry = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, g);
    }
}
