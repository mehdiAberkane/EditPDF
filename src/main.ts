import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import * as pdfjsLib from "pdfjs-dist";
import pdfWorkerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { UndoHistory } from "./history";
import { evaluatePasswordStrength, formatBytes } from "./pages_utils";
import type { PDFDocumentProxy, PDFPageProxy } from "pdfjs-dist/types/src/display/api";
type PageViewport = ReturnType<PDFPageProxy["getViewport"]>;
import type {
  DrawingOp,
  EditorMode,
  ExtractResult,
  FormFieldInfo,
  HighlightOp,
  ImageOp,
  PdfDocumentPayload,
  PdfMetadata,
  PickedFileInfo,
  PickedFolderInfo,
  SavePdfRequest,
  SavePdfResult,
  TextEditOp,
} from "./types";

pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;

// État global de l'application (aucun chemin système ni mot de passe en mémoire JS)
let currentDocId: string | null = null;
let currentIsEncrypted = false;
let currentFileSizeBytes = 0;
let currentFileName = "";
let isBusy = false;
let pdfDoc: PDFDocumentProxy | null = null;
let currentPage = 1;
let totalPages = 0;
let zoom = 1.25;
let mode: EditorMode = "edit-text";
let currentViewport: PageViewport | null = null;

let formFields: FormFieldInfo[] = [];
let modifiedFieldIds = new Set<string>();
let textEdits: TextEditOp[] = [];
let highlights: HighlightOp[] = [];
let drawings: DrawingOp[] = [];
let images: ImageOp[] = [];
let selectedEditId: string | null = null;
let selectedImageId: string | null = null;
let pageRotations: Record<number, number> = {};
let deletedPages = new Set<number>();
let pageOrder: number[] = [];
let draggedPageIndex: number | null = null;
let metadata: PdfMetadata = { title: "", author: "", subject: "", keywords: "" };
let metadataModified = false;
let clearMetadataRequested = false;

// Références DOM
const btnOpen = document.getElementById("btn-open") as HTMLButtonElement;
const btnOpenHero = document.getElementById("btn-open-hero") as HTMLButtonElement;
const btnSave = document.getElementById("btn-save") as HTMLButtonElement;
const btnSaveAs = document.getElementById("btn-save-as") as HTMLButtonElement;
const btnMerge = document.getElementById("btn-merge") as HTMLButtonElement;
const btnExtract = document.getElementById("btn-extract") as HTMLButtonElement;
const btnUndo = document.getElementById("btn-undo") as HTMLButtonElement;
const btnRedo = document.getElementById("btn-redo") as HTMLButtonElement;
const extractModal = document.getElementById("extract-modal") as HTMLDivElement;
const extractModalDesc = document.getElementById("extract-modal-desc") as HTMLParagraphElement;
const extractRangesInput = document.getElementById("extract-ranges") as HTMLInputElement;
const extractModalError = document.getElementById("extract-modal-error") as HTMLDivElement;
const extractCancelBtn = document.getElementById("extract-cancel") as HTMLButtonElement;
const extractSubmitBtn = document.getElementById("extract-submit") as HTMLButtonElement;
const btnZoomOut = document.getElementById("btn-zoom-out") as HTMLButtonElement;
const btnZoomIn = document.getElementById("btn-zoom-in") as HTMLButtonElement;
const btnPrevPage = document.getElementById("btn-prev-page") as HTMLButtonElement;
const btnNextPage = document.getElementById("btn-next-page") as HTMLButtonElement;
const zoomLabel = document.getElementById("zoom-label") as HTMLSpanElement;
const pageIndicator = document.getElementById("page-indicator") as HTMLSpanElement;
const pagesCountBadge = document.getElementById("pages-count-badge") as HTMLSpanElement;
const thumbnailsList = document.getElementById("thumbnails-list") as HTMLDivElement;

const emptyState = document.getElementById("empty-state") as HTMLDivElement;
const pageStage = document.getElementById("page-stage") as HTMLDivElement;
const pageWrapper = document.getElementById("page-wrapper") as HTMLDivElement;
const pdfCanvas = document.getElementById("pdf-canvas") as HTMLCanvasElement;
const highlightLayer = document.getElementById("highlight-layer") as HTMLDivElement;
const drawingLayer = document.getElementById("drawing-layer") as unknown as SVGSVGElement;
const imageLayer = document.getElementById("image-layer") as HTMLDivElement;
const textHitLayer = document.getElementById("text-hit-layer") as HTMLDivElement;
const textEditsLayer = document.getElementById("text-edits-layer") as HTMLDivElement;
const formLayer = document.getElementById("form-layer") as HTMLDivElement;

const btnInsertImage = document.getElementById("btn-insert-image") as HTMLButtonElement;
const btnOpenSignature = document.getElementById("btn-open-signature") as HTMLButtonElement;
const imageFileInput = document.getElementById("image-file-input") as HTMLInputElement;

const annotationToolsBox = document.getElementById("annotation-tools-box") as HTMLDivElement;
const annColorInput = document.getElementById("ann-color") as HTMLInputElement;
const annStrokeWidthInput = document.getElementById("ann-stroke-width") as HTMLInputElement;
const annOpacityInput = document.getElementById("ann-opacity") as HTMLInputElement;
const annWidthWrap = document.getElementById("ann-width-wrap") as HTMLLabelElement;
const annOpacityWrap = document.getElementById("ann-opacity-wrap") as HTMLLabelElement;

const signatureModal = document.getElementById("signature-modal") as HTMLDivElement;
const sigCanvas = document.getElementById("sig-canvas") as HTMLCanvasElement;
const sigClearBtn = document.getElementById("sig-clear") as HTMLButtonElement;
const sigCancelBtn = document.getElementById("sig-cancel") as HTMLButtonElement;
const sigInsertBtn = document.getElementById("sig-insert") as HTMLButtonElement;

const editsCountBadge = document.getElementById("edits-count") as HTMLSpanElement;
const formsCountBadge = document.getElementById("forms-count") as HTMLSpanElement;
const editsList = document.getElementById("edits-list") as HTMLDivElement;
const formsList = document.getElementById("forms-list") as HTMLDivElement;
const btnClearEdits = document.getElementById("btn-clear-edits") as HTMLButtonElement;

const selectedEditInspector = document.getElementById("selected-edit-inspector") as HTMLDivElement;
const inspText = document.getElementById("insp-text") as HTMLTextAreaElement;
const inspSize = document.getElementById("insp-size") as HTMLInputElement;
const inspColor = document.getElementById("insp-color") as HTMLInputElement;
const inspBg = document.getElementById("insp-bg") as HTMLInputElement;
const inspBgWrap = document.getElementById("insp-bg-wrap") as HTMLLabelElement;
const btnDeleteEdit = document.getElementById("btn-delete-edit") as HTMLButtonElement;

const metaTitle = document.getElementById("meta-title") as HTMLInputElement;
const metaAuthor = document.getElementById("meta-author") as HTMLInputElement;
const metaSubject = document.getElementById("meta-subject") as HTMLInputElement;
const metaKeywords = document.getElementById("meta-keywords") as HTMLInputElement;
const optCompress = document.getElementById("opt-compress") as HTMLInputElement;
const optOptimize = document.getElementById("opt-optimize") as HTMLInputElement;
const optBackup = document.getElementById("opt-backup") as HTMLInputElement;
const btnClearMeta = document.getElementById("btn-clear-meta") as HTMLButtonElement;
const docSizeEl = document.getElementById("doc-size") as HTMLElement;
const docLockBadge = document.getElementById("doc-lock-badge") as HTMLSpanElement;

const secMode = document.getElementById("sec-mode") as HTMLSelectElement;
const secProtectFields = document.getElementById("sec-protect-fields") as HTMLDivElement;
const secUserPwd = document.getElementById("sec-user-pwd") as HTMLInputElement;
const secPwdStrength = document.getElementById("sec-pwd-strength") as HTMLDivElement;
const secOwnerPwd = document.getElementById("sec-owner-pwd") as HTMLInputElement;
const permPrint = document.getElementById("perm-print") as HTMLInputElement;
const permCopy = document.getElementById("perm-copy") as HTMLInputElement;
const permModify = document.getElementById("perm-modify") as HTMLInputElement;
const permAnnotate = document.getElementById("perm-annotate") as HTMLInputElement;

const passwordModal = document.getElementById("password-modal") as HTMLDivElement;
const pwdModalDesc = document.getElementById("pwd-modal-desc") as HTMLParagraphElement;
const pwdModalInput = document.getElementById("pwd-modal-input") as HTMLInputElement;
const pwdModalError = document.getElementById("pwd-modal-error") as HTMLDivElement;
const pwdModalCancel = document.getElementById("pwd-modal-cancel") as HTMLButtonElement;
const pwdModalSubmit = document.getElementById("pwd-modal-submit") as HTMLButtonElement;

let pendingEncryptedDoc: PickedFileInfo | null = null;

const statusFile = document.getElementById("status-file") as HTMLSpanElement;
const statusMessage = document.getElementById("status-message") as HTMLSpanElement;
const warningBanner = document.getElementById("warning-banner") as HTMLDivElement;
const warningBannerText = document.getElementById("warning-banner-text") as HTMLSpanElement;
const warningBannerClose = document.getElementById("warning-banner-close") as HTMLButtonElement;

function showWarnings(warnings: string[]) {
  if (warnings.length === 0) {
    warningBanner.classList.add("hidden");
    warningBannerText.textContent = "";
    return;
  }
  warningBannerText.textContent = `⚠ ${warnings.join(" · ")}`;
  warningBanner.classList.remove("hidden");
}

function setStatus(msg: string) {
  statusMessage.textContent = msg;
}

function setBusy(busy: boolean) {
  isBusy = busy;
  btnOpen.disabled = busy;
  btnOpenHero.disabled = busy;
  btnMerge.disabled = busy;
  btnSave.disabled = busy || !currentDocId;
  btnSaveAs.disabled = busy || !currentDocId;
  btnExtract.disabled = busy || !currentDocId;
}

void listen<{ stage: string; current: number; total: number }>("editpdf:progress", (ev) => {
  const { stage, current, total } = ev.payload;
  setStatus(total > 1 ? `${stage} (${current}/${total})` : stage);
});

function uint8ArrayToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

interface EditorSnapshot {
  textEdits: TextEditOp[];
  highlights: HighlightOp[];
  drawings: DrawingOp[];
  images: ImageOp[];
  pageRotations: Record<number, number>;
  deletedPages: number[];
  pageOrder: number[];
  formStates: Array<{ id: string; value: string; checked: boolean }>;
  modifiedFieldIds: string[];
  metadata: PdfMetadata;
  metadataModified: boolean;
  clearMetadataRequested: boolean;
}

const undoHistory = new UndoHistory<EditorSnapshot>(100, 800);

