export interface PdfMetadata {
  title: string;
  author: string;
  subject: string;
  keywords: string;
}

export interface FormOption {
  value: string;
  label: string;
}

export interface FormFieldInfo {
  id: string;
  widget_obj_id: [number, number];
  name: string;
  field_type: "text" | "checkbox" | "radio" | "choice" | "unknown";
  value: string;
  checked: boolean;
  on_state: string;
  options: FormOption[];
  page_number: number;
  rect: [number, number, number, number];
  multiline: boolean;
  read_only: boolean;
}

export interface PickedFileInfo {
  id: string;
  file_name: string;
}

export interface PickedFolderInfo {
  id: string;
  folder_name: string;
}

export interface EncryptionPermissionsInfo {
  allow_print: boolean;
  allow_copy: boolean;
  allow_modify: boolean;
  allow_annotate: boolean;
}

export interface PdfDocumentPayload {
  doc_id: string;
  file_name: string;
  page_count: number;
  file_size_bytes: number;
  is_encrypted: boolean;
  permissions: EncryptionPermissionsInfo;
  metadata: PdfMetadata;
  form_fields: FormFieldInfo[];
}

export interface TextEditOp {
  id: string;
  page_number: number;
  x: number;
  y: number;
  box_x: number;
  box_y: number;
  box_width: number;
  box_height: number;
  original_text: string;
  new_text: string;
  font_size: number;
  font_family: string;
  angle_deg: number;
  color_hex: string;
  bg_color_hex: string;
  is_new_text: boolean;
}

export interface RedactionOp {
  id: string;
  page_number: number;
  x: number;
  y: number;
  width: number;
  height: number;
  fill_color_hex: string;
  expected_removed_texts: string[];
}

export interface FormFieldUpdate {
  widget_obj_id: [number, number];
  name: string;
  field_type: string;
  value: string;
  checked: boolean;
  on_state: string;
}

export interface PageOperation {
  rotations: Record<number, number>;
  deleted_pages: number[];
  page_order?: number[];
}

export interface PdfSecurityOptions {
  mode: "keep" | "protect" | "remove";
  user_password: string;
  owner_password: string;
  allow_print: boolean;
  allow_copy: boolean;
  allow_modify: boolean;
  allow_annotate: boolean;
}

export interface HighlightOp {
  id: string;
  page_number: number;
  x: number;
  y: number;
  width: number;
  height: number;
  color_hex: string;
  opacity: number;
}

export interface DrawingOp {
  id: string;
  page_number: number;
  points: Array<[number, number]>;
  color_hex: string;
  stroke_width: number;
}

export interface ImageOp {
  id: string;
  label: string;
  page_number: number;
  x: number;
  y: number;
  width: number;
  height: number;
  pixel_width: number;
  pixel_height: number;
  rgb_base64: string;
  alpha_base64: string | null;
  jpeg_base64?: string | null;
  preview_data_url: string;
}

export interface SavePdfRequest {
  source_id: string;
  output_id: string | null;
  text_edits: Array<{
    page_number: number;
    x: number;
    y: number;
    box_x: number;
    box_y: number;
    box_width: number;
    box_height: number;
    new_text: string;
    font_size: number;
    font_family: string;
    angle_deg: number;
    color_hex: string;
    bg_color_hex: string;
    is_new_text: boolean;
  }>;
  highlights: Array<{
    page_number: number;
    x: number;
    y: number;
    width: number;
    height: number;
    color_hex: string;
    opacity: number;
  }>;
  drawings: Array<{
    page_number: number;
    points: Array<[number, number]>;
    color_hex: string;
    stroke_width: number;
  }>;
  images: Array<{
    page_number: number;
    x: number;
    y: number;
    width: number;
    height: number;
    pixel_width: number;
    pixel_height: number;
    rgb_base64: string;
    alpha_base64: string | null;
    jpeg_base64?: string | null;
  }>;
  redactions: Array<{
    page_number: number;
    x: number;
    y: number;
    width: number;
    height: number;
    fill_color_hex: string;
    expected_removed_texts: string[];
  }>;
  form_updates: FormFieldUpdate[];
  page_ops: PageOperation | null;
  metadata: PdfMetadata | null;
  clear_metadata: boolean;
  sanitize_document: boolean;
  create_backup: boolean;
  compress: boolean;
  optimize: boolean;
  image_preset?: "lossless" | "print" | "email" | "screen" | null;
  security: PdfSecurityOptions | null;
}

export interface SavePdfResult {
  doc_id: string;
  file_name: string;
  page_count: number;
  file_size_bytes: number;
  previous_size_bytes: number;
  is_encrypted: boolean;
  permissions: EncryptionPermissionsInfo;
  form_fields: FormFieldInfo[];
  metadata: PdfMetadata;
  warnings: string[];
}

export interface ExtractResult {
  created_count: number;
  page_count: number;
  output_doc_id: string | null;
  output_file_name: string | null;
}

export type EditorMode = "edit-text" | "add-text" | "forms" | "highlight" | "draw" | "redact";