function captureEditorSnapshot(): EditorSnapshot {
  return {
    textEdits: structuredClone(textEdits),
    highlights: structuredClone(highlights),
    drawings: structuredClone(drawings),
    images: structuredClone(images),
    pageRotations: { ...pageRotations },
    deletedPages: Array.from(deletedPages),
    pageOrder: [...pageOrder],
    formStates: formFields.map((f) => ({ id: f.id, value: f.value, checked: f.checked })),
    modifiedFieldIds: Array.from(modifiedFieldIds),
    metadata: {
      title: metaTitle.value,
      author: metaAuthor.value,
      subject: metaSubject.value,
      keywords: metaKeywords.value,
    },
    metadataModified,
    clearMetadataRequested,
  };
}

function updateUndoRedoButtons() {
  const undoLabel = undoHistory.peekUndoLabel();
  const redoLabel = undoHistory.peekRedoLabel();
  btnUndo.disabled = !undoLabel;
  btnRedo.disabled = !redoLabel;
  btnUndo.title = undoLabel ? `Annuler : ${undoLabel} (Ctrl+Z)` : "Annuler (Ctrl+Z)";
  btnRedo.title = redoLabel ? `Rétablir : ${redoLabel} (Ctrl+Y)` : "Rétablir (Ctrl+Y)";
}

function recordHistory(label: string, mergeKey?: string) {
  undoHistory.push(label, captureEditorSnapshot(), mergeKey);
  updateUndoRedoButtons();
}

function restoreEditorSnapshot(snap: EditorSnapshot) {
  textEdits = structuredClone(snap.textEdits);
  highlights = structuredClone(snap.highlights);
  drawings = structuredClone(snap.drawings);
  images = structuredClone(snap.images);
  pageRotations = { ...snap.pageRotations };
  deletedPages = new Set(snap.deletedPages);
  pageOrder = [...snap.pageOrder];
  const stateMap = new Map(snap.formStates.map((s) => [s.id, s]));
  for (const f of formFields) {
    const s = stateMap.get(f.id);
    if (s) {
      f.value = s.value;
      f.checked = s.checked;
    }
  }
  modifiedFieldIds = new Set(snap.modifiedFieldIds);
  metaTitle.value = snap.metadata.title;
  metaAuthor.value = snap.metadata.author;
  metaSubject.value = snap.metadata.subject;
  metaKeywords.value = snap.metadata.keywords;
  metadataModified = snap.metadataModified;
  clearMetadataRequested = snap.clearMetadataRequested;

  if (selectedEditId && !textEdits.some((e) => e.id === selectedEditId)) {
    selectedEditId = null;
  }
  if (selectedImageId && !images.some((i) => i.id === selectedImageId)) {
    selectedImageId = null;
  }
  syncSelectedEditInspector();
  renderThumbnails();
  void renderCurrentPage();
  renderEditsSidebar();
  renderFormsSidebar();
  updateUndoRedoButtons();
}

function performUndo() {
  const res = undoHistory.undo(captureEditorSnapshot());
  if (!res) return;
  restoreEditorSnapshot(res.snapshot);
  setStatus(`Annulé : ${res.label}`);
}

function performRedo() {
  const res = undoHistory.redo(captureEditorSnapshot());
  if (!res) return;
  restoreEditorSnapshot(res.snapshot);
  setStatus(`Rétabli : ${res.label}`);
}

function uid(prefix: string): string {
  return `${prefix}_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
}

function showPasswordModal(doc: PickedFileInfo, errorMsg?: string) {
  pendingEncryptedDoc = doc;
  pwdModalDesc.textContent = `Saisissez le mot de passe pour ouvrir "${doc.file_name}".`;
  pwdModalInput.value = "";
  if (errorMsg) {
    pwdModalError.textContent = errorMsg;
    pwdModalError.classList.remove("hidden");
  } else {
    pwdModalError.classList.add("hidden");
  }
  passwordModal.classList.remove("hidden");
  pwdModalInput.focus();
}

function hidePasswordModal() {
  pendingEncryptedDoc = null;
  passwordModal.classList.add("hidden");
  pwdModalInput.value = "";
  pwdModalError.classList.add("hidden");
}

async function openPdfById(doc: PickedFileInfo, password: string | null) {
  if (isBusy) return;
  setBusy(true);
  try {
    setStatus("Chargement du PDF…");
    const payload = await invoke<PdfDocumentPayload>("open_pdf", { docId: doc.id, password });
    hidePasswordModal();
    await loadDocumentFromPayload(payload);
    setStatus(
      `Document chargé (${payload.page_count} page${payload.page_count > 1 ? "s" : ""}, ${formatBytes(payload.file_size_bytes)})`
    );
  } catch (err) {
    const msg = String(err);
    if (msg.includes("PASSWORD_REQUIRED")) {
      showPasswordModal(
        doc,
        password !== null ? "Mot de passe incorrect. Veuillez réessayer." : undefined
      );
      setStatus("Mot de passe requis pour ouvrir ce PDF.");
    } else {
      setStatus(`Erreur : ${msg}`);
      console.error(err);
    }
  } finally {
    setBusy(false);
  }
}

async function openPdfDialog() {
  try {
    if (currentDocId && pendingModificationsCount() > 0) {
      const proceed = await invoke<boolean>("confirm_dialog", {
        message:
          "Vous avez des modifications non enregistrées sur le document actuel.\n\nOuvrir un autre PDF et abandonner ces modifications ?",
        title: "Modifications non enregistrées",
        okLabel: "Abandonner et ouvrir",
        cancelLabel: "Annuler",
        isWarning: true,
      });
      if (!proceed) return;
    }
    const selected = await invoke<PickedFileInfo | null>("pick_open_pdf");
    if (!selected) return;
    await openPdfById(selected, null);
  } catch (err) {
    setStatus(`Erreur : ${String(err)}`);
    console.error(err);
  }
}

async function loadDocumentFromPayload(payload: PdfDocumentPayload) {
  currentDocId = payload.doc_id;
  currentFileName = payload.file_name;
  currentIsEncrypted = payload.is_encrypted;
  currentFileSizeBytes = payload.file_size_bytes;
  formFields = payload.form_fields;
  metadata = { ...payload.metadata };
  metadataModified = false;
  clearMetadataRequested = false;
  modifiedFieldIds.clear();
  textEdits = [];
  highlights = [];
  drawings = [];
  images = [];
  selectedEditId = null;
  selectedImageId = null;
  pageRotations = {};
  deletedPages.clear();
  undoHistory.clear();
  updateUndoRedoButtons();

  metaTitle.value = metadata.title;
  metaAuthor.value = metadata.author;
  metaSubject.value = metadata.subject;
  metaKeywords.value = metadata.keywords;

  docSizeEl.textContent = formatBytes(currentFileSizeBytes);
  if (currentIsEncrypted) {
    const restricted: string[] = [];
    if (!payload.permissions.allow_print) restricted.push("impression bloquée");
    if (!payload.permissions.allow_copy) restricted.push("copie bloquée");
    if (!payload.permissions.allow_modify) restricted.push("modif bloquée");
    docLockBadge.textContent =
      restricted.length > 0 ? `🔒 Protégé (${restricted.join(", ")})` : "🔒 Protégé";
  } else {
    docLockBadge.textContent = "🔓 Non protégé";
  }
  secMode.value = "keep";
  secProtectFields.classList.add("hidden");
  secUserPwd.value = "";
  secOwnerPwd.value = "";
  secPwdStrength.classList.add("hidden");

  if (pdfDoc) {
    void pdfDoc.destroy();
    pdfDoc = null;
  }
  thumbCache.clear();
  textContentCache.clear();

  const rawBuf = await invoke<ArrayBuffer>("get_pdf_bytes", { docId: payload.doc_id });
  const bytes = new Uint8Array(rawBuf);
  const loadingTask = pdfjsLib.getDocument({ data: bytes, isEvalSupported: false });
  pdfDoc = await loadingTask.promise;
  totalPages = pdfDoc.numPages;
  pageOrder = Array.from({ length: totalPages }, (_, i) => i + 1);
  currentPage = 1;

  emptyState.classList.add("hidden");
  pageStage.classList.remove("hidden");
  btnSave.disabled = false;
  btnSaveAs.disabled = false;
  btnMerge.disabled = false;
  btnExtract.disabled = false;
  btnZoomIn.disabled = false;
  btnZoomOut.disabled = false;
  btnInsertImage.disabled = false;
  btnOpenSignature.disabled = false;

  statusFile.textContent = currentFileName;
  pagesCountBadge.textContent = String(totalPages);

  renderFormsSidebar();
  renderEditsSidebar();
  // Page courante d'abord (affichage immédiat), puis vignettes en rendu paresseux sans bloquer
  await renderCurrentPage();
  renderThumbnails();
}

function isPageOrderModified(): boolean {
  return pageOrder.some((origPage, idx) => origPage !== idx + 1);
}

function movePageInOrder(fromIndex: number, toIndex: number) {
  if (
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= pageOrder.length ||
    toIndex >= pageOrder.length ||
    fromIndex === toIndex
  ) {
    return;
  }
  recordHistory(`Déplacement page ${fromIndex + 1} → ${toIndex + 1}`);
  const [moved] = pageOrder.splice(fromIndex, 1);
  pageOrder.splice(toIndex, 0, moved);
  renderThumbnails();
  updatePageNavigation();
  updateCounters();
  setStatus(`Page déplacée en position ${toIndex + 1}`);
}

function updatePageNavigation() {
  const pos = pageOrder.indexOf(currentPage);
  const displayPos = pos >= 0 ? pos + 1 : currentPage;
  pageIndicator.textContent = `${displayPos} / ${totalPages}`;
  btnPrevPage.disabled = pos <= 0;
  btnNextPage.disabled = pos < 0 || pos >= pageOrder.length - 1;
}

// === Cache LRU vignettes + IntersectionObserver + délégation d'événements (EDI-19) ===
const MAX_THUMB_CACHE = 200;
const thumbCache = new Map<string, HTMLCanvasElement>();
const thumbRenderTasks = new Map<number, ReturnType<PDFPageProxy["render"]>>();
let thumbGeneration = 0;
let thumbObserver: IntersectionObserver | null = null;

// === Annulation de rendu page courante + cache TextContent (EDI-20) ===
let pageRenderGeneration = 0;
let currentPageRenderTask: ReturnType<PDFPageProxy["render"]> | null = null;
const textContentCache = new Map<number, Awaited<ReturnType<PDFPageProxy["getTextContent"]>>>();
let sidebarDebounceTimer: number | null = null;

function scheduleEditsSidebarRender() {
  if (sidebarDebounceTimer !== null) window.clearTimeout(sidebarDebounceTimer);
  sidebarDebounceTimer = window.setTimeout(() => {
    sidebarDebounceTimer = null;
    renderEditsSidebar();
  }, 120);
}

function getThumbCacheKey(pageNum: number): string {
  return `${pageNum}_${(pageRotations[pageNum] || 0) % 360}`;
}

function setThumbCache(key: string, canvas: HTMLCanvasElement) {
  if (thumbCache.has(key)) thumbCache.delete(key);
  thumbCache.set(key, canvas);
  if (thumbCache.size > MAX_THUMB_CACHE) {
    const oldest = thumbCache.keys().next().value;
    if (oldest !== undefined) thumbCache.delete(oldest);
  }
}

async function paintThumbnailCard(card: HTMLElement, gen: number) {
  if (!pdfDoc || gen !== thumbGeneration) return;
  const p = Number(card.dataset.page);
  const canvas = card.querySelector("canvas");
  if (!canvas) return;

  const key = getThumbCacheKey(p);
  const cached = thumbCache.get(key);
  if (cached) {
    canvas.width = cached.width;
    canvas.height = cached.height;
    const ctx = canvas.getContext("2d");
    if (ctx) ctx.drawImage(cached, 0, 0);
    card.dataset.renderedKey = key;
    return;
  }

  // Annule tout rendu en cours sur cette même page
  const prevTask = thumbRenderTasks.get(p);
  if (prevTask) {
    prevTask.cancel();
    thumbRenderTasks.delete(p);
  }

  try {
    const page = await pdfDoc.getPage(p);
    if (gen !== thumbGeneration) return;
    const extraRot = pageRotations[p] || 0;
    const rot = (page.rotate + extraRot) % 360;
    const baseVp = page.getViewport({ scale: 1, rotation: rot });
    const thumbScale = 140 / baseVp.width;
    const vp = page.getViewport({ scale: thumbScale, rotation: rot });

    const offscreen = document.createElement("canvas");
    offscreen.width = Math.max(1, Math.floor(vp.width));
    offscreen.height = Math.max(1, Math.floor(vp.height));
    const offCtx = offscreen.getContext("2d");
    if (!offCtx) return;

    const task = page.render({ canvasContext: offCtx, viewport: vp });
    thumbRenderTasks.set(p, task);
    await task.promise;
    thumbRenderTasks.delete(p);
    if (gen !== thumbGeneration) return;

    setThumbCache(key, offscreen);
    canvas.width = offscreen.width;
    canvas.height = offscreen.height;
    const ctx = canvas.getContext("2d");
    if (ctx) ctx.drawImage(offscreen, 0, 0);
    card.dataset.renderedKey = key;
  } catch (err) {
    if (String(err).includes("RenderingCancelledException")) return;
  }
}

function renderThumbnails() {
  if (!pdfDoc) return;
  thumbGeneration++;
  const gen = thumbGeneration;

  // Annule tous les rendus de vignettes d'une génération précédente
  for (const task of thumbRenderTasks.values()) {
    task.cancel();
  }
  thumbRenderTasks.clear();
  if (thumbObserver) {
    thumbObserver.disconnect();
  }

  thumbObserver = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        const card = entry.target as HTMLElement;
        const p = Number(card.dataset.page);
        if (card.dataset.renderedKey === getThumbCacheKey(p)) continue;
        void paintThumbnailCard(card, gen);
      }
    },
    { root: thumbnailsList, rootMargin: "240px 0px" }
  );

  const frag = document.createDocumentFragment();
  for (let visualIdx = 0; visualIdx < pageOrder.length; visualIdx++) {
    const p = pageOrder[visualIdx];
    const card = document.createElement("div");
    card.className = "thumb-card";
    card.draggable = true;
    card.dataset.page = String(p);
    card.dataset.index = String(visualIdx);
    if (p === currentPage) card.classList.add("active");
    if (deletedPages.has(p)) card.classList.add("deleted");

    const canvas = document.createElement("canvas");
    canvas.width = 140;
    canvas.height = 198;
    const cached = thumbCache.get(getThumbCacheKey(p));
    if (cached) {
      canvas.width = cached.width;
      canvas.height = cached.height;
      const ctx = canvas.getContext("2d");
      if (ctx) ctx.drawImage(cached, 0, 0);
      card.dataset.renderedKey = getThumbCacheKey(p);
    }
    card.appendChild(canvas);

    const footer = document.createElement("div");
    footer.className = "thumb-footer";

    const meta = document.createElement("div");
    meta.className = "thumb-meta";
    const label = document.createElement("span");
    label.textContent = `Page ${visualIdx + 1}`;
    meta.appendChild(label);

    if (p !== visualIdx + 1) {
      const origTag = document.createElement("span");
      origTag.className = "thumb-tag";
      origTag.textContent = `#${p}`;
      origTag.title = `Position d'origine : page ${p}`;
      meta.appendChild(origTag);
    }

    const rot = (pageRotations[p] || 0) % 360;
    if (rot !== 0) {
      const rotTag = document.createElement("span");
      rotTag.className = "thumb-tag";
      rotTag.textContent = `${rot}°`;
      meta.appendChild(rotTag);
    }

    footer.appendChild(meta);

    const actions = document.createElement("div");
    actions.className = "thumb-actions";

    const mkBtn = (action: string, title: string, text: string, disabled = false) => {
      const b = document.createElement("button");
      b.className = "thumb-btn";
      b.dataset.action = action;
      b.title = title;
      b.textContent = text;
      b.disabled = disabled;
      return b;
    };

    actions.appendChild(mkBtn("up", "Monter la page", "↑", visualIdx === 0));
    actions.appendChild(mkBtn("down", "Descendre la page", "↓", visualIdx === pageOrder.length - 1));
    actions.appendChild(mkBtn("rotate", "Pivoter +90°", "↻"));
    actions.appendChild(
      mkBtn(
        "delete",
        deletedPages.has(p) ? "Restaurer la page" : "Supprimer la page",
        deletedPages.has(p) ? "↩" : "🗑"
      )
    );
    footer.appendChild(actions);
    card.appendChild(footer);

    frag.appendChild(card);
    if (!cached) {
      thumbObserver.observe(card);
    }
  }

  thumbnailsList.replaceChildren(frag);
}

// Délégation d'événements unique sur la liste des vignettes (EDI-19)
thumbnailsList.addEventListener("click", (e) => {
  const target = e.target as HTMLElement;
  const card = target.closest<HTMLElement>(".thumb-card");
  if (!card) return;
  const p = Number(card.dataset.page);
  const visualIdx = Number(card.dataset.index);
  const actionBtn = target.closest<HTMLButtonElement>(".thumb-btn");

  if (actionBtn) {
    e.stopPropagation();
    const action = actionBtn.dataset.action;
    if (action === "up") {
      movePageInOrder(visualIdx, visualIdx - 1);
    } else if (action === "down") {
      movePageInOrder(visualIdx, visualIdx + 1);
    } else if (action === "rotate") {
      recordHistory(`Rotation page ${visualIdx + 1}`);
      pageRotations[p] = ((pageRotations[p] || 0) + 90) % 360;
      renderThumbnails();
      if (p === currentPage) void renderCurrentPage();
      updateCounters();
      setStatus(`Page ${visualIdx + 1} pivotée (${pageRotations[p]}°)`);
    } else if (action === "delete") {
      recordHistory(deletedPages.has(p) ? `Restauration page ${visualIdx + 1}` : `Suppression page ${visualIdx + 1}`);
      if (deletedPages.has(p)) {
        deletedPages.delete(p);
      } else if (deletedPages.size < totalPages - 1) {
        deletedPages.add(p);
      } else {
        setStatus("Impossible de supprimer la dernière page restante.");
        return;
      }
      renderThumbnails();
      updateCounters();
    }
    return;
  }

  currentPage = p;
  updateActiveThumbnail();
  void renderCurrentPage();
});

thumbnailsList.addEventListener("dragstart", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".thumb-card");
  if (!card) return;
  draggedPageIndex = Number(card.dataset.index);
  card.classList.add("dragging");
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", String(draggedPageIndex));
  }
});

thumbnailsList.addEventListener("dragover", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".thumb-card");
  if (!card) return;
  e.preventDefault();
  const idx = Number(card.dataset.index);
  if (draggedPageIndex !== null && draggedPageIndex !== idx) {
    card.classList.add("drag-over");
  }
});

thumbnailsList.addEventListener("dragleave", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".thumb-card");
  if (card) card.classList.remove("drag-over");
});

thumbnailsList.addEventListener("drop", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".thumb-card");
  if (!card) return;
  e.preventDefault();
  card.classList.remove("drag-over");
  const idx = Number(card.dataset.index);
  if (draggedPageIndex !== null && draggedPageIndex !== idx) {
    const from = draggedPageIndex;
    draggedPageIndex = null;
    movePageInOrder(from, idx);
  }
});

thumbnailsList.addEventListener("dragend", () => {
  draggedPageIndex = null;
  thumbnailsList
    .querySelectorAll(".dragging, .drag-over")
    .forEach((el) => el.classList.remove("dragging", "drag-over"));
});

function updateActiveThumbnail() {
  thumbnailsList.querySelectorAll(".thumb-card").forEach((el) => {
    const p = Number((el as HTMLElement).dataset.page);
    el.classList.toggle("active", p === currentPage);
  });
}

async function renderCurrentPage() {
  if (!pdfDoc) return;
  const gen = ++pageRenderGeneration;

  if (currentPageRenderTask) {
    currentPageRenderTask.cancel();
    currentPageRenderTask = null;
  }

  try {
    const page = await pdfDoc.getPage(currentPage);
    if (gen !== pageRenderGeneration) return;

    const extraRot = pageRotations[currentPage] || 0;
    const totalRot = (page.rotate + extraRot) % 360;
    const viewport = page.getViewport({ scale: zoom, rotation: totalRot });
    currentViewport = viewport;

    // Plafond DPR & mégapixels pour éviter la saturation mémoire à 300 % + HiDPI
    const baseDpr = Math.min(window.devicePixelRatio || 1, 2);
    const maxPixels = 4_500_000;
    const rawPixels = viewport.width * viewport.height * baseDpr * baseDpr;
    const dpr = rawPixels > maxPixels ? baseDpr * Math.sqrt(maxPixels / rawPixels) : baseDpr;

    pdfCanvas.width = Math.max(1, Math.floor(viewport.width * dpr));
    pdfCanvas.height = Math.max(1, Math.floor(viewport.height * dpr));
    pdfCanvas.style.width = `${viewport.width}px`;
    pdfCanvas.style.height = `${viewport.height}px`;
    pageWrapper.style.width = `${viewport.width}px`;
    pageWrapper.style.height = `${viewport.height}px`;

    const ctx = pdfCanvas.getContext("2d");
    if (ctx) {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      const task = page.render({ canvasContext: ctx, viewport });
      currentPageRenderTask = task;
      await task.promise;
      if (currentPageRenderTask === task) currentPageRenderTask = null;
    }
    if (gen !== pageRenderGeneration) return;

    zoomLabel.textContent = `${Math.round(zoom * 100)} %`;
    updatePageNavigation();

    await buildTextHitLayer(page, viewport, gen);
    if (gen !== pageRenderGeneration) return;
    renderHighlightsOverlay();
    renderDrawingsOverlay();
    renderImagesOverlay();
    renderTextEditsOverlay();
    renderFormOverlay(viewport);
    applyModeToLayers();
  } catch (err) {
    if (String(err).includes("RenderingCancelledException")) return;
    console.error(err);
  }
}

async function buildTextHitLayer(
  page: Awaited<ReturnType<PDFDocumentProxy["getPage"]>>,
  viewport: PageViewport,
  gen: number
) {
  textHitLayer.replaceChildren();
  let textContent = textContentCache.get(currentPage);
  if (!textContent) {
    textContent = await page.getTextContent();
    if (gen !== pageRenderGeneration) return;
    textContentCache.set(currentPage, textContent);
  }

  for (const rawItem of textContent.items) {
    if (!("str" in rawItem) || !rawItem.str.trim()) continue;
    const tx = pdfjsLib.Util.transform(viewport.transform, rawItem.transform);
    const fontHeightPx = Math.hypot(tx[2], tx[3]) || Math.abs(rawItem.height * viewport.scale) || 12;
    const widthPx = Math.max(rawItem.width * viewport.scale, 10);
    const leftPx = tx[4];
    const topPx = tx[5] - fontHeightPx * 0.85;

    // Coordonnées PDF brutes (points)
    const pdfX = rawItem.transform[4];
    const pdfY = rawItem.transform[5];
    const pdfFontSize = Math.hypot(rawItem.transform[2], rawItem.transform[3]) || rawItem.height || 12;
    const pdfWidth = Math.max(rawItem.width, pdfFontSize * rawItem.str.length * 0.5);
    const pdfHeight = Math.max(rawItem.height || pdfFontSize, pdfFontSize);

    const box = document.createElement("div");
    box.className = "text-hit-box";
    box.style.left = `${leftPx}px`;
    box.style.top = `${topPx}px`;
    box.style.width = `${widthPx}px`;
    box.style.height = `${fontHeightPx * 1.15}px`;
    box.title = `Cliquer pour éditer : "${rawItem.str}"`;

    box.addEventListener("click", (e) => {
      if (mode !== "edit-text") return;
      e.stopPropagation();
      openInlineEditorForExistingText({
        originalText: rawItem.str,
        pdfX,
        pdfY,
        pdfWidth,
        pdfHeight,
        pdfFontSize,
        leftPx,
        topPx,
        widthPx,
        heightPx: fontHeightPx * 1.2,
      });
    });

    textHitLayer.appendChild(box);
  }
}

function openInlineEditorForExistingText(params: {
  originalText: string;
  pdfX: number;
  pdfY: number;
  pdfWidth: number;
  pdfHeight: number;
  pdfFontSize: number;
  leftPx: number;
  topPx: number;
  widthPx: number;
  heightPx: number;
}) {
  // Crée ou retrouve une édition existante à la même position
  const existing = textEdits.find(
    (e) =>
      e.page_number === currentPage &&
      !e.is_new_text &&
      Math.abs(e.x - params.pdfX) < 2 &&
      Math.abs(e.y - params.pdfY) < 2
  );

  const edit: TextEditOp = existing ?? {
    id: uid("edit"),
    page_number: currentPage,
    x: params.pdfX,
    y: params.pdfY,
    box_x: params.pdfX,
    box_y: params.pdfY - params.pdfFontSize * 0.22,
    box_width: params.pdfWidth,
    box_height: params.pdfHeight * 1.12,
    original_text: params.originalText,
    new_text: params.originalText,
    font_size: Number(params.pdfFontSize.toFixed(1)),
    color_hex: "#111827",
    bg_color_hex: "#ffffff",
    is_new_text: false,
  };

  if (!existing) {
    textEdits.push(edit);
  }

  selectedEditId = edit.id;
  spawnInlineTextarea(edit, params.leftPx, params.topPx, Math.max(params.widthPx + 24, 90), params.heightPx + 8);
  syncSelectedEditInspector();
  renderEditsSidebar();
  updateCounters();
}

function spawnInlineTextarea(
  edit: TextEditOp,
  leftPx: number,
  topPx: number,
  widthPx: number,
  heightPx: number
) {
  // Supprime tout éditeur inline précédent
  pageWrapper.querySelectorAll(".inline-text-editor").forEach((n) => n.remove());

  const ta = document.createElement("textarea");
  ta.className = "inline-text-editor";
  ta.value = edit.new_text;
  ta.style.left = `${leftPx}px`;
  ta.style.top = `${topPx}px`;
  ta.style.width = `${widthPx}px`;
  ta.style.minHeight = `${Math.max(heightPx, 24)}px`;
  ta.style.fontSize = `${edit.font_size * zoom}px`;
  ta.style.color = edit.color_hex;

  ta.addEventListener("input", () => {
    recordHistory("Édition de texte", `text_${edit.id}`);
    edit.new_text = ta.value;
    if (selectedEditId === edit.id) {
      inspText.value = ta.value;
    }
    scheduleEditsSidebarRender();
  });

  const commit = () => {
    ta.remove();
    renderTextEditsOverlay();
    renderEditsSidebar();
    updateCounters();
  };

  ta.addEventListener("blur", commit);
  ta.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      commit();
    } else if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      commit();
    }
  });

  pageWrapper.appendChild(ta);
  ta.focus();
  ta.select();
}

function renderTextEditsOverlay() {
  textEditsLayer.innerHTML = "";
  if (!currentViewport) return;

  const pageEdits = textEdits.filter((e) => e.page_number === currentPage);
  for (const edit of pageEdits) {
    const [vx, vy] = currentViewport.convertToViewportPoint(edit.x, edit.y);
    const fontPx = edit.font_size * zoom;

    const div = document.createElement("div");
    div.className = "text-edit-preview";
    if (edit.id === selectedEditId) div.classList.add("selected");

    div.style.left = `${vx}px`;
    div.style.top = `${vy - fontPx * 0.85}px`;
    div.style.fontSize = `${fontPx}px`;
    div.style.color = edit.color_hex;
    div.style.background = edit.is_new_text ? "rgba(255,255,255,0.65)" : edit.bg_color_hex;
    div.style.minWidth = `${Math.max(edit.box_width * zoom, 24)}px`;
    div.style.minHeight = `${Math.max(edit.box_height * zoom, fontPx * 1.15)}px`;
    div.textContent = edit.new_text || " ";

    div.addEventListener("click", (e) => {
      e.stopPropagation();
      selectedEditId = edit.id;
      syncSelectedEditInspector();
      renderTextEditsOverlay();
      renderEditsSidebar();
    });

    div.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      selectedEditId = edit.id;
      spawnInlineTextarea(
        edit,
        vx,
        vy - fontPx * 0.85,
        Math.max(edit.box_width * zoom + 24, 110),
        Math.max(edit.box_height * zoom + 8, fontPx * 1.4)
      );
    });

    textEditsLayer.appendChild(div);
  }
}

function renderFormOverlay(viewport: PageViewport) {
  formLayer.innerHTML = "";
  const pageFields = formFields.filter((f) => f.page_number === currentPage);

  for (const field of pageFields) {
    const [x1, y1, x2, y2] = viewport.convertToViewportRectangle(field.rect);
    const left = Math.min(x1, x2);
    const top = Math.min(y1, y2);
    const width = Math.max(Math.abs(x2 - x1), 14);
    const height = Math.max(Math.abs(y2 - y1), 14);

    if (field.field_type === "radio") {
      const rb = document.createElement("input");
      rb.type = "radio";
      rb.name = `pdf_radio_${field.name}`;
      rb.className = "form-widget-checkbox";
      rb.checked = field.checked;
      rb.disabled = field.read_only;
      rb.title = `${field.name} (${field.on_state})`;
      rb.style.left = `${left}px`;
      rb.style.top = `${top}px`;
      rb.style.width = `${width}px`;
      rb.style.height = `${height}px`;
      rb.addEventListener("change", () => {
        if (!rb.checked) return;
        for (const other of formFields) {
          if (other.field_type === "radio" && other.name === field.name) {
            other.checked = other.id === field.id;
            other.value = other.checked ? other.on_state : "Off";
            modifiedFieldIds.delete(other.id);
          }
        }
        modifiedFieldIds.add(field.id);
        renderFormsSidebar();
        updateCounters();
      });
      formLayer.appendChild(rb);
    } else if (field.field_type === "checkbox") {
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.className = "form-widget-checkbox";
      cb.checked = field.checked;
      cb.disabled = field.read_only;
      cb.title = field.name;
      cb.style.left = `${left}px`;
      cb.style.top = `${top}px`;
      cb.style.width = `${width}px`;
      cb.style.height = `${height}px`;
      cb.addEventListener("change", () => {
        field.checked = cb.checked;
        field.value = cb.checked ? field.on_state : "Off";
        modifiedFieldIds.add(field.id);
        renderFormsSidebar();
        updateCounters();
      });
      formLayer.appendChild(cb);
    } else if (field.field_type === "choice" && field.options.length > 0) {
      const sel = document.createElement("select");
      sel.className = "form-widget";
      sel.disabled = field.read_only;
      sel.title = field.name;
      sel.style.left = `${left}px`;
      sel.style.top = `${top}px`;
      sel.style.width = `${width}px`;
      sel.style.height = `${height}px`;
      for (const opt of field.options) {
        const o = document.createElement("option");
        o.value = opt.value;
        o.textContent = opt.label;
        if (opt.value === field.value || opt.label === field.value) o.selected = true;
        sel.appendChild(o);
      }
      sel.addEventListener("change", () => {
        field.value = sel.value;
        modifiedFieldIds.add(field.id);
        renderFormsSidebar();
        updateCounters();
      });
      formLayer.appendChild(sel);
    } else {
      const input = field.multiline ? document.createElement("textarea") : document.createElement("input");
      if (!field.multiline) (input as HTMLInputElement).type = "text";
      input.className = "form-widget";
      input.value = field.value;
      input.disabled = field.read_only;
      input.title = field.name;
      input.style.left = `${left}px`;
      input.style.top = `${top}px`;
      input.style.width = `${width}px`;
      input.style.height = `${height}px`;
      input.addEventListener("input", () => {
        field.value = input.value;
        // Synchronise les widgets dupliqués partageant le même nom de champ
        for (const other of formFields) {
          if (other.field_type === field.field_type && other.name === field.name) {
            other.value = input.value;
          }
        }
        modifiedFieldIds.add(field.id);
        renderFormsSidebar();
        updateCounters();
      });
      formLayer.appendChild(input);
    }
  }
}

function applyModeToLayers() {
  textHitLayer.classList.toggle("active-mode", mode === "edit-text");
  formLayer.classList.toggle("active-mode", mode === "forms");
  highlightLayer.classList.toggle("active-mode", mode === "highlight");
  drawingLayer.classList.toggle("active-mode", mode === "draw");
  pageWrapper.style.cursor = mode === "add-text" ? "crosshair" : "default";

  const showAnnTools = mode === "highlight" || mode === "draw";
  annotationToolsBox.classList.toggle("hidden", !showAnnTools);
  if (mode === "highlight") {
    annColorInput.value = "#fde047";
    annWidthWrap.classList.add("hidden");
    annOpacityWrap.classList.remove("hidden");
  } else if (mode === "draw") {
    annColorInput.value = "#ef4444";
    annWidthWrap.classList.remove("hidden");
    annOpacityWrap.classList.add("hidden");
  }
}

function setMode(nextMode: EditorMode) {
  mode = nextMode;
  document.querySelectorAll(".btn-mode").forEach((b) => {
    b.classList.toggle("active", (b as HTMLElement).dataset.mode === nextMode);
  });
  applyModeToLayers();
  const labels: Record<EditorMode, string> = {
    "edit-text": "Mode : Édition de texte existant (cliquez sur un texte du PDF)",
    "add-text": "Mode : Ajout de texte libre (cliquez n'importe où sur la page)",
    forms: "Mode : Remplissage de formulaires PDF (AcroForm)",
    highlight: "Mode : Surlignage (cliquez-glissez sur une zone à surligner)",
    draw: "Mode : Dessin à main levée (tracez directement sur la page)",
  };
  setStatus(labels[nextMode]);
}

function renderHighlightsOverlay() {
  highlightLayer.innerHTML = "";
  if (!currentViewport) return;
  const pageHls = highlights.filter((h) => h.page_number === currentPage);
  for (const hl of pageHls) {
    const [x1, y1, x2, y2] = currentViewport.convertToViewportRectangle([
      hl.x,
      hl.y,
      hl.x + hl.width,
      hl.y + hl.height,
    ]);
    const div = document.createElement("div");
    div.className = "highlight-rect";
    div.style.left = `${Math.min(x1, x2)}px`;
    div.style.top = `${Math.min(y1, y2)}px`;
    div.style.width = `${Math.abs(x2 - x1)}px`;
    div.style.height = `${Math.abs(y2 - y1)}px`;
    div.style.backgroundColor = hl.color_hex;
    div.style.opacity = String(hl.opacity);
    div.title = "Double-cliquer pour supprimer ce surlignage";
    div.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      highlights = highlights.filter((h) => h.id !== hl.id);
      renderHighlightsOverlay();
      renderEditsSidebar();
    });
    highlightLayer.appendChild(div);
  }
}

function renderDrawingsOverlay() {
  drawingLayer.innerHTML = "";
  if (!currentViewport) return;
  drawingLayer.setAttribute("width", String(currentViewport.width));
  drawingLayer.setAttribute("height", String(currentViewport.height));

  const pageDraws = drawings.filter((d) => d.page_number === currentPage);
  for (const d of pageDraws) {
    if (d.points.length < 2) continue;
    const ptsAttr = d.points
      .map(([px, py]) => {
        const [vx, vy] = currentViewport!.convertToViewportPoint(px, py);
        return `${vx.toFixed(1)},${vy.toFixed(1)}`;
      })
      .join(" ");
    const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
    poly.setAttribute("points", ptsAttr);
    poly.setAttribute("fill", "none");
    poly.setAttribute("stroke", d.color_hex);
    poly.setAttribute("stroke-width", String(d.stroke_width * zoom));
    poly.setAttribute("stroke-linecap", "round");
    poly.setAttribute("stroke-linejoin", "round");
    drawingLayer.appendChild(poly);
  }
}

function renderImagesOverlay() {
  imageLayer.innerHTML = "";
  if (!currentViewport) return;
  const pageImgs = images.filter((im) => im.page_number === currentPage);

  for (const img of pageImgs) {
    const [x1, y1, x2, y2] = currentViewport.convertToViewportRectangle([
      img.x,
      img.y,
      img.x + img.width,
      img.y + img.height,
    ]);
    const left = Math.min(x1, x2);
    const top = Math.min(y1, y2);
    const w = Math.max(Math.abs(x2 - x1), 20);
    const h = Math.max(Math.abs(y2 - y1), 16);

    const box = document.createElement("div");
    box.className = "image-box";
    if (img.id === selectedImageId) box.classList.add("selected");
    box.style.left = `${left}px`;
    box.style.top = `${top}px`;
    box.style.width = `${w}px`;
    box.style.height = `${h}px`;

    const imgEl = document.createElement("img");
    imgEl.src = img.preview_data_url;
    imgEl.alt = img.label;
    box.appendChild(imgEl);

    const delBtn = document.createElement("button");
    delBtn.className = "image-delete-btn";
    delBtn.textContent = "×";
    delBtn.title = "Supprimer";
    delBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      images = images.filter((item) => item.id !== img.id);
      if (selectedImageId === img.id) selectedImageId = null;
      renderImagesOverlay();
      renderEditsSidebar();
    });
    box.appendChild(delBtn);

    const handle = document.createElement("div");
    handle.className = "image-resize-handle";
    handle.title = "Redimensionner";
    box.appendChild(handle);

    // Déplacement par glisser-déposer
    box.addEventListener("mousedown", (e) => {
      if (e.target === handle || e.target === delBtn) return;
      e.stopPropagation();
      selectedImageId = img.id;
      const startX = e.clientX;
      const startY = e.clientY;
      const startLeft = left;
      const startTop = top;

      const onMove = (ev: MouseEvent) => {
        const nextLeft = startLeft + (ev.clientX - startX);
        const nextTop = startTop + (ev.clientY - startY);
        box.style.left = `${nextLeft}px`;
        box.style.top = `${nextTop}px`;
      };

      const onUp = (ev: MouseEvent) => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        if (!currentViewport) return;
        const nextLeft = startLeft + (ev.clientX - startX);
        const nextTop = startTop + (ev.clientY - startY);
        const [pdfX1, pdfY1] = currentViewport.convertToPdfPoint(nextLeft, nextTop + h);
        const [pdfX2, pdfY2] = currentViewport.convertToPdfPoint(nextLeft + w, nextTop);
        img.x = Math.min(pdfX1, pdfX2);
        img.y = Math.min(pdfY1, pdfY2);
        img.width = Math.abs(pdfX2 - pdfX1);
        img.height = Math.abs(pdfY2 - pdfY1);
        renderImagesOverlay();
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    });

    // Redimensionnement par la poignée
    handle.addEventListener("mousedown", (e) => {
      e.stopPropagation();
      selectedImageId = img.id;
      const startX = e.clientX;
      const startW = w;
      const ratio = img.pixel_height / Math.max(img.pixel_width, 1);

      const onMove = (ev: MouseEvent) => {
        const nextW = Math.max(24, startW + (ev.clientX - startX));
        const nextH = nextW * ratio;
        box.style.width = `${nextW}px`;
        box.style.height = `${nextH}px`;
      };

      const onUp = (ev: MouseEvent) => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        if (!currentViewport) return;
        const nextW = Math.max(24, startW + (ev.clientX - startX));
        const nextH = nextW * ratio;
        const [pdfX1, pdfY1] = currentViewport.convertToPdfPoint(left, top + nextH);
        const [pdfX2, pdfY2] = currentViewport.convertToPdfPoint(left + nextW, top);
        img.x = Math.min(pdfX1, pdfX2);
        img.y = Math.min(pdfY1, pdfY2);
        img.width = Math.abs(pdfX2 - pdfX1);
        img.height = Math.abs(pdfY2 - pdfY1);
        renderImagesOverlay();
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    });

    imageLayer.appendChild(box);
  }
}

function syncSelectedEditInspector() {
  const edit = textEdits.find((e) => e.id === selectedEditId);
  if (!edit) {
    selectedEditInspector.classList.add("hidden");
    return;
  }
  selectedEditInspector.classList.remove("hidden");
  inspText.value = edit.new_text;
  inspSize.value = String(edit.font_size);
  inspColor.value = edit.color_hex;
  inspBg.value = edit.bg_color_hex;
  inspBgWrap.classList.toggle("hidden", edit.is_new_text);
}

function createListItemNode(leftTitle: string, rightMeta: string, bodyText: string): HTMLDivElement {
  const item = document.createElement("div");
  item.className = "list-item";

  const header = document.createElement("div");
  header.className = "list-item-header";
  const leftSpan = document.createElement("span");
  leftSpan.textContent = leftTitle;
  const rightSpan = document.createElement("span");
  rightSpan.textContent = rightMeta;
  header.appendChild(leftSpan);
  header.appendChild(rightSpan);

  const body = document.createElement("div");
  body.className = "list-item-text";
  body.textContent = bodyText;

  item.appendChild(header);
  item.appendChild(body);
  return item;
}

function renderEditsSidebar() {
  updateCounters();
  const hasAny =
    textEdits.length > 0 || highlights.length > 0 || drawings.length > 0 || images.length > 0;
  editsList.replaceChildren();
  if (!hasAny) {
    const hint = document.createElement("div");
    hint.className = "empty-hint";
    hint.textContent =
      "Cliquez sur un texte, surlignez, dessinez ou insérez une signature/image.";
    editsList.appendChild(hint);
    return;
  }

  for (const edit of textEdits) {
    const item = createListItemNode(
      edit.is_new_text ? "➕ Ajout" : "✏️ Modif",
      `Page ${edit.page_number}`,
      edit.new_text || "(texte supprimé)"
    );
    if (edit.id === selectedEditId) item.classList.add("active");

    item.addEventListener("click", async () => {
      selectedEditId = edit.id;
      if (edit.page_number !== currentPage) {
        currentPage = edit.page_number;
        updateActiveThumbnail();
        await renderCurrentPage();
      } else {
        renderTextEditsOverlay();
      }
      syncSelectedEditInspector();
      renderEditsSidebar();
    });

    editsList.appendChild(item);
  }

  for (const hl of highlights) {
    const item = createListItemNode(
      "🖍️ Surlignage",
      `Page ${hl.page_number}`,
      `Zone ${Math.round(hl.width)}×${Math.round(hl.height)} pt (clic pour supprimer)`
    );
    item.addEventListener("click", () => {
      highlights = highlights.filter((h) => h.id !== hl.id);
      renderHighlightsOverlay();
      renderEditsSidebar();
    });
    editsList.appendChild(item);
  }

  for (const dr of drawings) {
    const item = createListItemNode(
      "🖊️ Dessin",
      `Page ${dr.page_number}`,
      `${dr.points.length} points · ${dr.stroke_width} pt (clic pour supprimer)`
    );
    item.addEventListener("click", () => {
      drawings = drawings.filter((d) => d.id !== dr.id);
      renderDrawingsOverlay();
      renderEditsSidebar();
    });
    editsList.appendChild(item);
  }

  for (const img of images) {
    const item = createListItemNode(
      `${img.label.startsWith("Signature") ? "✍️" : "🖼️"} ${img.label}`,
      `Page ${img.page_number}`,
      `${Math.round(img.width)}×${Math.round(img.height)} pt`
    );
    if (img.id === selectedImageId) item.classList.add("active");
    item.addEventListener("click", async () => {
      selectedImageId = img.id;
      if (img.page_number !== currentPage) {
        currentPage = img.page_number;
        updateActiveThumbnail();
        await renderCurrentPage();
      } else {
        renderImagesOverlay();
      }
      renderEditsSidebar();
    });
    editsList.appendChild(item);
  }
}

function renderFormsSidebar() {
  formsCountBadge.textContent = String(formFields.length);
  formsList.replaceChildren();
  if (formFields.length === 0) {
    const hint = document.createElement("div");
    hint.className = "empty-hint";
    hint.textContent = "Aucun champ de formulaire AcroForm détecté dans ce PDF.";
    formsList.appendChild(hint);
    return;
  }

  for (const field of formFields) {
    const valueText =
      field.field_type === "checkbox" || field.field_type === "radio"
        ? field.checked
          ? "☑ Coché"
          : "☐ Non coché"
        : field.value || "(vide)";
    const item = createListItemNode(
      field.name,
      `p.${field.page_number} · ${field.field_type}`,
      valueText
    );
    item.addEventListener("click", async () => {
      setMode("forms");
      if (field.page_number !== currentPage) {
        currentPage = field.page_number;
        updateActiveThumbnail();
        await renderCurrentPage();
      }
    });

    formsList.appendChild(item);
  }
}

function pendingModificationsCount(): number {
  const pageOpsCount =
    Object.values(pageRotations).filter((r) => r % 360 !== 0).length +
    deletedPages.size +
    (isPageOrderModified() ? 1 : 0);
  const annCount = highlights.length + drawings.length + images.length;
  return textEdits.length + annCount + modifiedFieldIds.size + pageOpsCount;
}

function updateCounters() {
  const pageOpsCount =
    Object.values(pageRotations).filter((r) => r % 360 !== 0).length +
    deletedPages.size +
    (isPageOrderModified() ? 1 : 0);
  const annCount = highlights.length + drawings.length + images.length;
  editsCountBadge.textContent = String(pendingModificationsCount());
  btnClearEdits.disabled = textEdits.length === 0 && annCount === 0 && pageOpsCount === 0;
}

/** Fusion et extraction travaillent sur le fichier enregistré : prévient si des modifications sont en attente. */
async function confirmIgnorePendingChanges(action: string): Promise<boolean> {
  if (pendingModificationsCount() === 0) return true;
  return invoke<boolean>("confirm_dialog", {
    message: `Des modifications ne sont pas encore enregistrées. L'opération « ${action} » utilise la dernière version enregistrée du fichier.\n\nContinuer quand même ?`,
    title: "EditPDF",
    okLabel: "Continuer",
    cancelLabel: "Annuler",
    isWarning: true,
  });
}

async function mergePdfs() {
  if (currentDocId && !(await confirmIgnorePendingChanges("Fusionner"))) return;

  const extra = await invoke<PickedFileInfo[]>("pick_merge_pdfs", {
    title: currentDocId
      ? "PDF à ajouter à la suite du document"
      : "Sélectionnez au moins 2 fichiers PDF à fusionner",
  });
  if (extra.length === 0) return;

  const sources = currentDocId
    ? [{ doc_id: currentDocId }, ...extra.map((f) => ({ doc_id: f.id }))]
    : extra.map((f) => ({ doc_id: f.id }));

  if (sources.length < 2) {
    setStatus("Sélectionnez au moins 2 fichiers PDF à fusionner.");
    return;
  }

  const baseDocId = currentDocId ?? sources[0].doc_id;
  const outputTarget = await invoke<PickedFileInfo | null>("pick_save_pdf", {
    baseDocId,
    suffix: "_fusion",
    title: "Enregistrer le PDF fusionné",
  });
  if (!outputTarget) return;

  setBusy(true);
  try {
    setStatus(`Fusion de ${sources.length} fichiers en cours…`);
    const payload = await invoke<PdfDocumentPayload>("merge_pdfs", {
      sources,
      outputId: outputTarget.id,
    });
    await loadDocumentFromPayload(payload);
    setStatus(
      `Fusion terminée : ${payload.file_name} (${payload.page_count} pages, ${formatBytes(payload.file_size_bytes)})`
    );
  } catch (err) {
    const msg = String(err).replace(/^PASSWORD_REQUIRED:\s*/, "");
    setStatus(`Erreur de fusion : ${msg}`);
    console.error(err);
  } finally {
    setBusy(false);
  }
}

function showExtractError(msg: string | null) {
  extractModalError.textContent = msg ?? "";
  extractModalError.classList.toggle("hidden", !msg);
}

async function openExtractModal() {
  if (!currentDocId) return;
  if (!(await confirmIgnorePendingChanges("Extraire"))) return;
  extractModalDesc.textContent = `Pages à extraire parmi ${totalPages}, dans l'ordre souhaité (ex : 1-3, 5, 8-).`;
  extractRangesInput.value = totalPages > 1 ? `1-${totalPages}` : "1";
  showExtractError(null);
  extractModal.classList.remove("hidden");
  extractRangesInput.focus();
  extractRangesInput.select();
}

async function submitExtract() {
  if (!currentDocId) return;
  const ranges = extractRangesInput.value.trim();
  if (!ranges) {
    showExtractError("Indiquez au moins une page.");
    return;
  }
  const mode =
    document.querySelector<HTMLInputElement>('input[name="extract-mode"]:checked')?.value === "split"
      ? "split"
      : "single";

  let targetId: string | null = null;
  let folderDisplay = "";
  if (mode === "split") {
    const dir = await invoke<PickedFolderInfo | null>("pick_split_folder");
    if (dir) {
      targetId = dir.id;
      folderDisplay = dir.folder_name;
    }
  } else {
    const file = await invoke<PickedFileInfo | null>("pick_save_pdf", {
      baseDocId: currentDocId,
      suffix: "_extrait",
      title: "Enregistrer les pages extraites",
    });
    if (file) targetId = file.id;
  }
  if (!targetId) return;

  setBusy(true);
  try {
    setStatus("Extraction en cours…");
    const result = await invoke<ExtractResult>("extract_pages", {
      sourceId: currentDocId,
      ranges,
      mode,
      targetId,
    });
    extractModal.classList.add("hidden");
    setBusy(false);
    if (mode === "split") {
      setStatus(`${result.created_count} fichier(s) créé(s) dans « ${folderDisplay} »`);
    } else {
      const name = result.output_file_name ?? "extrait.pdf";
      setStatus(`${result.page_count} page(s) extraite(s) dans ${name}`);
      if (result.output_doc_id) {
        const openIt = await invoke<boolean>("confirm_dialog", {
          message: `Ouvrir « ${name} » maintenant ?`,
          title: "Extraction terminée",
          okLabel: "Ouvrir",
          cancelLabel: "Rester ici",
          isWarning: false,
        });
        if (openIt) {
          await openPdfById({ id: result.output_doc_id, file_name: name }, null);
        }
      }
    }
  } catch (err) {
    setBusy(false);
    showExtractError(String(err).replace(/^PASSWORD_REQUIRED:\s*/, ""));
    console.error(err);
  }
}

async function savePdf(saveAs: boolean) {
  if (!currentDocId) return;

  let outputId: string | null = null;
  if (saveAs) {
    const chosen = await invoke<PickedFileInfo | null>("pick_save_pdf", {
      baseDocId: currentDocId,
      suffix: "",
      title: "Enregistrer sous…",
    });
    if (!chosen) return;
    outputId = chosen.id;
  }

  const selectedSecMode = secMode.value as "keep" | "protect" | "remove";
  if (selectedSecMode === "protect" && !secUserPwd.value && !secOwnerPwd.value) {
    setStatus("Veuillez saisir un mot de passe dans l'onglet Document pour protéger le PDF.");
    return;
  }

  const req: SavePdfRequest = {
    source_id: currentDocId,
    output_id: outputId,
    text_edits: textEdits.map((e) => ({
      page_number: e.page_number,
      x: e.x,
      y: e.y,
      box_x: e.box_x,
      box_y: e.box_y,
      box_width: e.box_width,
      box_height: e.box_height,
      new_text: e.new_text,
      font_size: e.font_size,
      color_hex: e.color_hex,
      bg_color_hex: e.bg_color_hex,
      is_new_text: e.is_new_text,
    })),
    highlights: highlights.map((h) => ({
      page_number: h.page_number,
      x: h.x,
      y: h.y,
      width: h.width,
      height: h.height,
      color_hex: h.color_hex,
      opacity: h.opacity,
    })),
    drawings: drawings.map((d) => ({
      page_number: d.page_number,
      points: d.points,
      color_hex: d.color_hex,
      stroke_width: d.stroke_width,
    })),
    images: images.map((im) => ({
      page_number: im.page_number,
      x: im.x,
      y: im.y,
      width: im.width,
      height: im.height,
      pixel_width: im.pixel_width,
      pixel_height: im.pixel_height,
      rgb_base64: im.rgb_base64,
      alpha_base64: im.alpha_base64,
      jpeg_base64: im.jpeg_base64 ?? null,
    })),
    form_updates: formFields
      .filter((f) => modifiedFieldIds.has(f.id))
      .map((f) => ({
        widget_obj_id: f.widget_obj_id,
        name: f.name,
        field_type: f.field_type,
        value: f.value,
        checked: f.checked,
        on_state: f.on_state,
      })),
    page_ops:
      Object.keys(pageRotations).length > 0 || deletedPages.size > 0 || isPageOrderModified()
        ? {
            rotations: pageRotations,
            deleted_pages: Array.from(deletedPages),
            page_order: isPageOrderModified() ? [...pageOrder] : undefined,
          }
        : null,
    metadata: metadataModified
      ? {
          title: metaTitle.value,
          author: metaAuthor.value,
          subject: metaSubject.value,
          keywords: metaKeywords.value,
        }
      : null,
    clear_metadata: clearMetadataRequested,
    create_backup: optBackup.checked,
    compress: optCompress.checked,
    optimize: optOptimize.checked,
    security: {
      mode: selectedSecMode,
      user_password: secUserPwd.value,
      owner_password: secOwnerPwd.value,
      allow_print: permPrint.checked,
      allow_copy: permCopy.checked,
      allow_modify: permModify.checked,
      allow_annotate: permAnnotate.checked,
    },
  };

  setBusy(true);
  try {
    setStatus("Enregistrement du PDF en cours…");
    const result = await invoke<SavePdfResult>("save_pdf", { request: req });
    await loadDocumentFromPayload({
      doc_id: result.doc_id,
      file_name: result.file_name,
      page_count: result.page_count,
      file_size_bytes: result.file_size_bytes,
      is_encrypted: result.is_encrypted,
      permissions: result.permissions,
      metadata: result.metadata,
      form_fields: result.form_fields,
    });
    const deltaPct =
      result.previous_size_bytes > 0
        ? Math.round(
            ((result.file_size_bytes - result.previous_size_bytes) / result.previous_size_bytes) *
              100
          )
        : 0;
    const sizeNote =
      result.previous_size_bytes > 0
        ? `${formatBytes(result.previous_size_bytes)} → ${formatBytes(result.file_size_bytes)} (${deltaPct > 0 ? "+" : ""}${deltaPct} %)`
        : formatBytes(result.file_size_bytes);
    const lockNote = result.is_encrypted ? " · 🔒 AES-256" : "";
    setStatus(`Enregistré : ${result.file_name} (${sizeNote}${lockNote})`);
    showWarnings(result.warnings);
  } catch (err) {
    setStatus(`Erreur d'enregistrement : ${String(err)}`);
    console.error(err);
  } finally {
    setBusy(false);
  }
}

// Événements UI
btnOpen.addEventListener("click", openPdfDialog);
btnOpenHero.addEventListener("click", openPdfDialog);
btnSave.addEventListener("click", () => savePdf(false));
btnSaveAs.addEventListener("click", () => savePdf(true));
btnUndo.addEventListener("click", performUndo);
btnRedo.addEventListener("click", performRedo);
btnMerge.addEventListener("click", mergePdfs);
btnExtract.addEventListener("click", openExtractModal);
extractCancelBtn.addEventListener("click", () => extractModal.classList.add("hidden"));
extractSubmitBtn.addEventListener("click", submitExtract);
extractRangesInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") submitExtract();
  else if (e.key === "Escape") extractModal.classList.add("hidden");
});

document.querySelectorAll(".btn-mode").forEach((btn) => {
  btn.addEventListener("click", () => {
    setMode((btn as HTMLElement).dataset.mode as EditorMode);
  });
});

btnZoomIn.addEventListener("click", () => {
  zoom = Math.min(3, Number((zoom + 0.2).toFixed(2)));
  renderCurrentPage();
});

btnZoomOut.addEventListener("click", () => {
  zoom = Math.max(0.5, Number((zoom - 0.2).toFixed(2)));
  renderCurrentPage();
});

btnPrevPage.addEventListener("click", () => {
  const pos = pageOrder.indexOf(currentPage);
  if (pos > 0) {
    currentPage = pageOrder[pos - 1];
    updateActiveThumbnail();
    renderCurrentPage();
  }
});

btnNextPage.addEventListener("click", () => {
  const pos = pageOrder.indexOf(currentPage);
  if (pos >= 0 && pos < pageOrder.length - 1) {
    currentPage = pageOrder[pos + 1];
    updateActiveThumbnail();
    renderCurrentPage();
  }
});

// Clic en mode "Ajouter texte"
pageWrapper.addEventListener("click", (e) => {
  if (mode !== "add-text" || !currentViewport) return;
  const rect = pageWrapper.getBoundingClientRect();
  const clickX = e.clientX - rect.left;
  const clickY = e.clientY - rect.top;
  const [pdfX, pdfY] = currentViewport.convertToPdfPoint(clickX, clickY);

  const edit: TextEditOp = {
    id: uid("add"),
    page_number: currentPage,
    x: pdfX,
    y: pdfY,
    box_x: pdfX,
    box_y: pdfY,
    box_width: 0,
    box_height: 0,
    original_text: "",
    new_text: "Nouveau texte",
    font_size: 13,
    color_hex: "#111827",
    bg_color_hex: "#ffffff",
    is_new_text: true,
  };
  textEdits.push(edit);
  selectedEditId = edit.id;
  spawnInlineTextarea(edit, clickX, clickY - 14, 150, 28);
  syncSelectedEditInspector();
  renderEditsSidebar();
  updateCounters();
});

// Inspecteur de bloc sélectionné
inspText.addEventListener("input", () => {
  const edit = textEdits.find((e) => e.id === selectedEditId);
  if (!edit) return;
  recordHistory("Édition de texte", `text_${edit.id}`);
  edit.new_text = inspText.value;
  renderTextEditsOverlay();
  scheduleEditsSidebarRender();
});

inspSize.addEventListener("input", () => {
  const edit = textEdits.find((e) => e.id === selectedEditId);
  if (!edit) return;
  recordHistory("Taille du texte", `size_${edit.id}`);
  edit.font_size = Math.max(4, Number(inspSize.value) || 12);
  renderTextEditsOverlay();
});

inspColor.addEventListener("input", () => {
  const edit = textEdits.find((e) => e.id === selectedEditId);
  if (!edit) return;
  recordHistory("Couleur du texte", `color_${edit.id}`);
  edit.color_hex = inspColor.value;
  renderTextEditsOverlay();
});

inspBg.addEventListener("input", () => {
  const edit = textEdits.find((e) => e.id === selectedEditId);
  if (!edit) return;
  recordHistory("Couleur de fond", `bg_${edit.id}`);
  edit.bg_color_hex = inspBg.value;
  renderTextEditsOverlay();
});

btnDeleteEdit.addEventListener("click", () => {
  if (!selectedEditId) return;
  recordHistory("Suppression de bloc texte");
  textEdits = textEdits.filter((e) => e.id !== selectedEditId);
  selectedEditId = null;
  syncSelectedEditInspector();
  renderTextEditsOverlay();
  renderEditsSidebar();
});

btnClearEdits.addEventListener("click", () => {
  recordHistory("Tout annuler");
  textEdits = [];
  highlights = [];
  drawings = [];
  images = [];
  selectedEditId = null;
  selectedImageId = null;
  pageRotations = {};
  deletedPages.clear();
  undoHistory.clear();
  updateUndoRedoButtons();
  pageOrder = Array.from({ length: totalPages }, (_, i) => i + 1);
  syncSelectedEditInspector();
  renderThumbnails();
  renderCurrentPage();
  renderEditsSidebar();
  setStatus("Modifications annulées.");
});

// Onglets panneau droit
document.querySelectorAll(".tab").forEach((tab) => {
  tab.addEventListener("click", () => {
    const target = (tab as HTMLElement).dataset.tab;
    document.querySelectorAll(".tab").forEach((t) => t.classList.remove("active"));
    document.querySelectorAll(".tab-panel").forEach((p) => p.classList.remove("active"));
    tab.classList.add("active");
    document.getElementById(`tab-${target}`)?.classList.add("active");
  });
});

// Raccourcis clavier & événements sécurité/modale
secMode.addEventListener("change", () => {
  secProtectFields.classList.toggle("hidden", secMode.value !== "protect");
});

secUserPwd.addEventListener("input", () => {
  const val = secUserPwd.value;
  const strength = evaluatePasswordStrength(val);
  if (strength === "empty") {
    secPwdStrength.classList.add("hidden");
    return;
  }
  secPwdStrength.classList.remove("hidden", "weak", "medium", "strong");
  secPwdStrength.classList.add(strength);
  if (strength === "weak") {
    secPwdStrength.textContent = `⚠ Mot de passe court (${val.length}/12 car. min recommandés pour résister aux attaques hors ligne)`;
  } else if (strength === "medium") {
    secPwdStrength.textContent = "Robustesse moyenne (ajoutez majuscules, chiffres ou longueur ≥ 16)";
  } else {
    secPwdStrength.textContent = "✓ Mot de passe robuste";
  }
});

// Confirmation avant fermeture de la fenêtre si des modifications sont en attente
void getCurrentWindow().onCloseRequested(async (event) => {
  if (pendingModificationsCount() === 0) return;
  event.preventDefault();
  const confirmClose = await invoke<boolean>("confirm_dialog", {
    message:
      "Vous avez des modifications non enregistrées.\n\nQuitter EditPDF et perdre ces modifications ?",
    title: "Quitter EditPDF",
    okLabel: "Quitter sans enregistrer",
    cancelLabel: "Annuler",
    isWarning: true,
  });
  if (confirmClose) {
    await getCurrentWindow().destroy();
  }
});

btnClearMeta.addEventListener("click", () => {
  metaTitle.value = "";
  metaAuthor.value = "";
  metaSubject.value = "";
  metaKeywords.value = "";
  clearMetadataRequested = true;
  setStatus("Métadonnées (Info + XMP) marquées pour suppression totale à l'enregistrement.");
});

for (const metaInput of [metaTitle, metaAuthor, metaSubject, metaKeywords]) {
  metaInput.addEventListener("input", () => {
    clearMetadataRequested = false;
    metadataModified = true;
  });
}

warningBannerClose.addEventListener("click", () => showWarnings([]));

pwdModalCancel.addEventListener("click", hidePasswordModal);
pwdModalSubmit.addEventListener("click", () => {
  if (!pendingEncryptedDoc) return;
  openPdfById(pendingEncryptedDoc, pwdModalInput.value);
});
pwdModalInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && pendingEncryptedDoc) {
    openPdfById(pendingEncryptedDoc, pwdModalInput.value);
  } else if (e.key === "Escape") {
    hidePasswordModal();
  }
});

window.addEventListener("keydown", (e) => {
  const target = e.target as HTMLElement | null;
  const isTyping =
    target?.tagName === "INPUT" ||
    target?.tagName === "TEXTAREA" ||
    target?.tagName === "SELECT";

  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "o") {
    e.preventDefault();
    openPdfDialog();
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    if (!btnSave.disabled) savePdf(false);
  } else if ((e.ctrlKey || e.metaKey) && !isTyping && e.key.toLowerCase() === "z" && !e.shiftKey) {
    e.preventDefault();
    performUndo();
  } else if (
    (e.ctrlKey || e.metaKey) &&
    !isTyping &&
    (e.key.toLowerCase() === "y" || (e.key.toLowerCase() === "z" && e.shiftKey))
  ) {
    e.preventDefault();
    performRedo();
  }
});

// === Interactions Annotations : Surlignage ===
highlightLayer.addEventListener("mousedown", (e) => {
  if (mode !== "highlight" || !currentViewport) return;
  e.preventDefault();
  const rect = highlightLayer.getBoundingClientRect();
  const startX = e.clientX - rect.left;
  const startY = e.clientY - rect.top;

  const preview = document.createElement("div");
  preview.className = "highlight-rect";
  preview.style.left = `${startX}px`;
  preview.style.top = `${startY}px`;
  preview.style.width = "0px";
  preview.style.height = "0px";
  preview.style.backgroundColor = annColorInput.value;
  preview.style.opacity = String(Number(annOpacityInput.value) || 0.38);
  highlightLayer.appendChild(preview);

  const onMove = (ev: MouseEvent) => {
    const curX = ev.clientX - rect.left;
    const curY = ev.clientY - rect.top;
    preview.style.left = `${Math.min(startX, curX)}px`;
    preview.style.top = `${Math.min(startY, curY)}px`;
    preview.style.width = `${Math.abs(curX - startX)}px`;
    preview.style.height = `${Math.abs(curY - startY)}px`;
  };

  const onUp = (ev: MouseEvent) => {
    window.removeEventListener("mousemove", onMove);
    window.removeEventListener("mouseup", onUp);
    preview.remove();
    if (!currentViewport) return;
    const endX = ev.clientX - rect.left;
    const endY = ev.clientY - rect.top;
    if (Math.abs(endX - startX) < 6 || Math.abs(endY - startY) < 4) return;

    const [p1x, p1y] = currentViewport.convertToPdfPoint(startX, startY);
    const [p2x, p2y] = currentViewport.convertToPdfPoint(endX, endY);
    highlights.push({
      id: uid("hl"),
      page_number: currentPage,
      x: Math.min(p1x, p2x),
      y: Math.min(p1y, p2y),
      width: Math.abs(p2x - p1x),
      height: Math.abs(p2y - p1y),
      color_hex: annColorInput.value,
      opacity: Math.min(0.9, Math.max(0.1, Number(annOpacityInput.value) || 0.38)),
    });
    renderHighlightsOverlay();
    renderEditsSidebar();
    setStatus("Surlignage ajouté (double-clic pour supprimer).");
  };

  window.addEventListener("mousemove", onMove);
  window.addEventListener("mouseup", onUp);
});

// === Interactions Annotations : Dessin à main levée ===
drawingLayer.addEventListener("mousedown", (e) => {
  if (mode !== "draw" || !currentViewport) return;
  e.preventDefault();
  const rect = drawingLayer.getBoundingClientRect();
  const color = annColorInput.value;
  const strokeWidth = Math.max(0.5, Number(annStrokeWidthInput.value) || 2.5);
  const viewPts: Array<[number, number]> = [[e.clientX - rect.left, e.clientY - rect.top]];

  const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
  poly.setAttribute("fill", "none");
  poly.setAttribute("stroke", color);
  poly.setAttribute("stroke-width", String(strokeWidth * zoom));
  poly.setAttribute("stroke-linecap", "round");
  poly.setAttribute("stroke-linejoin", "round");
  drawingLayer.appendChild(poly);

  const onMove = (ev: MouseEvent) => {
    const x = ev.clientX - rect.left;
    const y = ev.clientY - rect.top;
    const last = viewPts[viewPts.length - 1];
    if (Math.hypot(x - last[0], y - last[1]) < 2.5) return;
    viewPts.push([x, y]);
    poly.setAttribute("points", viewPts.map(([vx, vy]) => `${vx.toFixed(1)},${vy.toFixed(1)}`).join(" "));
  };

  const onUp = () => {
    window.removeEventListener("mousemove", onMove);
    window.removeEventListener("mouseup", onUp);
    poly.remove();
    if (!currentViewport || viewPts.length < 2) return;
    const pdfPts = viewPts.map(([vx, vy]) => {
      const [px, py] = currentViewport!.convertToPdfPoint(vx, vy);
      return [px, py] as [number, number];
    });
    drawings.push({
      id: uid("draw"),
      page_number: currentPage,
      points: pdfPts,
      color_hex: color,
      stroke_width: strokeWidth,
    });
    renderDrawingsOverlay();
    renderEditsSidebar();
    setStatus("Dessin ajouté sur la page.");
  };

  window.addEventListener("mousemove", onMove);
  window.addEventListener("mouseup", onUp);
});

// === Conversion Canvas -> ImageOp (RGB + Alpha optionnel) ===
function canvasToImageOp(canvas: HTMLCanvasElement, label: string, maxPdfWidth = 180): ImageOp {
  const ctx = canvas.getContext("2d")!;
  const { width: pw, height: ph } = canvas;
  const imgData = ctx.getImageData(0, 0, pw, ph).data;
  const rgb = new Uint8Array(pw * ph * 3);
  const alpha = new Uint8Array(pw * ph);
  let hasTransparency = false;

  for (let i = 0, p = 0; i < imgData.length; i += 4, p++) {
    rgb[p * 3] = imgData[i];
    rgb[p * 3 + 1] = imgData[i + 1];
    rgb[p * 3 + 2] = imgData[i + 2];
    const a = imgData[i + 3];
    alpha[p] = a;
    if (a < 255) hasTransparency = true;
  }

  const ratio = ph / Math.max(pw, 1);
  const pdfW = Math.min(maxPdfWidth, pw);
  const pdfH = pdfW * ratio;

  // Positionne au centre de la page courante
  let x = 100;
  let y = 300;
  if (currentViewport) {
    const [cx, cy] = currentViewport.convertToPdfPoint(
      currentViewport.width / 2,
      currentViewport.height / 2
    );
    x = Math.max(20, cx - pdfW / 2);
    y = Math.max(20, cy - pdfH / 2);
  }

  return {
    id: uid("img"),
    label,
    page_number: currentPage,
    x,
    y,
    width: pdfW,
    height: pdfH,
    pixel_width: pw,
    pixel_height: ph,
    rgb_base64: uint8ArrayToBase64(rgb),
    alpha_base64: hasTransparency ? uint8ArrayToBase64(alpha) : null,
    preview_data_url: canvas.toDataURL("image/png"),
  };
}

// === Insertion d'image (PNG / JPG / WebP) ===
btnInsertImage.addEventListener("click", () => {
  imageFileInput.value = "";
  imageFileInput.click();
});

imageFileInput.addEventListener("change", () => {
  const file = imageFileInput.files?.[0];
  if (!file) return;
  const isJpeg = file.type === "image/jpeg" || /\.jpe?g$/i.test(file.name);
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = String(reader.result);
    const img = new Image();
    img.onload = () => {
      if (isJpeg && dataUrl.startsWith("data:image/jpeg;base64,")) {
        const jpegB64 = dataUrl.slice("data:image/jpeg;base64,".length);
        const ratio = img.height / Math.max(img.width, 1);
        const pdfW = Math.min(200, img.width);
        const pdfH = pdfW * ratio;
        let x = 100;
        let y = 300;
        if (currentViewport) {
          const [cx, cy] = currentViewport.convertToPdfPoint(
            currentViewport.width / 2,
            currentViewport.height / 2
          );
          x = Math.max(20, cx - pdfW / 2);
          y = Math.max(20, cy - pdfH / 2);
        }
        recordHistory(`Insertion image ${file.name}`);
        const op: ImageOp = {
          id: uid("img"),
          label: file.name,
          page_number: currentPage,
          x,
          y,
          width: pdfW,
          height: pdfH,
          pixel_width: img.width,
          pixel_height: img.height,
          rgb_base64: "",
          alpha_base64: null,
          jpeg_base64: jpegB64,
          preview_data_url: dataUrl,
        };
        images.push(op);
        selectedImageId = op.id;
        renderImagesOverlay();
        renderEditsSidebar();
        setStatus(`Image JPEG "${file.name}" ajoutée (incorporation directe /DCTDecode).`);
        return;
      }

      const maxDim = 900;
      const scale = Math.min(1, maxDim / Math.max(img.width, img.height));
      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(img.width * scale));
      c.height = Math.max(1, Math.round(img.height * scale));
      const ctx = c.getContext("2d")!;
      ctx.drawImage(img, 0, 0, c.width, c.height);

      recordHistory(`Insertion image ${file.name}`);
      const op = canvasToImageOp(c, file.name, 200);
      images.push(op);
      selectedImageId = op.id;
      renderImagesOverlay();
      renderEditsSidebar();
      setStatus(`Image "${file.name}" ajoutée (glissez pour déplacer, coin bas-droit pour redimensionner).`);
    };
    img.src = dataUrl;
  };
  reader.readAsDataURL(file);
});

// === Modale Pad de Signature manuscrite ===
let sigDrawing = false;
let sigHasStroke = false;
const sigCtx = sigCanvas.getContext("2d")!;

function getSigColor(): string {
  const checked = document.querySelector<HTMLInputElement>('input[name="sig-color"]:checked');
  return checked?.value || "#111827";
}

function clearSignaturePad() {
  sigCtx.clearRect(0, 0, sigCanvas.width, sigCanvas.height);
  sigHasStroke = false;
}

btnOpenSignature.addEventListener("click", () => {
  clearSignaturePad();
  signatureModal.classList.remove("hidden");
});

sigClearBtn.addEventListener("click", clearSignaturePad);
sigCancelBtn.addEventListener("click", () => signatureModal.classList.add("hidden"));

sigCanvas.addEventListener("pointerdown", (e) => {
  sigDrawing = true;
  sigHasStroke = true;
  const r = sigCanvas.getBoundingClientRect();
  const x = ((e.clientX - r.left) * sigCanvas.width) / r.width;
  const y = ((e.clientY - r.top) * sigCanvas.height) / r.height;
  sigCtx.strokeStyle = getSigColor();
  sigCtx.lineWidth = 3;
  sigCtx.lineCap = "round";
  sigCtx.lineJoin = "round";
  sigCtx.beginPath();
  sigCtx.moveTo(x, y);
  sigCanvas.setPointerCapture(e.pointerId);
});

sigCanvas.addEventListener("pointermove", (e) => {
  if (!sigDrawing) return;
  const r = sigCanvas.getBoundingClientRect();
  const x = ((e.clientX - r.left) * sigCanvas.width) / r.width;
  const y = ((e.clientY - r.top) * sigCanvas.height) / r.height;
  sigCtx.lineTo(x, y);
  sigCtx.stroke();
});

sigCanvas.addEventListener("pointerup", () => {
  sigDrawing = false;
});

sigInsertBtn.addEventListener("click", () => {
  if (!sigHasStroke) {
    setStatus("Dessinez d'abord votre signature avant d'insérer.");
    return;
  }
  // Recadrage automatique autour des pixels non transparents
  const { width: w, height: h } = sigCanvas;
  const data = sigCtx.getImageData(0, 0, w, h).data;
  let minX = w, minY = h, maxX = 0, maxY = 0;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      if (data[(y * w + x) * 4 + 3] > 0) {
        if (x < minX) minX = x;
        if (y < minY) minY = y;
        if (x > maxX) maxX = x;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX <= minX || maxY <= minY) return;

  const pad = 8;
  const sx = Math.max(0, minX - pad);
  const sy = Math.max(0, minY - pad);
  const sw = Math.min(w - sx, maxX - minX + 1 + pad * 2);
  const sh = Math.min(h - sy, maxY - minY + 1 + pad * 2);

  const cropped = document.createElement("canvas");
  cropped.width = sw;
  cropped.height = sh;
  cropped.getContext("2d")!.drawImage(sigCanvas, sx, sy, sw, sh, 0, 0, sw, sh);

  const op = canvasToImageOp(cropped, "Signature", 160);
  images.push(op);
  selectedImageId = op.id;
  signatureModal.classList.add("hidden");
  renderImagesOverlay();
  renderEditsSidebar();
  setStatus("Signature ajoutée (glissez pour placer, coin bas-droit pour redimensionner).");
});
