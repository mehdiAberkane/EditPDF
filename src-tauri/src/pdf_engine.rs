use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use lopdf::content::{Content, Operation};
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{
    Dictionary, Document, EncryptionState, EncryptionVersion, LoadOptions, Object, ObjectId,
    Permissions, Stream, StringFormat,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PdfMetadata {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormFieldInfo {
    pub id: String,
    pub widget_obj_id: (u32, u16),
    pub name: String,
    pub field_type: String, // "text" | "checkbox" | "radio" | "choice" | "unknown"
    pub value: String,
    pub checked: bool,
    pub on_state: String,
    pub options: Vec<FormOption>,
    pub page_number: u32,
    pub rect: [f32; 4], // [x1, y1, x2, y2] en points PDF
    pub multiline: bool,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EncryptionPermissionsInfo {
    pub allow_print: bool,
    pub allow_copy: bool,
    pub allow_modify: bool,
    pub allow_annotate: bool,
}

impl Default for EncryptionPermissionsInfo {
    fn default() -> Self {
        Self {
            allow_print: true,
            allow_copy: true,
            allow_modify: true,
            allow_annotate: true,
        }
    }
}

impl EncryptionPermissionsInfo {
    fn from_permissions(p: Permissions) -> Self {
        Self {
            allow_print: p.contains(Permissions::PRINTABLE),
            allow_copy: p.contains(Permissions::COPYABLE),
            allow_modify: p.contains(Permissions::MODIFIABLE),
            allow_annotate: p.contains(Permissions::ANNOTABLE) || p.contains(Permissions::FILLABLE),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfDocumentPayload {
    pub path: String,
    pub file_name: String,
    pub data_base64: String,
    pub page_count: u32,
    pub file_size_bytes: u64,
    pub is_encrypted: bool,
    pub permissions: EncryptionPermissionsInfo,
    pub metadata: PdfMetadata,
    pub form_fields: Vec<FormFieldInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextEditOp {
    pub page_number: u32, // 1-based
    pub x: f32,           // PDF points (depuis la gauche)
    pub y: f32,           // PDF points (ligne de base depuis le bas)
    pub box_x: f32,       // Rectangle de masquage (origine bas-gauche)
    pub box_y: f32,
    pub box_width: f32,
    pub box_height: f32,
    pub new_text: String,
    pub font_size: f32,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default)]
    pub angle_deg: f32,
    pub color_hex: String,    // ex: "#111827"
    pub bg_color_hex: String, // ex: "#ffffff"
    pub is_new_text: bool,    // true = ajout de texte libre, false = édition in-place
}

fn default_font_family() -> String {
    "Helvetica".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactionOp {
    pub page_number: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default = "default_redaction_color")]
    pub fill_color_hex: String,
    #[serde(default)]
    pub expected_removed_texts: Vec<String>,
}

fn default_redaction_color() -> String {
    "#000000".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormFieldUpdate {
    #[serde(default)]
    pub widget_obj_id: Option<(u32, u16)>,
    pub name: String,
    pub field_type: String,
    pub value: String,
    pub checked: bool,
    pub on_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageOperation {
    pub rotations: HashMap<u32, i64>, // page_number (1-based) -> delta degrés (90, 180, 270)
    pub deleted_pages: Vec<u32>,      // pages 1-based à supprimer
    pub page_order: Option<Vec<u32>>, // nouvel ordre des pages restantes (1-based avant suppression)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfSecurityOptions {
    pub mode: String, // "keep" | "protect" | "remove"
    pub user_password: String,
    pub owner_password: String,
    pub allow_print: bool,
    pub allow_copy: bool,
    pub allow_modify: bool,
    pub allow_annotate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighlightOp {
    pub page_number: u32,
    pub x: f32, // PDF points (bas-gauche)
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color_hex: String, // ex: "#fde047"
    pub opacity: f32,      // ex: 0.38
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrawingOp {
    pub page_number: u32,
    pub points: Vec<[f32; 2]>, // [[x, y], ...] en points PDF
    pub color_hex: String,
    pub stroke_width: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageOp {
    pub page_number: u32,
    pub x: f32, // PDF points (bas-gauche)
    pub y: f32,
    pub width: f32,  // Largeur affichée en points PDF
    pub height: f32, // Hauteur affichée en points PDF
    pub pixel_width: u32,
    pub pixel_height: u32,
    #[serde(default)]
    pub rgb_base64: String,
    pub alpha_base64: Option<String>,
    #[serde(default)]
    pub jpeg_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavePdfRequest {
    pub source_path: String,
    pub output_path: String,
    pub source_password: Option<String>,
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
    pub image_preset: Option<String>, // None/"lossless" | "print" (300dpi) | "email" (150dpi) | "screen" (96dpi)
    pub security: Option<PdfSecurityOptions>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompressionEstimate {
    pub current_bytes: u64,
    pub image_count: u32,
    pub images_total_bytes: u64,
    pub estimated_print: u64,
    pub estimated_email: u64,
    pub estimated_screen: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavePdfResult {
    pub output_path: String,
    pub file_name: String,
    pub page_count: u32,
    pub file_size_bytes: u64,
    pub previous_size_bytes: u64,
    pub is_encrypted: bool,
    pub permissions: EncryptionPermissionsInfo,
    pub data_base64: String,
    pub form_fields: Vec<FormFieldInfo>,
    pub metadata: PdfMetadata,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Encode une chaîne UTF-8 en Windows-1252 (WinAnsiEncoding) pour les polices PDF standard.
fn encode_winansi(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let b = match ch {
            '\u{0000}'..='\u{007F}' => ch as u8,
            '€' => 0x80,
            '‚' => 0x82,
            'ƒ' => 0x83,
            '„' => 0x84,
            '…' => 0x85,
            '†' => 0x86,
            '‡' => 0x87,
            'ˆ' => 0x88,
            '‰' => 0x89,
            'Š' => 0x8A,
            '‹' => 0x8B,
            'Œ' => 0x8C,
            'Ž' => 0x8E,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '˜' => 0x98,
            '™' => 0x99,
            'š' => 0x9A,
            '›' => 0x9B,
            'œ' => 0x9C,
            'ž' => 0x9E,
            'Ÿ' => 0x9F,
            '\u{00A0}'..='\u{00FF}' => ch as u8,
            _ => b'?',
        };
        out.push(b);
    }
    out
}

/// Encode une chaîne texte PDF (Info, `/V`, `/T`) : ASCII direct si possible, sinon UTF-16BE avec BOM `FE FF`.
fn encode_pdf_text_string(text: &str) -> Object {
    if text.is_ascii() {
        return Object::String(text.as_bytes().to_vec(), StringFormat::Literal);
    }
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.push(0xFE);
    bytes.push(0xFF);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// Table complète PDFDocEncoding (ISO 32000 Annexe D.2) pour les octets `0x18..=0x1F` et `0x80..=0xA0`.
fn pdf_doc_encoding_char(b: u8) -> char {
    match b {
        0x18 => '\u{02D8}', // breve
        0x19 => '\u{02C7}', // caron
        0x1A => '\u{02C6}', // circumflex
        0x1B => '\u{02D9}', // dotaccent
        0x1C => '\u{02DD}', // hungarumlaut
        0x1D => '\u{02DB}', // ogonek
        0x1E => '\u{02DA}', // ring
        0x1F => '\u{02DC}', // tilde
        0x80 => '\u{2022}', // bullet
        0x81 => '\u{2020}', // dagger
        0x82 => '\u{2021}', // daggerdbl
        0x83 => '\u{2026}', // ellipsis
        0x84 => '\u{2014}', // emdash
        0x85 => '\u{2013}', // endash
        0x86 => '\u{0192}', // florin
        0x87 => '\u{2044}', // fraction
        0x88 => '\u{2039}', // guilsinglleft
        0x89 => '\u{203A}', // guilsinglright
        0x8A => '\u{2212}', // minus
        0x8B => '\u{2030}', // perthousand
        0x8C => '\u{201E}', // quotedblbase
        0x8D => '\u{201C}', // quotedblleft
        0x8E => '\u{201D}', // quotedblright
        0x8F => '\u{2018}', // quoteleft
        0x90 => '\u{2019}', // quoteright
        0x91 => '\u{201A}', // quotesinglbase
        0x92 => '\u{2122}', // trademark
        0x93 => '\u{FB01}', // fi
        0x94 => '\u{FB02}', // fl
        0x95 => '\u{0141}', // Lslash
        0x96 => '\u{0152}', // OE
        0x97 => '\u{0160}', // Scaron
        0x98 => '\u{0178}', // Ydieresis
        0x99 => '\u{017D}', // Zcaron
        0x9A => '\u{0131}', // dotlessi
        0x9B => '\u{0142}', // lslash
        0x9C => '\u{0153}', // oe
        0x9D => '\u{0161}', // scaron
        0x9E => '\u{017E}', // zcaron
        0x9F => '\u{FFFD}', // undefined
        0xA0 => '\u{20AC}', // Euro
        _ => b as char,
    }
}

/// Décode une chaîne PDF : BOM UTF-16BE (`FE FF`), BOM UTF-8 (`EF BB BF`, PDF 2.0), ou PDFDocEncoding complet.
fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[hi, lo]| u16::from_be_bytes([hi, lo]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    bytes.iter().map(|&b| pdf_doc_encoding_char(b)).collect()
}

const MAX_PDF_FILE_BYTES: u64 = 256 * 1024 * 1024; // 256 Mo max par fichier

fn check_file_size_limit(path: &str) -> Result<u64, String> {
    let size = fs::metadata(path)
        .map_err(|e| format!("Impossible de lire le fichier PDF: {e}"))?
        .len();
    if size > MAX_PDF_FILE_BYTES {
        return Err(format!(
            "Fichier trop volumineux ({:.1} Mo) : la limite actuelle est de {} Mo.",
            size as f64 / (1024.0 * 1024.0),
            MAX_PDF_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(size)
}

fn is_valid_hex_color(hex: &str) -> bool {
    let clean = hex.trim().trim_start_matches('#');
    clean.len() == 6 && clean.is_ascii() && clean.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_finite_coord(v: f32, field: &str) -> Result<(), String> {
    if !v.is_finite() || v.abs() > 100_000.0 {
        return Err(format!("Valeur numérique invalide pour « {field} »."));
    }
    Ok(())
}

fn validate_save_request(req: &SavePdfRequest) -> Result<(), String> {
    for e in &req.text_edits {
        validate_finite_coord(e.x, "x")?;
        validate_finite_coord(e.y, "y")?;
        validate_finite_coord(e.box_x, "box_x")?;
        validate_finite_coord(e.box_y, "box_y")?;
        if !e.font_size.is_finite() || e.font_size < 1.0 || e.font_size > 500.0 {
            return Err("Taille de police hors limites (1 à 500 pt).".to_string());
        }
        if !is_valid_hex_color(&e.color_hex) || !is_valid_hex_color(&e.bg_color_hex) {
            return Err("Couleur hexadécimale invalide (format attendu #rrggbb).".to_string());
        }
    }
    for h in &req.highlights {
        validate_finite_coord(h.x, "highlight.x")?;
        validate_finite_coord(h.y, "highlight.y")?;
        if !h.opacity.is_finite() || h.opacity <= 0.0 || h.opacity > 1.0 {
            return Err("Opacité de surlignage invalide (0 à 1).".to_string());
        }
        if !is_valid_hex_color(&h.color_hex) {
            return Err("Couleur de surlignage invalide.".to_string());
        }
    }
    for d in &req.drawings {
        if !d.stroke_width.is_finite() || d.stroke_width <= 0.0 || d.stroke_width > 100.0 {
            return Err("Épaisseur de trait invalide (0.1 à 100 pt).".to_string());
        }
        if !is_valid_hex_color(&d.color_hex) {
            return Err("Couleur de dessin invalide.".to_string());
        }
        for pt in &d.points {
            validate_finite_coord(pt[0], "drawing.x")?;
            validate_finite_coord(pt[1], "drawing.y")?;
        }
    }
    for im in &req.images {
        validate_finite_coord(im.x, "image.x")?;
        validate_finite_coord(im.y, "image.y")?;
        if !im.width.is_finite() || !im.height.is_finite() || im.width <= 0.0 || im.height <= 0.0 {
            return Err("Dimensions d'affichage d'image invalides.".to_string());
        }
        if im.pixel_width == 0
            || im.pixel_height == 0
            || im.pixel_width > 16_384
            || im.pixel_height > 16_384
        {
            return Err("Dimensions en pixels d'image hors limites.".to_string());
        }
    }
    Ok(())
}

fn parse_hex_color(hex: &str) -> (f32, f32, f32) {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 && clean.is_ascii() {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
        }
    }
    (0.0, 0.0, 0.0)
}

fn read_metadata(doc: &Document) -> PdfMetadata {
    let mut meta = PdfMetadata::default();
    if let Ok(info_ref) = doc.trailer.get(b"Info") {
        if let Ok(info_id) = info_ref.as_reference() {
            if let Ok(Object::Dictionary(dict)) = doc.get_object(info_id) {
                let get_str = |key: &[u8]| -> String {
                    dict.get(key)
                        .ok()
                        .and_then(|o| match o {
                            Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
                            _ => None,
                        })
                        .unwrap_or_default()
                };
                meta.title = get_str(b"Title");
                meta.author = get_str(b"Author");
                meta.subject = get_str(b"Subject");
                meta.keywords = get_str(b"Keywords");
            }
        }
    }
    meta
}

fn write_metadata(doc: &mut Document, meta: &PdfMetadata) {
    let info_id = if let Ok(Object::Reference(id)) = doc.trailer.get(b"Info") {
        *id
    } else {
        let id = doc.add_object(Object::Dictionary(Dictionary::new()));
        doc.trailer.set("Info", Object::Reference(id));
        id
    };

    if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(info_id) {
        dict.set("Title", encode_pdf_text_string(&meta.title));
        dict.set("Author", encode_pdf_text_string(&meta.author));
        dict.set("Subject", encode_pdf_text_string(&meta.subject));
        dict.set("Keywords", encode_pdf_text_string(&meta.keywords));
    }
}

/// Supprime intégralement le dictionnaire `/Info` (Title, Author, Creator, Producer, dates...)
/// ainsi que le flux XMP `/Metadata` du catalogue. Les objets devenus orphelins sont ensuite
/// purgés par `doc.prune_objects()`.
/// Supprime les métadonnées (Info + XMP), pièces jointes, JavaScript, actions automatiques et signets.
fn sanitize_pdf_document(doc: &mut Document) {
    clear_all_metadata(doc);
    if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(|o| o.as_reference()) {
        let names_ref = doc
            .get_object(cat_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"Names").ok())
            .and_then(|o| o.as_reference().ok());

        if let Some(nid) = names_ref {
            if let Ok(Object::Dictionary(nd)) = doc.get_object_mut(nid) {
                nd.remove(b"EmbeddedFiles");
                nd.remove(b"JavaScript");
            }
        }
        if let Ok(Object::Dictionary(cat_dict)) = doc.get_object_mut(cat_id) {
            cat_dict.remove(b"OpenAction");
            cat_dict.remove(b"AA");
            cat_dict.remove(b"Outlines");
            if let Ok(Object::Dictionary(nd)) = cat_dict.get_mut(b"Names") {
                nd.remove(b"EmbeddedFiles");
                nd.remove(b"JavaScript");
            }
        }
    }
}

fn canonical_standard_font(name: &str) -> (&'static str, &'static str) {
    match name {
        "Helvetica-Bold" => ("Helvetica-Bold", "F_EditPDF_HelvB"),
        "Helvetica-Oblique" => ("Helvetica-Oblique", "F_EditPDF_HelvI"),
        "Helvetica-BoldOblique" => ("Helvetica-BoldOblique", "F_EditPDF_HelvBI"),
        "Times-Roman" => ("Times-Roman", "F_EditPDF_Times"),
        "Times-Bold" => ("Times-Bold", "F_EditPDF_TimesB"),
        "Times-Italic" => ("Times-Italic", "F_EditPDF_TimesI"),
        "Times-BoldItalic" => ("Times-BoldItalic", "F_EditPDF_TimesBI"),
        "Courier" => ("Courier", "F_EditPDF_Cour"),
        "Courier-Bold" => ("Courier-Bold", "F_EditPDF_CourB"),
        "Courier-Oblique" => ("Courier-Oblique", "F_EditPDF_CourI"),
        "Courier-BoldOblique" => ("Courier-BoldOblique", "F_EditPDF_CourBI"),
        _ => ("Helvetica", "F_EditPDF_Helv"),
    }
}

fn has_non_winansi_chars(text: &str) -> bool {
    text.chars().any(|ch| {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            return false;
        }
        let encoded = encode_winansi(&ch.to_string());
        encoded == *b"?" && ch != '?'
    })
}

/// Enregistre une police Type1 standard WinAnsi dans `/Resources -> /Font` de la page.
fn ensure_standard_font(
    doc: &mut Document,
    page_id: ObjectId,
    font_family: &str,
) -> Result<&'static str, String> {
    let (base_font, alias) = canonical_standard_font(font_family);
    let mut font_dict = Dictionary::new();
    font_dict.set("Type", Object::Name(b"Font".to_vec()));
    font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    font_dict.set("BaseFont", Object::Name(base_font.as_bytes().to_vec()));
    font_dict.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    let font_id = doc.add_object(Object::Dictionary(font_dict));
    ensure_page_resource_entry(doc, page_id, b"Font", alias, font_id)?;
    Ok(alias)
}

/// Applique les caviardages définitifs sur une page : retire les opérateurs texte et annotations
/// dans les zones caviardées, puis trace un rectangle plein opaque.
fn apply_redactions_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    redactions: &[&RedactionOp],
) -> Result<bool, String> {
    if redactions.is_empty() {
        return Ok(false);
    }

    // 1. Convertit chaque zone de caviardage en TextEditOp factice pour retirer les opérateurs texte du flux
    let synth_edits: Vec<TextEditOp> = redactions
        .iter()
        .map(|r| TextEditOp {
            page_number: r.page_number,
            x: r.x,
            y: r.y,
            box_x: r.x,
            box_y: r.y,
            box_width: r.width,
            box_height: r.height,
            new_text: String::new(),
            font_size: 12.0,
            font_family: "Helvetica".to_string(),
            angle_deg: 0.0,
            color_hex: "#000000".to_string(),
            bg_color_hex: r.fill_color_hex.clone(),
            is_new_text: false,
        })
        .collect();
    let edit_refs: Vec<&TextEditOp> = synth_edits.iter().collect();
    let (_, rewritten) = strip_text_operators_in_zones(doc, page_id, &edit_refs);

    // 2. Retire les annotations / widgets AcroForm dont le /Rect intersecte une zone caviardée
    let mut removed_annot_ids: HashSet<ObjectId> = HashSet::new();
    let annots_refs: Option<Vec<Object>> = doc
        .get_object(page_id)
        .ok()
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Annots").ok())
        .and_then(|o| match o {
            Object::Array(a) => Some(a.clone()),
            Object::Reference(id) => doc
                .get_object(*id)
                .ok()
                .and_then(|x| x.as_array().ok())
                .cloned(),
            _ => None,
        });

    if let Some(arr) = annots_refs {
        let mut kept: Vec<Object> = Vec::with_capacity(arr.len());
        for obj in arr {
            let intersects = obj.as_reference().ok().and_then(|id| {
                let rect = doc
                    .get_object(id)
                    .ok()
                    .and_then(|o| o.as_dict().ok())
                    .and_then(extract_rect)?;
                let hit = redactions.iter().any(|r| {
                    rect[2] >= r.x
                        && rect[0] <= r.x + r.width
                        && rect[3] >= r.y
                        && rect[1] <= r.y + r.height
                });
                Some((id, hit))
            });
            match intersects {
                Some((id, true)) => {
                    removed_annot_ids.insert(id);
                }
                _ => kept.push(obj),
            }
        }
        if !removed_annot_ids.is_empty() {
            if let Ok(Object::Dictionary(pd)) = doc.get_object_mut(page_id) {
                pd.set("Annots", Object::Array(kept));
            }
            // Nettoie aussi /AcroForm /Fields des widgets supprimés
            let remaining_fields: Vec<Object> = acroform_fields(doc)
                .into_iter()
                .filter(|o| {
                    o.as_reference()
                        .map(|id| !removed_annot_ids.contains(&id))
                        .unwrap_or(true)
                })
                .collect();
            if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(|o| o.as_reference()) {
                let af_ref = doc
                    .get_object(cat_id)
                    .ok()
                    .and_then(|o| o.as_dict().ok())
                    .and_then(|d| d.get(b"AcroForm").ok())
                    .and_then(|o| o.as_reference().ok());
                if let Some(af_id) = af_ref {
                    if let Ok(Object::Dictionary(af)) = doc.get_object_mut(af_id) {
                        af.set("Fields", Object::Array(remaining_fields));
                    }
                } else if let Ok(Object::Dictionary(cat)) = doc.get_object_mut(cat_id) {
                    if let Ok(Object::Dictionary(af)) = cat.get_mut(b"AcroForm") {
                        af.set("Fields", Object::Array(remaining_fields));
                    }
                }
            }
        }
    }

    // 3. Dessine les rectangles pleins opaques par-dessus les zones caviardées
    let mut ops: Vec<Operation> = Vec::new();
    ops.push(Operation::new("q", vec![]));
    for r in redactions {
        let (cr, cg, cb) = parse_hex_color(&r.fill_color_hex);
        ops.push(Operation::new(
            "rg",
            vec![
                Object::Real(cr as f64),
                Object::Real(cg as f64),
                Object::Real(cb as f64),
            ],
        ));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(r.x as f64),
                Object::Real(r.y as f64),
                Object::Real(r.width as f64),
                Object::Real(r.height as f64),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }
    ops.push(Operation::new("Q", vec![]));

    let overlay_bytes = Content { operations: ops }
        .encode()
        .map_err(|e| format!("Erreur d'encodage du flux de caviardage: {e}"))?;
    let prefix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"q\n".to_vec(),
    )));
    let suffix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"\nQ\n".to_vec(),
    )));
    let overlay_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        overlay_bytes,
    )));

    let existing_contents = doc
        .get_object(page_id)
        .and_then(|o| o.as_dict())
        .ok()
        .and_then(|d| d.get(b"Contents").ok().cloned());
    let mut new_contents: Vec<Object> = Vec::new();
    match existing_contents {
        Some(Object::Reference(cid)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.push(Object::Reference(cid));
            new_contents.push(Object::Reference(suffix_id));
        }
        Some(Object::Array(arr)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.extend(arr);
            new_contents.push(Object::Reference(suffix_id));
        }
        _ => {}
    }
    new_contents.push(Object::Reference(overlay_id));
    if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
        page_dict.set("Contents", Object::Array(new_contents));
    }

    Ok(rewritten || !removed_annot_ids.is_empty())
}

fn clear_all_metadata(doc: &mut Document) {
    doc.trailer.remove(b"Info");
    if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(|o| o.as_reference()) {
        if let Ok(Object::Dictionary(cat_dict)) = doc.get_object_mut(cat_id) {
            cat_dict.remove(b"Metadata");
        }
    }
}

fn extract_rect(dict: &Dictionary) -> Option<[f32; 4]> {
    let arr = dict.get(b"Rect").ok()?.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let to_f32 = |o: &Object| -> f32 {
        match o {
            Object::Real(v) => *v as f32,
            Object::Integer(v) => *v as f32,
            _ => 0.0,
        }
    };
    let x1 = to_f32(&arr[0]);
    let y1 = to_f32(&arr[1]);
    let x2 = to_f32(&arr[2]);
    let y2 = to_f32(&arr[3]);
    Some([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
}

fn detect_on_state(doc: &Document, dict: &Dictionary) -> String {
    if let Ok(ap_obj) = dict.get(b"AP") {
        let ap_dict = match ap_obj {
            Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_dict().ok()),
            Object::Dictionary(d) => Some(d),
            _ => None,
        };
        if let Some(ap) = ap_dict {
            for key in [b"N", b"D"] {
                if let Ok(state_obj) = ap.get(key) {
                    let state_dict = match state_obj {
                        Object::Reference(id) => {
                            doc.get_object(*id).ok().and_then(|o| o.as_dict().ok())
                        }
                        Object::Dictionary(d) => Some(d),
                        _ => None,
                    };
                    if let Some(sd) = state_dict {
                        for (k, _) in sd.iter() {
                            let name = String::from_utf8_lossy(k).to_string();
                            if name != "Off" {
                                return name;
                            }
                        }
                    }
                }
            }
        }
    }
    "Yes".to_string()
}

fn resolve_full_field_name(doc: &Document, dict: &Dictionary) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Ok(Object::String(bytes, _)) = dict.get(b"T") {
        parts.push(decode_pdf_string(bytes));
    }
    let mut cur_parent = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    let mut depth = 0;
    while let Some(parent_id) = cur_parent {
        if depth >= 16 {
            break;
        }
        depth += 1;
        if let Ok(Object::Dictionary(pdict)) = doc.get_object(parent_id) {
            if let Ok(Object::String(bytes, _)) = pdict.get(b"T") {
                parts.push(decode_pdf_string(bytes));
            }
            cur_parent = pdict
                .get(b"Parent")
                .ok()
                .and_then(|o| o.as_reference().ok());
        } else {
            break;
        }
    }
    parts.reverse();
    parts.join(".")
}

fn resolve_inherited_obj<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Option<&'a Object> {
    if let Ok(v) = dict.get(key) {
        return Some(v);
    }
    let mut cur_id = match dict.get(b"Parent").ok()? {
        Object::Reference(id) => *id,
        _ => return None,
    };
    for _ in 0..16 {
        let pdict = doc.get_object(cur_id).ok()?.as_dict().ok()?;
        if let Ok(v) = pdict.get(key) {
            return Some(v);
        }
        cur_id = match pdict.get(b"Parent").ok()? {
            Object::Reference(id) => *id,
            _ => return None,
        };
    }
    None
}

fn extract_form_fields(doc: &Document) -> Vec<FormFieldInfo> {
    let mut fields = Vec::new();
    let pages = doc.get_pages();

    for (&page_num, &page_id) in &pages {
        let page_dict = match doc.get_object(page_id).and_then(|o| o.as_dict()) {
            Ok(d) => d,
            Err(_) => continue,
        };

        let annots_obj = match page_dict.get(b"Annots") {
            Ok(o) => o,
            Err(_) => continue,
        };

        let annots_arr = match annots_obj {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(Object::Array(a)) => a.clone(),
                _ => continue,
            },
            Object::Array(a) => a.clone(),
            _ => continue,
        };

        for (idx, annot_ref) in annots_arr.iter().enumerate() {
            let annot_id = match annot_ref.as_reference() {
                Ok(id) => id,
                Err(_) => continue,
            };
            let annot_dict = match doc.get_object(annot_id).and_then(|o| o.as_dict()) {
                Ok(d) => d,
                Err(_) => continue,
            };

            let subtype = annot_dict
                .get(b"Subtype")
                .ok()
                .and_then(|o| o.as_name().ok())
                .unwrap_or(b"");
            if subtype != b"Widget" {
                continue;
            }

            let rect = match extract_rect(annot_dict) {
                Some(r) => r,
                None => continue,
            };

            let name = resolve_full_field_name(doc, annot_dict);
            if name.is_empty() {
                continue;
            }

            let ft = resolve_inherited_obj(doc, annot_dict, b"FT")
                .and_then(|o| o.as_name().ok())
                .unwrap_or(b"");

            let ff = resolve_inherited_obj(doc, annot_dict, b"Ff")
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0);

            let read_only = (ff & 1) != 0;
            let multiline = (ff & (1 << 12)) != 0;
            let is_radio = (ff & (1 << 15)) != 0;
            let is_pushbutton = (ff & (1 << 16)) != 0;
            if is_pushbutton {
                continue;
            }

            let field_type = match ft {
                b"Tx" => "text",
                b"Btn" => {
                    if is_radio {
                        "radio"
                    } else {
                        "checkbox"
                    }
                }
                b"Ch" => "choice",
                _ => "unknown",
            }
            .to_string();

            let on_state = detect_on_state(doc, annot_dict);

            let mut value = String::new();
            let mut checked = false;

            if let Some(v_obj) = resolve_inherited_obj(doc, annot_dict, b"V") {
                match v_obj {
                    Object::String(bytes, _) => {
                        value = decode_pdf_string(bytes);
                    }
                    Object::Name(bytes) => {
                        let s = String::from_utf8_lossy(bytes).to_string();
                        value = s.clone();
                        checked = s != "Off" && !s.is_empty();
                    }
                    _ => {}
                }
            }

            if field_type == "checkbox" || field_type == "radio" {
                if let Ok(Object::Name(as_bytes)) = annot_dict.get(b"AS") {
                    let s = String::from_utf8_lossy(as_bytes).to_string();
                    checked = s != "Off" && !s.is_empty();
                    if checked {
                        value = s;
                    }
                }
            }

            let mut options = Vec::new();
            if let Some(Object::Array(opt_arr)) = resolve_inherited_obj(doc, annot_dict, b"Opt") {
                for opt in opt_arr {
                    match opt {
                        Object::String(bytes, _) => {
                            let s = decode_pdf_string(bytes);
                            options.push(FormOption {
                                value: s.clone(),
                                label: s,
                            });
                        }
                        Object::Array(pair) if !pair.is_empty() => {
                            let export_val = match &pair[0] {
                                Object::String(bytes, _) => decode_pdf_string(bytes),
                                _ => String::new(),
                            };
                            let display_val = match pair.last() {
                                Some(Object::String(bytes, _)) => decode_pdf_string(bytes),
                                _ => export_val.clone(),
                            };
                            options.push(FormOption {
                                value: export_val,
                                label: display_val,
                            });
                        }
                        _ => {}
                    }
                }
            }

            fields.push(FormFieldInfo {
                id: format!("field_{}_{}_{}", page_num, idx, annot_id.0),
                widget_obj_id: annot_id,
                name,
                field_type,
                value,
                checked,
                on_state,
                options,
                page_number: page_num,
                rect,
                multiline,
                read_only,
            });
        }
    }

    fields
}

/// Assure qu'une police Helvetica WinAnsi (/F_EditPDF_Helv) existe dans les ressources de la page.
#[allow(dead_code)]
fn ensure_edit_font(doc: &mut Document, page_id: ObjectId) -> Result<(), String> {
    let mut font_dict = Dictionary::new();
    font_dict.set("Type", Object::Name(b"Font".to_vec()));
    font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    font_dict.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    let font_id = doc.add_object(Object::Dictionary(font_dict));

    // Récupère ou crée le dictionnaire Resources de la page
    let resources_ref: Option<ObjectId> = {
        let page = doc
            .get_object(page_id)
            .and_then(|o| o.as_dict())
            .map_err(|e| format!("Page introuvable: {e}"))?;
        match page.get(b"Resources") {
            Ok(Object::Reference(id)) => Some(*id),
            _ => None,
        }
    };

    if let Some(res_id) = resources_ref {
        let font_res_ref: Option<ObjectId> = {
            let res_dict = doc
                .get_object(res_id)
                .and_then(|o| o.as_dict())
                .map_err(|e| format!("Resources invalides: {e}"))?;
            match res_dict.get(b"Font") {
                Ok(Object::Reference(id)) => Some(*id),
                _ => None,
            }
        };

        if let Some(fdict_id) = font_res_ref {
            if let Ok(Object::Dictionary(fdict)) = doc.get_object_mut(fdict_id) {
                fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
            }
        } else if let Ok(Object::Dictionary(res_dict)) = doc.get_object_mut(res_id) {
            if let Ok(Object::Dictionary(fdict)) = res_dict.get_mut(b"Font") {
                fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
            } else {
                let mut fdict = Dictionary::new();
                fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
                res_dict.set("Font", Object::Dictionary(fdict));
            }
        }
    } else {
        // Resources inline ou absent sur la page
        let font_res_ref: Option<ObjectId> = {
            let page = doc
                .get_object(page_id)
                .and_then(|o| o.as_dict())
                .map_err(|e| format!("Page introuvable: {e}"))?;
            match page.get(b"Resources") {
                Ok(Object::Dictionary(res_dict)) => match res_dict.get(b"Font") {
                    Ok(Object::Reference(id)) => Some(*id),
                    _ => None,
                },
                _ => None,
            }
        };

        if let Some(fdict_id) = font_res_ref {
            if let Ok(Object::Dictionary(fdict)) = doc.get_object_mut(fdict_id) {
                fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
            }
        } else if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
            if let Ok(Object::Dictionary(res_dict)) = page_dict.get_mut(b"Resources") {
                if let Ok(Object::Dictionary(fdict)) = res_dict.get_mut(b"Font") {
                    fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
                } else {
                    let mut fdict = Dictionary::new();
                    fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
                    res_dict.set("Font", Object::Dictionary(fdict));
                }
            } else {
                let mut fdict = Dictionary::new();
                fdict.set("F_EditPDF_Helv", Object::Reference(font_id));
                let mut res_dict = Dictionary::new();
                res_dict.set("Font", Object::Dictionary(fdict));
                page_dict.set("Resources", Object::Dictionary(res_dict));
            }
        }
    }

    Ok(())
}

const IDENTITY_MATRIX: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Multiplication de matrices affines PDF 3×3 (format `[a, b, c, d, e, f]`, vecteurs lignes `v * m1 * m2`).
fn mat_mul(m1: [f64; 6], m2: [f64; 6]) -> [f64; 6] {
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

fn obj_to_f64(o: &Object) -> Option<f64> {
    match o {
        Object::Real(v) => Some(*v),
        Object::Integer(v) => Some(*v as f64),
        _ => None,
    }
}

fn point_matches_edit_zone(px: f64, py: f64, edit: &TextEditOp) -> bool {
    let tol = 4.0_f64;
    let near_origin = (px - edit.x as f64).abs() <= tol && (py - edit.y as f64).abs() <= tol;
    if near_origin {
        return true;
    }
    if edit.box_width > 0.0 && edit.box_height > 0.0 {
        let min_x = edit.box_x as f64 - tol;
        let max_x = edit.box_x as f64 + edit.box_width as f64 + tol;
        let min_y = edit.box_y as f64 - tol;
        let max_y = edit.box_y as f64 + edit.box_height as f64 + tol;
        return px >= min_x && px <= max_x && py >= min_y && py <= max_y;
    }
    false
}

/// Tente de retirer directement du flux de contenu de la page les opérateurs de texte
/// (`Tj`, `TJ`, `'`, `"`) situés dans les zones des éditions in-place.
/// Retourne `(stripped_per_edit, stream_was_rewritten)`.
fn strip_text_operators_in_zones(
    doc: &mut Document,
    page_id: ObjectId,
    edits: &[&TextEditOp],
) -> (Vec<bool>, bool) {
    let mut stripped = vec![false; edits.len()];
    let has_in_place = edits.iter().any(|e| !e.is_new_text);
    if !has_in_place {
        return (stripped, false);
    }

    let raw = doc.get_page_content(page_id);
    if raw.is_empty() {
        return (stripped, false);
    }
    let content = match Content::decode(&raw) {
        Ok(c) => c,
        Err(_) => return (stripped, false),
    };

    let mut ctm_stack: Vec<[f64; 6]> = Vec::new();
    let mut ctm = IDENTITY_MATRIX;
    let mut tm = IDENTITY_MATRIX;
    let mut tlm = IDENTITY_MATRIX;
    let mut tl = 0.0_f64;

    let mut new_ops: Vec<Operation> = Vec::with_capacity(content.operations.len());
    let mut removed_any = false;

    for op in content.operations {
        let name = op.operator.as_str();
        match name {
            "q" => {
                ctm_stack.push(ctm);
                new_ops.push(op);
            }
            "Q" => {
                ctm = ctm_stack.pop().unwrap_or(IDENTITY_MATRIX);
                new_ops.push(op);
            }
            "cm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    obj_to_f64(&op.operands[0]),
                    obj_to_f64(&op.operands[1]),
                    obj_to_f64(&op.operands[2]),
                    obj_to_f64(&op.operands[3]),
                    obj_to_f64(&op.operands[4]),
                    obj_to_f64(&op.operands[5]),
                ) {
                    ctm = mat_mul([a, b, c, d, e, f], ctm);
                }
                new_ops.push(op);
            }
            "BT" => {
                tm = IDENTITY_MATRIX;
                tlm = IDENTITY_MATRIX;
                new_ops.push(op);
            }
            "Tm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    obj_to_f64(&op.operands[0]),
                    obj_to_f64(&op.operands[1]),
                    obj_to_f64(&op.operands[2]),
                    obj_to_f64(&op.operands[3]),
                    obj_to_f64(&op.operands[4]),
                    obj_to_f64(&op.operands[5]),
                ) {
                    tm = [a, b, c, d, e, f];
                    tlm = tm;
                }
                new_ops.push(op);
            }
            "Td" if op.operands.len() == 2 => {
                if let (Some(tx), Some(ty)) =
                    (obj_to_f64(&op.operands[0]), obj_to_f64(&op.operands[1]))
                {
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
                new_ops.push(op);
            }
            "TD" if op.operands.len() == 2 => {
                if let (Some(tx), Some(ty)) =
                    (obj_to_f64(&op.operands[0]), obj_to_f64(&op.operands[1]))
                {
                    tl = -ty;
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
                new_ops.push(op);
            }
            "TL" if op.operands.len() == 1 => {
                if let Some(leading) = obj_to_f64(&op.operands[0]) {
                    tl = leading;
                }
                new_ops.push(op);
            }
            "T*" => {
                tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -tl], tlm);
                tm = tlm;
                new_ops.push(op);
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if name == "'" || name == "\"" {
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -tl], tlm);
                    tm = tlm;
                }
                let trm = mat_mul(tm, ctm);
                let (px, py) = (trm[4], trm[5]);

                let mut matched = false;
                for (i, edit) in edits.iter().enumerate() {
                    if !edit.is_new_text && point_matches_edit_zone(px, py, edit) {
                        stripped[i] = true;
                        matched = true;
                    }
                }

                if matched {
                    removed_any = true;
                    // Pour `'` et `"`, on conserve le saut de ligne (`T*`) sans la chaîne de texte
                    if name == "'" || name == "\"" {
                        new_ops.push(Operation::new("T*", vec![]));
                    }
                } else {
                    new_ops.push(op);
                }
            }
            _ => new_ops.push(op),
        }
    }

    if !removed_any {
        return (stripped, false);
    }

    let rewritten_bytes = match (Content {
        operations: new_ops,
    })
    .encode()
    {
        Ok(b) => b,
        Err(_) => return (vec![false; edits.len()], false),
    };

    let cleaned_stream_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        rewritten_bytes,
    )));
    if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
        page_dict.set("Contents", Object::Reference(cleaned_stream_id));
    }

    (stripped, true)
}

/// Applique les éditions de texte sur une page : retire d'abord les opérateurs de texte
/// existants dans les zones éditées (avec repli visuel + avertissement si impossible),
/// puis ajoute le flux overlay contenant le nouveau texte.
fn apply_text_edits_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    page_num: u32,
    edits: &[&TextEditOp],
) -> Result<(bool, Vec<String>), String> {
    if edits.is_empty() {
        return Ok((false, Vec::new()));
    }

    let (stripped, stream_rewritten) = strip_text_operators_in_zones(doc, page_id, edits);
    let mut warnings: Vec<String> = Vec::new();
    let mut fallback_count = 0usize;
    let mut non_winansi_count = 0usize;

    let mut ops: Vec<Operation> = Vec::new();
    ops.push(Operation::new("q", vec![]));

    for (idx, edit) in edits.iter().enumerate() {
        // 1. Masquage de repli uniquement si l'ancien texte n'a pas pu être retiré du flux
        if !edit.is_new_text && !stripped[idx] && edit.box_width > 0.0 && edit.box_height > 0.0 {
            fallback_count += 1;
            let (br, bg, bb) = parse_hex_color(&edit.bg_color_hex);
            let pad_x = 1.5_f64;
            let pad_y = 1.5_f64;
            ops.push(Operation::new("q", vec![]));
            ops.push(Operation::new(
                "rg",
                vec![
                    Object::Real(br as f64),
                    Object::Real(bg as f64),
                    Object::Real(bb as f64),
                ],
            ));
            ops.push(Operation::new(
                "re",
                vec![
                    Object::Real(edit.box_x as f64 - pad_x),
                    Object::Real(edit.box_y as f64 - pad_y),
                    Object::Real(edit.box_width as f64 + pad_x * 2.0),
                    Object::Real(edit.box_height as f64 + pad_y * 2.0),
                ],
            ));
            ops.push(Operation::new("f", vec![]));
            ops.push(Operation::new("Q", vec![]));
        }

        // 2. Écriture du nouveau texte (police standard choisie + orientation conservée)
        if !edit.new_text.is_empty() {
            if has_non_winansi_chars(&edit.new_text) {
                non_winansi_count += 1;
            }
            let font_alias = ensure_standard_font(doc, page_id, &edit.font_family)?;
            let (r, g, b) = parse_hex_color(&edit.color_hex);
            let font_size = (edit.font_size as f64).max(4.0);
            let line_height = font_size * 1.22;
            let rad = (edit.angle_deg as f64).to_radians();
            let cos_a = rad.cos();
            let sin_a = rad.sin();

            ops.push(Operation::new("q", vec![]));
            ops.push(Operation::new(
                "rg",
                vec![
                    Object::Real(r as f64),
                    Object::Real(g as f64),
                    Object::Real(b as f64),
                ],
            ));
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "Tf",
                vec![
                    Object::Name(font_alias.as_bytes().to_vec()),
                    Object::Real(font_size),
                ],
            ));

            for (i, line) in edit.new_text.split('\n').enumerate() {
                let offset = (i as f64) * line_height;
                let line_x = edit.x as f64 + offset * sin_a;
                let line_y = edit.y as f64 - offset * cos_a;
                ops.push(Operation::new(
                    "Tm",
                    vec![
                        Object::Real(cos_a),
                        Object::Real(sin_a),
                        Object::Real(-sin_a),
                        Object::Real(cos_a),
                        Object::Real(line_x),
                        Object::Real(line_y),
                    ],
                ));
                ops.push(Operation::new(
                    "Tj",
                    vec![Object::String(encode_winansi(line), StringFormat::Literal)],
                ));
            }

            ops.push(Operation::new("ET", vec![]));
            ops.push(Operation::new("Q", vec![]));
        }
    }

    if fallback_count > 0 {
        warnings.push(format!(
            "Page {page_num} : {fallback_count} modification(s) ont utilisé un masquage visuel en repli (texte hors flux direct) ; l'ancien texte peut subsister dans le fichier."
        ));
    }
    if non_winansi_count > 0 {
        warnings.push(format!(
            "Page {page_num} : {non_winansi_count} bloc(s) de texte contiennent des caractères hors Windows-1252 qui ont été remplacés par « ? »."
        ));
    }

    ops.push(Operation::new("Q", vec![]));

    // Si aucun overlay n'est nécessaire (ex. suppression pure déjà retirée du flux), on n'ajoute rien
    if ops.len() <= 2 {
        return Ok((stream_rewritten, warnings));
    }

    let overlay_bytes = Content { operations: ops }
        .encode()
        .map_err(|e| format!("Erreur d'encodage du flux PDF: {e}"))?;

    let prefix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"q\n".to_vec(),
    )));
    let suffix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"\nQ\n".to_vec(),
    )));
    let overlay_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        overlay_bytes,
    )));

    let existing_contents = {
        let page_dict = doc
            .get_object(page_id)
            .and_then(|o| o.as_dict())
            .map_err(|e| format!("Page introuvable: {e}"))?;
        page_dict.get(b"Contents").ok().cloned()
    };

    let mut new_contents: Vec<Object> = Vec::new();
    match existing_contents {
        Some(Object::Reference(cid)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.push(Object::Reference(cid));
            new_contents.push(Object::Reference(suffix_id));
        }
        Some(Object::Array(arr)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.extend(arr);
            new_contents.push(Object::Reference(suffix_id));
        }
        _ => {}
    }
    new_contents.push(Object::Reference(overlay_id));

    if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
        page_dict.set("Contents", Object::Array(new_contents));
    }

    Ok((stream_rewritten, warnings))
}

/// Ajoute une entrée nommée dans `/Resources -> /<category>` de la page (ex: `ExtGState`, `XObject`).
fn ensure_page_resource_entry(
    doc: &mut Document,
    page_id: ObjectId,
    category: &[u8],
    entry_name: &str,
    entry_id: ObjectId,
) -> Result<(), String> {
    let category_str = std::str::from_utf8(category).unwrap_or("XObject");

    let resources_ref: Option<ObjectId> = {
        let page = doc
            .get_object(page_id)
            .and_then(|o| o.as_dict())
            .map_err(|e| format!("Page introuvable: {e}"))?;
        match page.get(b"Resources") {
            Ok(Object::Reference(id)) => Some(*id),
            _ => None,
        }
    };

    if let Some(res_id) = resources_ref {
        let cat_ref: Option<ObjectId> = {
            let res_dict = doc
                .get_object(res_id)
                .and_then(|o| o.as_dict())
                .map_err(|e| format!("Resources invalides: {e}"))?;
            match res_dict.get(category) {
                Ok(Object::Reference(id)) => Some(*id),
                _ => None,
            }
        };
        if let Some(cid) = cat_ref {
            if let Ok(Object::Dictionary(cdict)) = doc.get_object_mut(cid) {
                cdict.set(entry_name, Object::Reference(entry_id));
            }
        } else if let Ok(Object::Dictionary(res_dict)) = doc.get_object_mut(res_id) {
            if let Ok(Object::Dictionary(cdict)) = res_dict.get_mut(category) {
                cdict.set(entry_name, Object::Reference(entry_id));
            } else {
                let mut cdict = Dictionary::new();
                cdict.set(entry_name, Object::Reference(entry_id));
                res_dict.set(category_str, Object::Dictionary(cdict));
            }
        }
    } else {
        let cat_ref: Option<ObjectId> = {
            let page = doc
                .get_object(page_id)
                .and_then(|o| o.as_dict())
                .map_err(|e| format!("Page introuvable: {e}"))?;
            match page.get(b"Resources") {
                Ok(Object::Dictionary(res_dict)) => match res_dict.get(category) {
                    Ok(Object::Reference(id)) => Some(*id),
                    _ => None,
                },
                _ => None,
            }
        };
        if let Some(cid) = cat_ref {
            if let Ok(Object::Dictionary(cdict)) = doc.get_object_mut(cid) {
                cdict.set(entry_name, Object::Reference(entry_id));
            }
        } else if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
            if let Ok(Object::Dictionary(res_dict)) = page_dict.get_mut(b"Resources") {
                if let Ok(Object::Dictionary(cdict)) = res_dict.get_mut(category) {
                    cdict.set(entry_name, Object::Reference(entry_id));
                } else {
                    let mut cdict = Dictionary::new();
                    cdict.set(entry_name, Object::Reference(entry_id));
                    res_dict.set(category_str, Object::Dictionary(cdict));
                }
            } else {
                let mut cdict = Dictionary::new();
                cdict.set(entry_name, Object::Reference(entry_id));
                let mut res_dict = Dictionary::new();
                res_dict.set(category_str, Object::Dictionary(cdict));
                page_dict.set("Resources", Object::Dictionary(res_dict));
            }
        }
    }

    Ok(())
}

/// Applique surlignages translucides, dessins vectoriels à main levée et images/signatures sur une page.
fn apply_annotations_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    highlights: &[&HighlightOp],
    drawings: &[&DrawingOp],
    images: &[&ImageOp],
) -> Result<(), String> {
    if highlights.is_empty() && drawings.is_empty() && images.is_empty() {
        return Ok(());
    }

    let mut ops: Vec<Operation> = Vec::new();
    ops.push(Operation::new("q", vec![]));

    // 1. Surlignages translucides (mode Multiply)
    for (idx, hl) in highlights.iter().enumerate() {
        let gs_name = format!("GS_EditPDF_HL_{idx}");
        let mut gs_dict = Dictionary::new();
        gs_dict.set("Type", Object::Name(b"ExtGState".to_vec()));
        gs_dict.set("ca", Object::Real((hl.opacity as f64).clamp(0.05, 1.0)));
        gs_dict.set("CA", Object::Real((hl.opacity as f64).clamp(0.05, 1.0)));
        gs_dict.set("BM", Object::Name(b"Multiply".to_vec()));
        let gs_id = doc.add_object(Object::Dictionary(gs_dict));
        ensure_page_resource_entry(doc, page_id, b"ExtGState", &gs_name, gs_id)?;

        let (r, g, b) = parse_hex_color(&hl.color_hex);
        ops.push(Operation::new("q", vec![]));
        ops.push(Operation::new(
            "gs",
            vec![Object::Name(gs_name.into_bytes())],
        ));
        ops.push(Operation::new(
            "rg",
            vec![
                Object::Real(r as f64),
                Object::Real(g as f64),
                Object::Real(b as f64),
            ],
        ));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(hl.x as f64),
                Object::Real(hl.y as f64),
                Object::Real(hl.width as f64),
                Object::Real(hl.height as f64),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
        ops.push(Operation::new("Q", vec![]));
    }

    // 2. Dessins vectoriels à main levée
    for draw in drawings {
        if draw.points.len() < 2 {
            continue;
        }
        let (r, g, b) = parse_hex_color(&draw.color_hex);
        ops.push(Operation::new("q", vec![]));
        ops.push(Operation::new(
            "RG",
            vec![
                Object::Real(r as f64),
                Object::Real(g as f64),
                Object::Real(b as f64),
            ],
        ));
        ops.push(Operation::new(
            "w",
            vec![Object::Real((draw.stroke_width as f64).max(0.5))],
        ));
        ops.push(Operation::new("J", vec![Object::Integer(1)])); // line cap arrondi
        ops.push(Operation::new("j", vec![Object::Integer(1)])); // line join arrondi
        ops.push(Operation::new(
            "m",
            vec![
                Object::Real(draw.points[0][0] as f64),
                Object::Real(draw.points[0][1] as f64),
            ],
        ));
        for pt in &draw.points[1..] {
            ops.push(Operation::new(
                "l",
                vec![Object::Real(pt[0] as f64), Object::Real(pt[1] as f64)],
            ));
        }
        ops.push(Operation::new("S", vec![]));
        ops.push(Operation::new("Q", vec![]));
    }

    // 3. Images & Signatures (JPEG /DCTDecode natif ou RGB + SMask alpha, avec déduplication et vérification taille)
    let mut image_xobj_cache: HashMap<(Option<&str>, &str, Option<&str>), ObjectId> =
        HashMap::new();
    for (idx, img) in images.iter().enumerate() {
        if img.pixel_width == 0 || img.pixel_height == 0 || img.width <= 0.0 || img.height <= 0.0 {
            continue;
        }
        let cache_key = (
            img.jpeg_base64.as_deref(),
            img.rgb_base64.as_str(),
            img.alpha_base64.as_deref(),
        );

        let img_id = if let Some(&existing_id) = image_xobj_cache.get(&cache_key) {
            existing_id
        } else if let Some(jpeg_b64) = &img.jpeg_base64 {
            let jpeg_bytes = BASE64
                .decode(jpeg_b64)
                .map_err(|e| format!("Données JPEG invalides: {e}"))?;
            let mut img_dict = Dictionary::new();
            img_dict.set("Type", Object::Name(b"XObject".to_vec()));
            img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
            img_dict.set("Width", Object::Integer(img.pixel_width as i64));
            img_dict.set("Height", Object::Integer(img.pixel_height as i64));
            img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
            img_dict.set("BitsPerComponent", Object::Integer(8));
            img_dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            let mut img_stream = Stream::new(img_dict, jpeg_bytes);
            img_stream.allows_compression = false;
            let id = doc.add_object(Object::Stream(img_stream));
            image_xobj_cache.insert(cache_key, id);
            id
        } else {
            let rgb_bytes = BASE64
                .decode(&img.rgb_base64)
                .map_err(|e| format!("Données image RGB invalides: {e}"))?;
            let expected_rgb = (img.pixel_width as usize)
                .checked_mul(img.pixel_height as usize)
                .and_then(|n| n.checked_mul(3))
                .ok_or_else(|| "Débordement de taille d'image.".to_string())?;
            if rgb_bytes.len() != expected_rgb {
                return Err(format!(
                    "Taille des données RGB incohérente ({} octets reçus, {} attendus).",
                    rgb_bytes.len(),
                    expected_rgb
                ));
            }

            let smask_id = if let Some(alpha_b64) = &img.alpha_base64 {
                let alpha_bytes = BASE64
                    .decode(alpha_b64)
                    .map_err(|e| format!("Données masque alpha invalides: {e}"))?;
                let expected_alpha = (img.pixel_width as usize)
                    .checked_mul(img.pixel_height as usize)
                    .ok_or_else(|| "Débordement de taille de masque alpha.".to_string())?;
                if alpha_bytes.len() != expected_alpha {
                    return Err(
                        "Taille du masque alpha incohérente avec les dimensions.".to_string()
                    );
                }
                let mut smask_dict = Dictionary::new();
                smask_dict.set("Type", Object::Name(b"XObject".to_vec()));
                smask_dict.set("Subtype", Object::Name(b"Image".to_vec()));
                smask_dict.set("Width", Object::Integer(img.pixel_width as i64));
                smask_dict.set("Height", Object::Integer(img.pixel_height as i64));
                smask_dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
                smask_dict.set("BitsPerComponent", Object::Integer(8));
                let mut smask_stream = Stream::new(smask_dict, alpha_bytes);
                let _ = smask_stream.compress();
                Some(doc.add_object(Object::Stream(smask_stream)))
            } else {
                None
            };

            let mut img_dict = Dictionary::new();
            img_dict.set("Type", Object::Name(b"XObject".to_vec()));
            img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
            img_dict.set("Width", Object::Integer(img.pixel_width as i64));
            img_dict.set("Height", Object::Integer(img.pixel_height as i64));
            img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
            img_dict.set("BitsPerComponent", Object::Integer(8));
            if let Some(sid) = smask_id {
                img_dict.set("SMask", Object::Reference(sid));
            }

            let mut img_stream = Stream::new(img_dict, rgb_bytes);
            let _ = img_stream.compress();
            let id = doc.add_object(Object::Stream(img_stream));
            image_xobj_cache.insert(cache_key, id);
            id
        };

        let im_name = format!("Im_EditPDF_{idx}");
        ensure_page_resource_entry(doc, page_id, b"XObject", &im_name, img_id)?;

        ops.push(Operation::new("q", vec![]));
        ops.push(Operation::new(
            "cm",
            vec![
                Object::Real(img.width as f64),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(img.height as f64),
                Object::Real(img.x as f64),
                Object::Real(img.y as f64),
            ],
        ));
        ops.push(Operation::new(
            "Do",
            vec![Object::Name(im_name.into_bytes())],
        ));
        ops.push(Operation::new("Q", vec![]));
    }

    ops.push(Operation::new("Q", vec![]));

    let overlay_bytes = Content { operations: ops }
        .encode()
        .map_err(|e| format!("Erreur d'encodage du flux d'annotations: {e}"))?;

    let prefix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"q\n".to_vec(),
    )));
    let suffix_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        b"\nQ\n".to_vec(),
    )));
    let overlay_id = doc.add_object(Object::Stream(Stream::new(
        Dictionary::new(),
        overlay_bytes,
    )));

    let existing_contents = {
        let page_dict = doc
            .get_object(page_id)
            .and_then(|o| o.as_dict())
            .map_err(|e| format!("Page introuvable: {e}"))?;
        page_dict.get(b"Contents").ok().cloned()
    };

    let mut new_contents: Vec<Object> = Vec::new();
    match existing_contents {
        Some(Object::Reference(cid)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.push(Object::Reference(cid));
            new_contents.push(Object::Reference(suffix_id));
        }
        Some(Object::Array(arr)) => {
            new_contents.push(Object::Reference(prefix_id));
            new_contents.extend(arr);
            new_contents.push(Object::Reference(suffix_id));
        }
        _ => {}
    }
    new_contents.push(Object::Reference(overlay_id));

    if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
        page_dict.set("Contents", Object::Array(new_contents));
    }

    Ok(())
}

/// Collecte récursivement tous les `ObjectId` appartenant à l'arbre `/AcroForm /Fields`
/// (jamais les annotations libres de commentaire qui portent aussi une clé `/T`).
fn collect_acroform_object_ids(doc: &Document) -> HashSet<ObjectId> {
    let mut out = HashSet::new();
    let mut stack: Vec<ObjectId> = acroform_fields(doc)
        .into_iter()
        .filter_map(|o| o.as_reference().ok())
        .collect();

    while let Some(id) = stack.pop() {
        if !out.insert(id) {
            continue;
        }
        if let Ok(Object::Dictionary(dict)) = doc.get_object(id) {
            if let Ok(kids_obj) = dict.get(b"Kids") {
                let kids_arr = match kids_obj {
                    Object::Array(a) => Some(a.clone()),
                    Object::Reference(kid_arr_id) => match doc.get_object(*kid_arr_id) {
                        Ok(Object::Array(a)) => Some(a.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(arr) = kids_arr {
                    for k in arr {
                        if let Ok(kid_id) = k.as_reference() {
                            stack.push(kid_id);
                        }
                    }
                }
            }
        }
    }
    out
}

fn field_kids_ids(doc: &Document, field_id: ObjectId) -> Vec<ObjectId> {
    let Ok(Object::Dictionary(dict)) = doc.get_object(field_id) else {
        return Vec::new();
    };
    let Ok(kids_obj) = dict.get(b"Kids") else {
        return Vec::new();
    };
    let arr = match kids_obj {
        Object::Array(a) => a.clone(),
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    arr.into_iter()
        .filter_map(|o| o.as_reference().ok())
        .collect()
}

fn apply_form_updates(doc: &mut Document, updates: &[FormFieldUpdate]) {
    if updates.is_empty() {
        return;
    }

    let acro_ids = collect_acroform_object_ids(doc);
    if acro_ids.is_empty() {
        return;
    }

    for upd in updates {
        // Cible prioritaire : l'ObjectId exact du widget (vérifié dans l'arbre AcroForm)
        let target_ids: Vec<ObjectId> = if let Some(wid) = upd.widget_obj_id {
            if acro_ids.contains(&wid) {
                vec![wid]
            } else {
                Vec::new()
            }
        } else {
            // Repli par nom complet uniquement parmi les objets AcroForm
            acro_ids
                .iter()
                .copied()
                .filter(|&id| {
                    doc.get_object(id)
                        .ok()
                        .and_then(|o| o.as_dict().ok())
                        .map(|d| resolve_full_field_name(doc, d) == upd.name)
                        .unwrap_or(false)
                })
                .collect()
        };

        for wid in target_ids {
            let parent_id = doc
                .get_object(wid)
                .ok()
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(b"Parent").ok())
                .and_then(|o| o.as_reference().ok())
                .filter(|pid| acro_ids.contains(pid));

            match upd.field_type.as_str() {
                "radio" => {
                    let on_name = if upd.on_state.is_empty() {
                        "Yes"
                    } else {
                        upd.on_state.as_str()
                    };
                    if upd.checked {
                        if let Some(pid) = parent_id {
                            let siblings = field_kids_ids(doc, pid);
                            if let Ok(Object::Dictionary(pdict)) = doc.get_object_mut(pid) {
                                pdict.set("V", Object::Name(on_name.as_bytes().to_vec()));
                            }
                            for sib in siblings {
                                if let Ok(Object::Dictionary(sdict)) = doc.get_object_mut(sib) {
                                    let st = if sib == wid { on_name } else { "Off" };
                                    sdict.set("AS", Object::Name(st.as_bytes().to_vec()));
                                }
                            }
                        } else if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(wid) {
                            dict.set("V", Object::Name(on_name.as_bytes().to_vec()));
                            dict.set("AS", Object::Name(on_name.as_bytes().to_vec()));
                        }
                    } else if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(wid) {
                        dict.set("AS", Object::Name(b"Off".to_vec()));
                    }
                }
                "checkbox" => {
                    let state = if upd.checked {
                        if upd.on_state.is_empty() {
                            "Yes"
                        } else {
                            upd.on_state.as_str()
                        }
                    } else {
                        "Off"
                    };
                    if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(wid) {
                        dict.set("V", Object::Name(state.as_bytes().to_vec()));
                        dict.set("AS", Object::Name(state.as_bytes().to_vec()));
                    }
                    if let Some(pid) = parent_id {
                        if let Ok(Object::Dictionary(pdict)) = doc.get_object_mut(pid) {
                            pdict.set("V", Object::Name(state.as_bytes().to_vec()));
                        }
                    }
                }
                _ => {
                    // Texte / liste déroulante : écrit /V en Unicode (UTF-16BE si hors ASCII)
                    // sur le parent + tous ses widgets (champs dupliqués sur plusieurs pages)
                    let val_obj = encode_pdf_text_string(&upd.value);
                    if let Some(pid) = parent_id {
                        let siblings = field_kids_ids(doc, pid);
                        if let Ok(Object::Dictionary(pdict)) = doc.get_object_mut(pid) {
                            pdict.set("V", val_obj.clone());
                        }
                        for sib in siblings {
                            if let Ok(Object::Dictionary(sdict)) = doc.get_object_mut(sib) {
                                sdict.set("V", val_obj.clone());
                                sdict.remove(b"AP");
                            }
                        }
                    } else if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(wid) {
                        dict.set("V", val_obj);
                        dict.remove(b"AP");
                    }
                }
            }
        }
    }

    // Active /NeedAppearances true sur /AcroForm
    if let Ok(catalog) = doc.catalog() {
        let acroform_ref = catalog
            .get(b"AcroForm")
            .ok()
            .and_then(|o| o.as_reference().ok());
        if let Some(af_id) = acroform_ref {
            if let Ok(Object::Dictionary(af_dict)) = doc.get_object_mut(af_id) {
                af_dict.set("NeedAppearances", Object::Boolean(true));
            }
        } else if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(|o| o.as_reference()) {
            if let Ok(Object::Dictionary(cat_dict)) = doc.get_object_mut(cat_id) {
                if let Ok(Object::Dictionary(af_dict)) = cat_dict.get_mut(b"AcroForm") {
                    af_dict.set("NeedAppearances", Object::Boolean(true));
                }
            }
        }
    }
}

fn apply_page_operations(doc: &mut Document, page_ops: &PageOperation) -> Result<(), String> {
    let orig_pages: BTreeMap<u32, ObjectId> = doc.get_pages();
    let total = orig_pages.len();
    if total == 0 {
        return Ok(());
    }

    // 1. Rotations (sur les numéros de pages originaux 1-based)
    for (&page_num, &delta) in &page_ops.rotations {
        let norm_delta = ((delta % 360) + 360) % 360;
        if norm_delta == 0 {
            continue;
        }
        if let Some(&page_id) = orig_pages.get(&page_num) {
            if let Ok(Object::Dictionary(page_dict)) = doc.get_object_mut(page_id) {
                let current = page_dict
                    .get(b"Rotate")
                    .ok()
                    .and_then(|o| o.as_i64().ok())
                    .unwrap_or(0);
                let next = ((current + norm_delta) % 360 + 360) % 360;
                page_dict.set("Rotate", Object::Integer(next));
            }
        }
    }

    // 2. Détermine la liste finale des pages conservées dans l'ordre demandé
    let deleted_set: std::collections::HashSet<u32> =
        page_ops.deleted_pages.iter().copied().collect();

    let requested_order: Vec<u32> = match &page_ops.page_order {
        Some(order) if !order.is_empty() => order
            .iter()
            .copied()
            .filter(|p| orig_pages.contains_key(p) && !deleted_set.contains(p))
            .collect(),
        _ => orig_pages
            .keys()
            .copied()
            .filter(|p| !deleted_set.contains(p))
            .collect(),
    };

    if requested_order.is_empty() {
        return Err("Impossible de supprimer toutes les pages du document.".to_string());
    }

    let is_identity = requested_order.len() == total
        && requested_order
            .iter()
            .enumerate()
            .all(|(i, &p)| p == (i as u32) + 1);

    if !is_identity {
        // Les attributs hérités (Resources, MediaBox…) des nœuds intermédiaires sont copiés sur
        // chaque page avant de la rattacher directement à la racine de l'arbre des pages.
        for p in &requested_order {
            if let Some(&id) = orig_pages.get(p) {
                inherit_page_attributes(doc, id);
            }
        }

        let ordered_ids: Vec<Object> = requested_order
            .iter()
            .filter_map(|p| orig_pages.get(p).map(|&id| Object::Reference(id)))
            .collect();

        if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(|o| o.as_reference()) {
            let pages_id = doc
                .get_object(cat_id)
                .and_then(|o| o.as_dict())
                .and_then(|d| d.get(b"Pages"))
                .and_then(|o| o.as_reference())
                .ok();
            if let Some(pid) = pages_id {
                if let Ok(Object::Dictionary(pages_dict)) = doc.get_object_mut(pid) {
                    pages_dict.set("Count", Object::Integer(ordered_ids.len() as i64));
                    pages_dict.set("Kids", Object::Array(ordered_ids.clone()));
                }
                for obj in ordered_ids {
                    if let Ok(page_id) = obj.as_reference() {
                        if let Ok(Object::Dictionary(pdict)) = doc.get_object_mut(page_id) {
                            pdict.set("Parent", Object::Reference(pid));
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn build_permissions(sec: &PdfSecurityOptions) -> Permissions {
    let mut perms = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    if sec.allow_print {
        perms |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
    }
    if sec.allow_copy {
        perms |= Permissions::COPYABLE;
    }
    if sec.allow_modify {
        perms |= Permissions::MODIFIABLE | Permissions::ASSEMBLABLE;
    }
    if sec.allow_annotate {
        perms |= Permissions::ANNOTABLE | Permissions::FILLABLE;
    }
    perms
}

fn encrypt_document_aes256(
    doc: &mut Document,
    user_password: &str,
    owner_password: &str,
    permissions: Permissions,
) -> Result<(), String> {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key)
        .map_err(|e| format!("Erreur lors de la génération de la clé AES-256: {e}"))?;

    let effective_owner = if owner_password.is_empty() {
        user_password
    } else {
        owner_password
    };

    // AES-256 (V5/R6) requiert PDF 1.7 ou 2.0
    if doc.version.as_str() < "1.7" {
        doc.version = "1.7".to_string();
    }

    let crypt_filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), crypt_filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: effective_owner,
        user_password,
        permissions,
    })
    .map_err(|e| format!("Impossible d'initialiser le chiffrement AES-256: {e}"))?;

    doc.encrypt(&state)
        .map_err(|e| format!("Erreur lors du chiffrement du PDF: {e}"))?;
    Ok(())
}

fn random_hex_password(byte_len: usize) -> Result<String, String> {
    let mut buf = vec![0u8; byte_len];
    getrandom::fill(&mut buf)
        .map_err(|e| format!("Erreur lors de la génération d'un mot de passe aléatoire: {e}"))?;
    let mut s = String::with_capacity(byte_len * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    Ok(s)
}

#[allow(dead_code)]
fn read_permissions_from_doc(doc: &Document) -> Permissions {
    if let Ok(enc_dict) = doc.get_encrypted() {
        if let Ok(p) = enc_dict.get(b"P").and_then(|o| o.as_i64()) {
            return Permissions::from_bits_retain(p as u64);
        }
    }
    Permissions::all()
}

/// Document PDF analysé conservé en mémoire côté Rust (évite relecture/réanalyse à chaque opération).
#[derive(Clone)]
pub struct OpenDocumentSession {
    pub doc: Document,
    pub was_encrypted: bool,
    pub orig_permissions: Permissions,
    pub display_bytes: Vec<u8>,
    pub file_size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct DocumentMetaSummary {
    pub file_name: String,
    pub page_count: u32,
    pub file_size_bytes: u64,
    pub is_encrypted: bool,
    pub permissions: EncryptionPermissionsInfo,
    pub metadata: PdfMetadata,
    pub form_fields: Vec<FormFieldInfo>,
}

fn load_and_decrypt_bytes(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<(Document, bool, Permissions), String> {
    // Si un mot de passe non vide est fourni, une seule analyse suffit avec LoadOptions::with_password
    if let Some(pwd) = password {
        if !pwd.is_empty() {
            let doc = Document::load_mem_with_options(bytes, LoadOptions::with_password(pwd))
                .map_err(|_| {
                    "PASSWORD_REQUIRED: Ce fichier PDF est protégé par un mot de passe.".to_string()
                })?;
            if doc.is_encrypted() {
                return Err(
                    "PASSWORD_REQUIRED: Ce fichier PDF est protégé par un mot de passe."
                        .to_string(),
                );
            }
            let (was_enc, perms) = match &doc.encryption_state {
                Some(st) => (true, st.permissions()),
                None => (false, Permissions::all()),
            };
            return Ok((doc, was_enc, perms));
        }
    }

    let probe = Document::load_mem(bytes)
        .map_err(|e| format!("Fichier PDF invalide ou non supporté: {e}"))?;

    // Cas 1 : PDF clair ou protégé par mot de passe propriétaire seul (user_password = "")
    if !probe.is_encrypted() {
        if let Some(ref enc_state) = probe.encryption_state {
            let orig_perms = enc_state.permissions();
            return Ok((probe, true, orig_perms));
        }
        return Ok((probe, false, Permissions::all()));
    }

    // Cas 2 : PDF protégé par mot de passe utilisateur non vide -> refus sans double analyse inutile
    Err("PASSWORD_REQUIRED: Ce fichier PDF est protégé par un mot de passe.".to_string())
}

/// Ouvre un PDF en une seule analyse et retourne sa session mémoire (avec octets bruts prêts à servir) + résumé.
pub fn open_document_session(
    path: &str,
    password: Option<&str>,
) -> Result<(OpenDocumentSession, DocumentMetaSummary), String> {
    let file_size_bytes = check_file_size_limit(path)?;
    let bytes = fs::read(path).map_err(|e| format!("Impossible de lire le fichier PDF: {e}"))?;
    let (mut doc, was_encrypted, orig_perms) = load_and_decrypt_bytes(&bytes, password)?;

    let display_bytes = if was_encrypted {
        let mut buf = Vec::new();
        doc.save_to(&mut buf)
            .map_err(|e| format!("Impossible de préparer l'aperçu déchiffré: {e}"))?;
        buf
    } else {
        bytes
    };

    let summary = DocumentMetaSummary {
        file_name: file_name_of(path),
        page_count: doc.get_pages().len() as u32,
        file_size_bytes,
        is_encrypted: was_encrypted,
        permissions: EncryptionPermissionsInfo::from_permissions(orig_perms),
        metadata: read_metadata(&doc),
        form_fields: extract_form_fields(&doc),
    };

    let session = OpenDocumentSession {
        doc,
        was_encrypted,
        orig_permissions: orig_perms,
        display_bytes,
        file_size_bytes,
    };

    Ok((session, summary))
}

/// Enregistre directement depuis la session en mémoire (sans relire le fichier source ni réanalyser le fichier écrit).
pub fn save_document_from_session(
    session: &OpenDocumentSession,
    req: SavePdfRequest,
) -> Result<(OpenDocumentSession, DocumentMetaSummary, u64, Vec<String>), String> {
    validate_save_request(&req)?;
    crate::path_registry::validate_pdf_file_path(Path::new(&req.source_path))?;
    crate::path_registry::validate_pdf_file_path(Path::new(&req.output_path))?;

    let previous_size_bytes = session.file_size_bytes;
    let was_encrypted = session.was_encrypted;
    let orig_perms = session.orig_permissions;
    let mut doc = session.doc.clone();

    let pages = doc.get_pages();
    let mut edits_by_page: HashMap<u32, Vec<&TextEditOp>> = HashMap::new();
    for edit in &req.text_edits {
        edits_by_page
            .entry(edit.page_number)
            .or_default()
            .push(edit);
    }

    let mut needs_prune = req.optimize;
    let mut warnings: Vec<String> = Vec::new();

    for (page_num, edits) in edits_by_page {
        if let Some(&page_id) = pages.get(&page_num) {
            let (rewritten, mut page_warnings) =
                apply_text_edits_to_page(&mut doc, page_id, page_num, &edits)?;
            if rewritten {
                needs_prune = true;
            }
            warnings.append(&mut page_warnings);
        }
    }

    let mut hl_by_page: HashMap<u32, Vec<&HighlightOp>> = HashMap::new();
    for h in &req.highlights {
        hl_by_page.entry(h.page_number).or_default().push(h);
    }
    let mut draw_by_page: HashMap<u32, Vec<&DrawingOp>> = HashMap::new();
    for d in &req.drawings {
        draw_by_page.entry(d.page_number).or_default().push(d);
    }
    let mut img_by_page: HashMap<u32, Vec<&ImageOp>> = HashMap::new();
    for im in &req.images {
        img_by_page.entry(im.page_number).or_default().push(im);
    }
    for (&page_num, &page_id) in &pages {
        let hls = hl_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let drs = draw_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let ims = img_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        if !hls.is_empty() || !drs.is_empty() || !ims.is_empty() {
            apply_annotations_to_page(&mut doc, page_id, hls, drs, ims)?;
        }
    }

    apply_form_updates(&mut doc, &req.form_updates);

    // 2b. Applique les caviardages définitifs (retrait texte + annotations + rectangle plein)
    let mut red_by_page: HashMap<u32, Vec<&RedactionOp>> = HashMap::new();
    for r in &req.redactions {
        red_by_page.entry(r.page_number).or_default().push(r);
    }
    for (page_num, reds) in red_by_page {
        if let Some(&page_id) = pages.get(&page_num) {
            if apply_redactions_to_page(&mut doc, page_id, &reds)? {
                needs_prune = true;
            }
        }
    }

    if req.sanitize_document {
        sanitize_pdf_document(&mut doc);
        needs_prune = true;
    } else if req.clear_metadata {
        clear_all_metadata(&mut doc);
        needs_prune = true;
    } else if let Some(meta) = &req.metadata {
        write_metadata(&mut doc, meta);
    }

    if let Some(page_ops) = &req.page_ops {
        if !page_ops.deleted_pages.is_empty() {
            needs_prune = true;
        }
        apply_page_operations(&mut doc, page_ops)?;
    }

    if needs_prune {
        doc.prune_objects();
        doc.renumber_objects();
    }
    if req.optimize {
        deduplicate_image_xobjects(&mut doc);
    }
    if let Some(preset) = req.image_preset.as_deref() {
        if matches!(preset, "print" | "email" | "screen") {
            let reencoded = optimize_embedded_images(&mut doc, preset);
            if reencoded > 0 {
                deduplicate_image_xobjects(&mut doc);
            }
        }
    }
    // Ne recompresse tout le document que sur demande explicite d'optimisation ou de compression
    if req.optimize || req.compress {
        doc.compress();
    }

    // Copie en mémoire du document déchiffré (pour la nouvelle session + octets d'aperçu)
    let mut plain_doc = doc.clone();
    let mut display_bytes = Vec::new();
    plain_doc
        .save_to(&mut display_bytes)
        .map_err(|e| format!("Erreur lors de la sérialisation d'aperçu: {e}"))?;

    let sec_mode = req
        .security
        .as_ref()
        .map(|s| s.mode.as_str())
        .unwrap_or("keep");

    let (next_encrypted, next_perms) = match sec_mode {
        "protect" => {
            let sec = req.security.as_ref().unwrap();
            if sec.user_password.is_empty() && sec.owner_password.is_empty() {
                return Err(
                    "Veuillez saisir au moins un mot de passe pour protéger le PDF.".to_string(),
                );
            }
            let perms = build_permissions(sec);
            encrypt_document_aes256(&mut doc, &sec.user_password, &sec.owner_password, perms)?;
            (true, perms)
        }
        "remove" => (false, Permissions::all()),
        _ => {
            if was_encrypted {
                let user_pwd = req.source_password.as_deref().unwrap_or("");
                let random_owner = random_hex_password(24)?;
                encrypt_document_aes256(&mut doc, user_pwd, &random_owner, orig_perms)?;
                warnings.push(
                    "Protection conservée en AES-256 avec les mêmes permissions, mais le mot de passe propriétaire d'origine n'étant pas récupérable, un mot de passe propriétaire aléatoire a été appliqué."
                        .to_string(),
                );
                (true, orig_perms)
            } else {
                (false, Permissions::all())
            }
        }
    };

    if req.create_backup && req.output_path == req.source_path {
        let out_p = Path::new(&req.output_path);
        if let (Some(parent), Some(stem)) = (out_p.parent(), out_p.file_stem()) {
            let bak_path = parent.join(format!("{}.bak.pdf", stem.to_string_lossy()));
            if !bak_path.exists() {
                fs::copy(out_p, &bak_path).map_err(|e| {
                    format!("Impossible de créer la copie de sauvegarde .bak.pdf: {e}")
                })?;
            }
        }
    }

    save_doc_atomic(&mut doc, &req.output_path)?;
    let new_file_size = fs::metadata(&req.output_path)
        .map(|m| m.len())
        .unwrap_or(display_bytes.len() as u64);

    // Contrôle post-caviardage : vérifie qu'aucun texte censé être caviardé ne subsiste
    if !req.redactions.is_empty() {
        let mut remaining_found = Vec::new();
        for r in &req.redactions {
            if r.expected_removed_texts.is_empty() {
                continue;
            }
            if let Ok(txt) = plain_doc.extract_text(&[r.page_number]) {
                for needle in &r.expected_removed_texts {
                    if !needle.trim().is_empty() && txt.contains(needle.as_str()) {
                        remaining_found.push(format!("page {} (« {} »)", r.page_number, needle));
                    }
                }
            }
        }
        if !remaining_found.is_empty() {
            warnings.push(format!(
                "Vérification caviardage : texte potentiellement encore extractible sur {}.",
                remaining_found.join(", ")
            ));
        }
    }

    let summary = DocumentMetaSummary {
        file_name: file_name_of(&req.output_path),
        page_count: plain_doc.get_pages().len() as u32,
        file_size_bytes: new_file_size,
        is_encrypted: next_encrypted,
        permissions: EncryptionPermissionsInfo::from_permissions(next_perms),
        metadata: read_metadata(&plain_doc),
        form_fields: extract_form_fields(&plain_doc),
    };

    let next_session = OpenDocumentSession {
        doc: plain_doc,
        was_encrypted: next_encrypted,
        orig_permissions: next_perms,
        display_bytes,
        file_size_bytes: new_file_size,
    };

    Ok((next_session, summary, previous_size_bytes, warnings))
}

/// Extrait ou découpe directement depuis un `Document` déjà chargé en mémoire (avec callback de progression optionnel).
pub fn extract_pages_from_doc<F: FnMut(u32, u32)>(
    source: &Document,
    source_path: &str,
    ranges: &str,
    mode: &str,
    output: &str,
    mut on_progress: F,
) -> Result<ExtractResult, String> {
    let total = source.get_pages().len() as u32;
    let pages = parse_page_ranges(ranges, total)?;

    match mode {
        "split" => {
            let dir = Path::new(output);
            if !dir.is_dir() {
                return Err(format!("Dossier de destination introuvable : {output}"));
            }
            let raw_stem = Path::new(source_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".to_string());
            let clean_stem: String = raw_stem
                .chars()
                .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                .collect();
            let stem = if clean_stem.trim().is_empty() {
                "document"
            } else {
                clean_stem.trim()
            };
            let width = total.to_string().len();
            let mut paths = Vec::with_capacity(pages.len());
            let total_steps = pages.len() as u32;
            for (idx, p) in pages.iter().enumerate() {
                on_progress((idx + 1) as u32, total_steps);
                let mut doc = build_extracted_document(source, &[*p])?;
                let out = dir.join(format!("{stem}_page_{p:0width$}.pdf"));
                if out.parent() != Some(dir) {
                    return Err("Nom de fichier généré hors du dossier autorisé.".to_string());
                }
                let out_s = out.to_string_lossy().to_string();
                save_doc_atomic(&mut doc, &out_s)?;
                paths.push(out_s);
            }
            Ok(ExtractResult {
                output_paths: paths,
                page_count: pages.len() as u32,
            })
        }
        _ => {
            on_progress(1, 1);
            let mut doc = build_extracted_document(source, &pages)?;
            save_doc_atomic(&mut doc, output)?;
            Ok(ExtractResult {
                output_paths: vec![output.to_string()],
                page_count: doc.get_pages().len() as u32,
            })
        }
    }
}

pub fn load_pdf_document(path: &str, password: Option<&str>) -> Result<PdfDocumentPayload, String> {
    let bytes = fs::read(path).map_err(|e| format!("Impossible de lire le fichier PDF: {e}"))?;
    let file_size_bytes = bytes.len() as u64;
    let (mut doc, was_encrypted, orig_perms) = load_and_decrypt_bytes(&bytes, password)?;

    let display_bytes = if was_encrypted {
        // Re-sérialise en mémoire sans chiffrement pour l'affichage fluide dans pdf.js
        let mut buf = Vec::new();
        doc.save_to(&mut buf)
            .map_err(|e| format!("Impossible de préparer l'aperçu déchiffré: {e}"))?;
        buf
    } else {
        bytes
    };

    let page_count = doc.get_pages().len() as u32;
    let metadata = read_metadata(&doc);
    let form_fields = extract_form_fields(&doc);
    let file_name = Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.pdf".to_string());

    Ok(PdfDocumentPayload {
        path: path.to_string(),
        file_name,
        data_base64: BASE64.encode(&display_bytes),
        page_count,
        file_size_bytes,
        is_encrypted: was_encrypted,
        permissions: EncryptionPermissionsInfo::from_permissions(orig_perms),
        metadata,
        form_fields,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn save_pdf_document(req: SavePdfRequest) -> Result<SavePdfResult, String> {
    validate_save_request(&req)?;
    crate::path_registry::validate_pdf_file_path(Path::new(&req.source_path))?;
    crate::path_registry::validate_pdf_file_path(Path::new(&req.output_path))?;

    let source_bytes =
        fs::read(&req.source_path).map_err(|e| format!("Impossible de lire le PDF source: {e}"))?;
    let previous_size_bytes = source_bytes.len() as u64;

    let (mut doc, was_encrypted, orig_perms) =
        load_and_decrypt_bytes(&source_bytes, req.source_password.as_deref())?;

    // 1. Regroupe les éditions texte par page
    let pages = doc.get_pages();
    let mut edits_by_page: HashMap<u32, Vec<&TextEditOp>> = HashMap::new();
    for edit in &req.text_edits {
        edits_by_page
            .entry(edit.page_number)
            .or_default()
            .push(edit);
    }

    let mut needs_prune = req.optimize;
    let mut warnings: Vec<String> = Vec::new();

    for (page_num, edits) in edits_by_page {
        if let Some(&page_id) = pages.get(&page_num) {
            let (rewritten, mut page_warnings) =
                apply_text_edits_to_page(&mut doc, page_id, page_num, &edits)?;
            if rewritten {
                needs_prune = true;
            }
            warnings.append(&mut page_warnings);
        }
    }

    // 1b. Regroupe les annotations (surlignages, dessins, images/signatures) par page
    let mut hl_by_page: HashMap<u32, Vec<&HighlightOp>> = HashMap::new();
    for h in &req.highlights {
        hl_by_page.entry(h.page_number).or_default().push(h);
    }
    let mut draw_by_page: HashMap<u32, Vec<&DrawingOp>> = HashMap::new();
    for d in &req.drawings {
        draw_by_page.entry(d.page_number).or_default().push(d);
    }
    let mut img_by_page: HashMap<u32, Vec<&ImageOp>> = HashMap::new();
    for im in &req.images {
        img_by_page.entry(im.page_number).or_default().push(im);
    }
    for (&page_num, &page_id) in &pages {
        let hls = hl_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let drs = draw_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let ims = img_by_page
            .get(&page_num)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        if !hls.is_empty() || !drs.is_empty() || !ims.is_empty() {
            apply_annotations_to_page(&mut doc, page_id, hls, drs, ims)?;
        }
    }

    // 2. Applique les mises à jour de formulaires AcroForm
    apply_form_updates(&mut doc, &req.form_updates);

    // 2b. Applique les caviardages définitifs
    let mut red_by_page: HashMap<u32, Vec<&RedactionOp>> = HashMap::new();
    for r in &req.redactions {
        red_by_page.entry(r.page_number).or_default().push(r);
    }
    for (page_num, reds) in red_by_page {
        if let Some(&page_id) = pages.get(&page_num) {
            if apply_redactions_to_page(&mut doc, page_id, &reds)? {
                needs_prune = true;
            }
        }
    }

    // 3. Applique ou efface intégralement les métadonnées (Info + XMP + nettoyage profond)
    if req.sanitize_document {
        sanitize_pdf_document(&mut doc);
        needs_prune = true;
    } else if req.clear_metadata {
        clear_all_metadata(&mut doc);
        needs_prune = true;
    } else if let Some(meta) = &req.metadata {
        write_metadata(&mut doc, meta);
    }

    // 4. Applique les opérations sur les pages (rotation, suppression, réorganisation)
    if let Some(page_ops) = &req.page_ops {
        if !page_ops.deleted_pages.is_empty() {
            needs_prune = true;
        }
        apply_page_operations(&mut doc, page_ops)?;
    }

    // 5. Purge obligatoire des objets orphelins dès qu'un contenu/page/métadonnée a été retiré
    if needs_prune {
        doc.prune_objects();
        doc.renumber_objects();
    }
    if req.compress || req.optimize {
        doc.compress();
    }

    // 6. Chiffrement / protection par mot de passe (AES-256)
    let mut reload_password: Option<String> = None;
    let sec_mode = req
        .security
        .as_ref()
        .map(|s| s.mode.as_str())
        .unwrap_or("keep");

    match sec_mode {
        "protect" => {
            let sec = req.security.as_ref().unwrap();
            if sec.user_password.is_empty() && sec.owner_password.is_empty() {
                return Err(
                    "Veuillez saisir au moins un mot de passe pour protéger le PDF.".to_string(),
                );
            }
            let perms = build_permissions(sec);
            encrypt_document_aes256(&mut doc, &sec.user_password, &sec.owner_password, perms)?;
            reload_password = Some(if !sec.user_password.is_empty() {
                sec.user_password.clone()
            } else {
                String::new()
            });
        }
        "remove" => {
            // Déjà déchiffré plus haut
        }
        _ => {
            // "keep" : conserve le chiffrement ET les permissions /P d'origine
            if was_encrypted {
                let user_pwd = req.source_password.as_deref().unwrap_or("");
                let random_owner = random_hex_password(24)?;
                encrypt_document_aes256(&mut doc, user_pwd, &random_owner, orig_perms)?;
                reload_password = Some(user_pwd.to_string());
                warnings.push(
                    "Protection conservée en AES-256 avec les mêmes permissions, mais le mot de passe propriétaire d'origine n'étant pas récupérable, un mot de passe propriétaire aléatoire a été appliqué."
                        .to_string(),
                );
            }
        }
    }

    // 6b. Copie de sauvegarde .bak.pdf avant écrasement sur place (si activée et pas déjà présente)
    if req.create_backup && req.output_path == req.source_path {
        let out_p = Path::new(&req.output_path);
        if let (Some(parent), Some(stem)) = (out_p.parent(), out_p.file_stem()) {
            let bak_path = parent.join(format!("{}.bak.pdf", stem.to_string_lossy()));
            if !bak_path.exists() {
                fs::copy(out_p, &bak_path).map_err(|e| {
                    format!("Impossible de créer la copie de sauvegarde .bak.pdf: {e}")
                })?;
            }
        }
    }

    // 7. Sauvegarde atomique via fichier temporaire + sync_all (sans jamais supprimer la cible)
    save_doc_atomic(&mut doc, &req.output_path)?;

    let payload = load_pdf_document(&req.output_path, reload_password.as_deref())?;
    Ok(SavePdfResult {
        output_path: payload.path,
        file_name: payload.file_name,
        page_count: payload.page_count,
        file_size_bytes: payload.file_size_bytes,
        previous_size_bytes,
        is_encrypted: payload.is_encrypted,
        permissions: payload.permissions,
        data_base64: payload.data_base64,
        form_fields: payload.form_fields,
        metadata: payload.metadata,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// Fusion, extraction et découpage de PDF
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeSource {
    pub path: String,
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractResult {
    pub output_paths: Vec<String>,
    pub page_count: u32,
}

const INHERITABLE_PAGE_KEYS: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Copie sur la page les attributs hérités de ses nœuds `/Pages` parents, pour qu'elle reste
/// correcte une fois rattachée à un autre arbre de pages.
fn inherit_page_attributes(doc: &mut Document, page_id: ObjectId) {
    let (mut parent, mut missing): (Option<ObjectId>, Vec<&[u8]>) =
        match doc.get_object(page_id).and_then(|o| o.as_dict()) {
            Ok(d) => (
                d.get(b"Parent").and_then(|o| o.as_reference()).ok(),
                INHERITABLE_PAGE_KEYS
                    .iter()
                    .copied()
                    .filter(|k| !d.has(k))
                    .collect(),
            ),
            Err(_) => return,
        };

    let mut found: Vec<(&[u8], Object)> = Vec::new();
    let mut depth = 0;
    while let Some(pid) = parent {
        if missing.is_empty() || depth > 32 {
            break;
        }
        depth += 1;
        let Ok(pd) = doc.get_object(pid).and_then(|o| o.as_dict()) else {
            break;
        };
        missing.retain(|k| match pd.get(k) {
            Ok(v) => {
                found.push((*k, v.clone()));
                false
            }
            Err(_) => true,
        });
        parent = pd.get(b"Parent").and_then(|o| o.as_reference()).ok();
    }

    if let Ok(Object::Dictionary(d)) = doc.get_object_mut(page_id) {
        for (k, v) in found {
            d.set(k.to_vec(), v);
        }
    }
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn save_doc_atomic(doc: &mut Document, output_path: &str) -> Result<(), String> {
    let out = Path::new(output_path);
    crate::path_registry::validate_pdf_file_path(out)?;

    let mut rnd = [0u8; 6];
    let _ = getrandom::fill(&mut rnd);
    let nonce: u64 = rnd.iter().fold(0u64, |acc, &b| (acc << 8) | (b as u64));
    let tmp_path = format!("{output_path}.{nonce:012x}.editpdf.tmp");

    {
        let mut tmp_file = fs::File::create(&tmp_path)
            .map_err(|e| format!("Impossible de créer le fichier temporaire: {e}"))?;
        if let Err(e) = doc.save_to(&mut tmp_file) {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Erreur lors de l'écriture du PDF: {e}"));
        }
        if let Err(e) = tmp_file.sync_all() {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Erreur lors de la synchronisation disque: {e}"));
        }
    }

    if let Err(e) = fs::rename(&tmp_path, out) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Erreur lors de la finalisation du fichier PDF: {e}"
        ));
    }
    Ok(())
}

fn load_source(path: &str, password: Option<&str>) -> Result<Document, String> {
    check_file_size_limit(path)?;
    let bytes = fs::read(path)
        .map_err(|e| format!("Impossible de lire « {} » : {e}", file_name_of(path)))?;
    load_and_decrypt_bytes(&bytes, password)
        .map(|(doc, _, _)| doc)
        .map_err(|e| {
            if e.starts_with("PASSWORD_REQUIRED") {
                format!(
                    "PASSWORD_REQUIRED: « {} » est protégé par un mot de passe.",
                    file_name_of(path)
                )
            } else {
                e
            }
        })
}

fn pages_root_id(doc: &Document) -> Result<ObjectId, String> {
    doc.trailer
        .get(b"Root")
        .and_then(|o| o.as_reference())
        .and_then(|cat| doc.get_object(cat))
        .and_then(|o| o.as_dict())
        .and_then(|d| d.get(b"Pages"))
        .and_then(|o| o.as_reference())
        .map_err(|e| format!("Arbre des pages introuvable: {e}"))
}

/// Lit le tableau `/AcroForm /Fields` d'un document (référence ou dictionnaire inline).
fn acroform_fields(doc: &Document) -> Vec<Object> {
    let Ok(cat) = doc.catalog() else {
        return Vec::new();
    };
    let af = match cat.get(b"AcroForm") {
        Ok(Object::Reference(id)) => doc.get_object(*id).and_then(|o| o.as_dict()).ok(),
        Ok(Object::Dictionary(d)) => Some(d),
        _ => None,
    };
    let Some(af) = af else {
        return Vec::new();
    };
    match af.get(b"Fields") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Ajoute des champs au `/AcroForm` du document (le crée au besoin).
fn append_acroform_fields(doc: &mut Document, extra: Vec<Object>) -> Result<(), String> {
    if extra.is_empty() {
        return Ok(());
    }
    let cat_id = doc
        .trailer
        .get(b"Root")
        .and_then(|o| o.as_reference())
        .map_err(|e| format!("Catalogue introuvable: {e}"))?;

    let mut fields = acroform_fields(doc);
    fields.extend(extra);

    let af_ref = doc
        .get_object(cat_id)
        .and_then(|o| o.as_dict())
        .ok()
        .and_then(|d| d.get(b"AcroForm").ok())
        .and_then(|o| o.as_reference().ok());

    if let Some(af_id) = af_ref {
        if let Ok(Object::Dictionary(af)) = doc.get_object_mut(af_id) {
            af.set("Fields", Object::Array(fields));
            af.set("NeedAppearances", Object::Boolean(true));
        }
    } else if let Ok(Object::Dictionary(cat)) = doc.get_object_mut(cat_id) {
        if let Ok(Object::Dictionary(af)) = cat.get_mut(b"AcroForm") {
            af.set("Fields", Object::Array(fields));
            af.set("NeedAppearances", Object::Boolean(true));
        } else {
            let mut af = Dictionary::new();
            af.set("Fields", Object::Array(fields));
            af.set("NeedAppearances", Object::Boolean(true));
            cat.set("AcroForm", Object::Dictionary(af));
        }
    }
    Ok(())
}

/// Fusionne plusieurs PDF (dans l'ordre donné) en un seul fichier.
pub fn merge_pdf_documents(
    sources: &[MergeSource],
    output_path: &str,
) -> Result<PdfDocumentPayload, String> {
    if sources.len() < 2 {
        return Err("Sélectionnez au moins deux fichiers PDF à fusionner.".to_string());
    }

    let mut docs = Vec::with_capacity(sources.len());
    for src in sources {
        docs.push(load_source(&src.path, src.password.as_deref())?);
    }

    let mut iter = docs.into_iter();
    let mut base = iter
        .next()
        .ok_or_else(|| "Aucun document source fourni pour la fusion.".to_string())?;
    let base_pages_id = pages_root_id(&base)?;
    let mut added_kids: Vec<Object> = Vec::new();
    let mut extra_fields: Vec<Object> = Vec::new();

    // Suivi des noms de champs AcroForm existants pour renommer les conflits (`nom#2`, `nom#3`...)
    let mut used_field_names: HashSet<String> = acroform_fields(&base)
        .iter()
        .filter_map(|o| o.as_reference().ok())
        .filter_map(|id| base.get_object(id).ok().and_then(|o| o.as_dict().ok()))
        .filter_map(|d| d.get(b"T").ok())
        .filter_map(|o| match o {
            Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
            _ => None,
        })
        .collect();

    for mut doc in iter {
        let ids: Vec<ObjectId> = doc.get_pages().values().copied().collect();
        for id in ids {
            inherit_page_attributes(&mut doc, id);
        }

        let start = base.objects.keys().map(|id| id.0).max().unwrap_or(0) + 1;
        doc.renumber_objects_with(start);

        let page_ids: Vec<ObjectId> = doc.get_pages().values().copied().collect();
        let cat_id = doc.trailer.get(b"Root").and_then(|o| o.as_reference()).ok();
        let doc_fields = acroform_fields(&doc);
        for f_obj in &doc_fields {
            if let Ok(fid) = f_obj.as_reference() {
                if let Ok(Object::Dictionary(fdict)) = doc.get_object_mut(fid) {
                    let current_name = fdict.get(b"T").ok().and_then(|o| match o {
                        Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
                        _ => None,
                    });
                    if let Some(base_name) = current_name {
                        if used_field_names.contains(&base_name) {
                            let mut suffix = 2u32;
                            let mut candidate = format!("{base_name}#{suffix}");
                            while used_field_names.contains(&candidate) {
                                suffix += 1;
                                candidate = format!("{base_name}#{suffix}");
                            }
                            fdict.set("T", encode_pdf_text_string(&candidate));
                            used_field_names.insert(candidate);
                        } else {
                            used_field_names.insert(base_name);
                        }
                    }
                }
            }
        }
        extra_fields.extend(doc_fields);

        for (id, obj) in std::mem::take(&mut doc.objects) {
            if Some(id) == cat_id {
                continue;
            }
            if let Object::Dictionary(d) = &obj {
                if d.get(b"Type").and_then(|o| o.as_name()).ok() == Some(b"Pages".as_slice()) {
                    continue;
                }
            }
            base.objects.insert(id, obj);
        }

        for pid in page_ids {
            if let Ok(Object::Dictionary(pd)) = base.get_object_mut(pid) {
                pd.set("Parent", Object::Reference(base_pages_id));
            }
            added_kids.push(Object::Reference(pid));
        }
    }

    base.max_id = base.objects.keys().map(|id| id.0).max().unwrap_or(0);

    if let Ok(Object::Dictionary(root)) = base.get_object_mut(base_pages_id) {
        let mut kids = match root.get(b"Kids") {
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let count = root
            .get(b"Count")
            .and_then(|o| o.as_i64())
            .unwrap_or(kids.len() as i64);
        let added = added_kids.len() as i64;
        kids.extend(added_kids);
        root.set("Kids", Object::Array(kids));
        root.set("Count", Object::Integer(count + added));
    }

    append_acroform_fields(&mut base, extra_fields)?;
    base.renumber_objects();
    base.compress();
    save_doc_atomic(&mut base, output_path)?;
    load_pdf_document(output_path, None)
}

/// Analyse une sélection de pages du type `1-3, 5, 8-` (bornes incluses, sans doublon).
pub fn parse_page_ranges(spec: &str, total: u32) -> Result<Vec<u32>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("Indiquez au moins une page (ex : 1-3, 5).".to_string());
    }

    let parse_num = |s: &str, part: &str| -> Result<u32, String> {
        s.parse::<u32>()
            .map_err(|_| format!("Sélection de pages invalide : « {part} »."))
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for part in trimmed.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((s, e)) => {
                let (s, e) = (s.trim(), e.trim());
                let start = if s.is_empty() { 1 } else { parse_num(s, part)? };
                let end = if e.is_empty() {
                    total
                } else {
                    parse_num(e, part)?
                };
                (start, end)
            }
            None => {
                let n = parse_num(part, part)?;
                (n, n)
            }
        };
        if a == 0 || b == 0 || a > total || b > total {
            return Err(format!(
                "Page hors limites : « {part} » (le document compte {total} page{}).",
                if total > 1 { "s" } else { "" }
            ));
        }
        let range: Vec<u32> = if a <= b {
            (a..=b).collect()
        } else {
            (b..=a).rev().collect()
        };
        for p in range {
            if seen.insert(p) {
                out.push(p);
            }
        }
    }

    if out.is_empty() {
        return Err("Indiquez au moins une page (ex : 1-3, 5).".to_string());
    }
    Ok(out)
}

/// Collecte récursivement toutes les références d'objets atteignables depuis `obj`
/// (en ignorant `/Parent` afin de ne pas tirer tout l'arbre des autres pages).
fn collect_refs_excluding_parent(obj: &Object, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(arr) => {
            for item in arr {
                collect_refs_excluding_parent(item, out);
            }
        }
        Object::Dictionary(dict) => {
            for (k, v) in dict.iter() {
                if k == b"Parent" {
                    continue;
                }
                collect_refs_excluding_parent(v, out);
            }
        }
        Object::Stream(stream) => {
            for (k, v) in stream.dict.iter() {
                if k == b"Parent" {
                    continue;
                }
                collect_refs_excluding_parent(v, out);
            }
        }
        _ => {}
    }
}

/// Construit un nouveau document contenant uniquement les `pages` demandées (sans cloner tout `source`).
fn build_extracted_document(source: &Document, pages: &[u32]) -> Result<Document, String> {
    let orig_pages = source.get_pages();
    let selected_ids: Vec<ObjectId> = pages
        .iter()
        .filter_map(|p| orig_pages.get(p).copied())
        .collect();
    if selected_ids.is_empty() {
        return Err("Aucune page valide sélectionnée pour l'extraction.".to_string());
    }

    let mut out = Document::with_version(source.version.clone());
    let mut visited: HashSet<ObjectId> = HashSet::new();
    let mut queue: Vec<ObjectId> = Vec::new();

    // Copie les dictionnaires de pages sélectionnées (avec attributs hérités résolus)
    for &pid in &selected_ids {
        let mut page_dict = source
            .get_object(pid)
            .and_then(|o| o.as_dict())
            .map_err(|e| format!("Page source invalide: {e}"))?
            .clone();

        // Résout les attributs hérités depuis les nœuds `/Pages` parents sans muter `source`
        let mut missing: Vec<&[u8]> = INHERITABLE_PAGE_KEYS
            .iter()
            .copied()
            .filter(|k| !page_dict.has(k))
            .collect();
        let mut parent = page_dict.get(b"Parent").and_then(|o| o.as_reference()).ok();
        let mut depth = 0;
        while let Some(par_id) = parent {
            if missing.is_empty() || depth > 32 {
                break;
            }
            depth += 1;
            let Ok(pd) = source.get_object(par_id).and_then(|o| o.as_dict()) else {
                break;
            };
            missing.retain(|k| match pd.get(k) {
                Ok(v) => {
                    page_dict.set(k.to_vec(), v.clone());
                    false
                }
                Err(_) => true,
            });
            parent = pd.get(b"Parent").and_then(|o| o.as_reference()).ok();
        }

        let page_obj = Object::Dictionary(page_dict);
        collect_refs_excluding_parent(&page_obj, &mut queue);
        visited.insert(pid);
        out.objects.insert(pid, page_obj);
    }

    // Parcours DFS des seuls objets atteignables depuis ces pages
    while let Some(id) = queue.pop() {
        if !visited.insert(id) {
            continue;
        }
        if let Ok(obj) = source.get_object(id) {
            // Évite d'embarquer des nœuds `/Pages` parents
            if let Object::Dictionary(d) = obj {
                if d.get(b"Type").and_then(|o| o.as_name()).ok() == Some(b"Pages".as_slice()) {
                    continue;
                }
            }
            collect_refs_excluding_parent(obj, &mut queue);
            out.objects.insert(id, obj.clone());
        }
    }

    out.max_id = out.objects.keys().map(|id| id.0).max().unwrap_or(0);
    let pages_root = out.new_object_id();
    for &pid in &selected_ids {
        if let Ok(Object::Dictionary(pd)) = out.get_object_mut(pid) {
            pd.set("Parent", Object::Reference(pages_root));
        }
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(
            selected_ids
                .iter()
                .map(|&id| Object::Reference(id))
                .collect(),
        ),
    );
    pages_dict.set("Count", Object::Integer(selected_ids.len() as i64));
    out.objects
        .insert(pages_root, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root));
    let cat_id = out.add_object(Object::Dictionary(catalog));
    out.trailer.set("Root", Object::Reference(cat_id));

    out.renumber_objects();
    out.compress();
    Ok(out)
}

/// Extrait des pages vers un nouveau PDF (`mode = "single"`, `output` = fichier) ou découpe
/// chaque page sélectionnée dans son propre fichier (`mode = "split"`, `output` = dossier).
#[cfg_attr(not(test), allow(dead_code))]
pub fn extract_pdf_pages(
    source_path: &str,
    password: Option<&str>,
    ranges: &str,
    mode: &str,
    output: &str,
) -> Result<ExtractResult, String> {
    let source = load_source(source_path, password)?;
    let total = source.get_pages().len() as u32;
    let pages = parse_page_ranges(ranges, total)?;

    match mode {
        "split" => {
            let dir = Path::new(output);
            if !dir.is_dir() {
                return Err(format!("Dossier de destination introuvable : {output}"));
            }
            let raw_stem = Path::new(source_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".to_string());
            let clean_stem: String = raw_stem
                .chars()
                .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                .collect();
            let stem = if clean_stem.trim().is_empty() {
                "document"
            } else {
                clean_stem.trim()
            };
            let width = total.to_string().len();
            let mut paths = Vec::with_capacity(pages.len());
            for p in &pages {
                let mut doc = build_extracted_document(&source, &[*p])?;
                let out = dir.join(format!("{stem}_page_{p:0width$}.pdf"));
                if out.parent() != Some(dir) {
                    return Err("Nom de fichier généré hors du dossier autorisé.".to_string());
                }
                let out_s = out.to_string_lossy().to_string();
                save_doc_atomic(&mut doc, &out_s)?;
                paths.push(out_s);
            }
            Ok(ExtractResult {
                output_paths: paths,
                page_count: pages.len() as u32,
            })
        }
        _ => {
            let mut doc = build_extracted_document(&source, &pages)?;
            save_doc_atomic(&mut doc, output)?;
            Ok(ExtractResult {
                output_paths: vec![output.to_string()],
                page_count: doc.get_pages().len() as u32,
            })
        }
    }
}

// === Outils de pages avancés (EDI-30) ===
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageToolAction {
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
        source_path: String,
        #[serde(default)]
        source_password: Option<String>,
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

fn page_media_box(doc: &Document, page_id: ObjectId) -> [f64; 4] {
    let mut cur = Some(page_id);
    let mut depth = 0;
    while let Some(id) = cur {
        if depth > 16 {
            break;
        }
        depth += 1;
        let Ok(dict) = doc.get_object(id).and_then(|o| o.as_dict()) else {
            break;
        };
        if let Ok(arr) = dict.get(b"MediaBox").and_then(|o| o.as_array()) {
            if arr.len() >= 4 {
                let n = |o: &Object| match o {
                    Object::Real(v) => *v,
                    Object::Integer(v) => *v as f64,
                    _ => 0.0,
                };
                return [n(&arr[0]), n(&arr[1]), n(&arr[2]), n(&arr[3])];
            }
        }
        cur = dict.get(b"Parent").and_then(|o| o.as_reference()).ok();
    }
    [0.0, 0.0, 595.0, 842.0]
}

fn flatten_pages_tree_with_order(
    doc: &mut Document,
    ordered_page_ids: Vec<ObjectId>,
) -> Result<(), String> {
    let pages_root_id = doc
        .catalog()
        .map_err(|e| format!("Catalogue PDF invalide: {e}"))?
        .get(b"Pages")
        .and_then(|o| o.as_reference())
        .map_err(|e| format!("Arbre /Pages introuvable: {e}"))?;

    for &pid in &ordered_page_ids {
        if let Ok(Object::Dictionary(d)) = doc.get_object_mut(pid) {
            d.set("Parent", Object::Reference(pages_root_id));
        }
    }
    if let Ok(Object::Dictionary(root)) = doc.get_object_mut(pages_root_id) {
        root.set(
            "Kids",
            Object::Array(
                ordered_page_ids
                    .iter()
                    .map(|&id| Object::Reference(id))
                    .collect(),
            ),
        );
        root.set("Count", Object::Integer(ordered_page_ids.len() as i64));
    }
    Ok(())
}

fn ordered_page_ids_of(doc: &Document) -> Vec<ObjectId> {
    let pages = doc.get_pages();
    let mut pairs: Vec<(u32, ObjectId)> = pages.into_iter().collect();
    pairs.sort_by_key(|(num, _)| *num);
    pairs.into_iter().map(|(_, id)| id).collect()
}

fn insert_blank_page_in_doc(doc: &mut Document, after_page: u32) -> Result<(), String> {
    let mut ids = ordered_page_ids_of(doc);
    let ref_box = if !ids.is_empty() {
        let idx = (after_page.saturating_sub(1) as usize).min(ids.len() - 1);
        page_media_box(doc, ids[idx])
    } else {
        [0.0, 0.0, 595.0, 842.0]
    };

    let content_id = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    let mut page_dict = Dictionary::new();
    page_dict.set("Type", Object::Name(b"Page".to_vec()));
    page_dict.set(
        "MediaBox",
        Object::Array(ref_box.iter().map(|&v| Object::Real(v)).collect()),
    );
    page_dict.set("Resources", Object::Dictionary(Dictionary::new()));
    page_dict.set("Contents", Object::Reference(content_id));
    let new_page_id = doc.add_object(Object::Dictionary(page_dict));

    let insert_at = (after_page as usize).min(ids.len());
    ids.insert(insert_at, new_page_id);
    flatten_pages_tree_with_order(doc, ids)
}

fn duplicate_page_in_doc(doc: &mut Document, page_number: u32) -> Result<(), String> {
    let mut ids = ordered_page_ids_of(doc);
    if page_number == 0 || (page_number as usize) > ids.len() {
        return Err("Numéro de page invalide pour duplication.".to_string());
    }
    let src_id = ids[(page_number - 1) as usize];
    let mb = page_media_box(doc, src_id);
    let content_bytes = doc.get_page_content(src_id);
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content_bytes));

    let mut page_dict = doc
        .get_object(src_id)
        .and_then(|o| o.as_dict())
        .map_err(|e| format!("Page introuvable: {e}"))?
        .clone();
    page_dict.set(
        "MediaBox",
        Object::Array(mb.iter().map(|&v| Object::Real(v)).collect()),
    );
    page_dict.set("Contents", Object::Reference(content_id));
    page_dict.remove(b"Annots");
    let dup_id = doc.add_object(Object::Dictionary(page_dict));

    ids.insert(page_number as usize, dup_id);
    flatten_pages_tree_with_order(doc, ids)
}

fn insert_image_page_in_doc(
    doc: &mut Document,
    after_page: u32,
    pixel_width: u32,
    pixel_height: u32,
    rgb_base64: &str,
    jpeg_base64: Option<&str>,
) -> Result<(), String> {
    if pixel_width == 0 || pixel_height == 0 {
        return Err("Dimensions d'image invalides.".to_string());
    }
    // Ajuste l'image dans un feuillet A4 (portrait ou paysage)
    let (page_w, page_h) = if pixel_width > pixel_height {
        (842.0_f64, 595.0_f64)
    } else {
        (595.0_f64, 842.0_f64)
    };
    let scale = (page_w / pixel_width as f64).min(page_h / pixel_height as f64);
    let draw_w = pixel_width as f64 * scale;
    let draw_h = pixel_height as f64 * scale;
    let offset_x = (page_w - draw_w) / 2.0;
    let offset_y = (page_h - draw_h) / 2.0;

    let mut img_dict = Dictionary::new();
    img_dict.set("Type", Object::Name(b"XObject".to_vec()));
    img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
    img_dict.set("Width", Object::Integer(pixel_width as i64));
    img_dict.set("Height", Object::Integer(pixel_height as i64));
    img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    img_dict.set("BitsPerComponent", Object::Integer(8));

    let img_stream = if let Some(jb64) = jpeg_base64.filter(|s| !s.is_empty()) {
        let jbytes = base64::engine::general_purpose::STANDARD
            .decode(jb64)
            .map_err(|e| format!("JPEG invalide: {e}"))?;
        img_dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        Stream::new(img_dict, jbytes)
    } else {
        let rgb = base64::engine::general_purpose::STANDARD
            .decode(rgb_base64)
            .map_err(|e| format!("Image RGB invalide: {e}"))?;
        let mut s = Stream::new(img_dict, rgb);
        let _ = s.compress();
        s
    };
    let img_id = doc.add_object(img_stream);

    let mut xobjs = Dictionary::new();
    xobjs.set("ImPage", Object::Reference(img_id));
    let mut resources = Dictionary::new();
    resources.set("XObject", Object::Dictionary(xobjs));

    let ops = Content {
        operations: vec![
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![
                    Object::Real(draw_w),
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(draw_h),
                    Object::Real(offset_x),
                    Object::Real(offset_y),
                ],
            ),
            Operation::new("Do", vec![Object::Name(b"ImPage".to_vec())]),
            Operation::new("Q", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(
        Dictionary::new(),
        ops.encode()
            .map_err(|e| format!("Encodage contenu image: {e}"))?,
    ));

    let mut page_dict = Dictionary::new();
    page_dict.set("Type", Object::Name(b"Page".to_vec()));
    page_dict.set(
        "MediaBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(page_w),
            Object::Real(page_h),
        ]),
    );
    page_dict.set("Resources", Object::Dictionary(resources));
    page_dict.set("Contents", Object::Reference(content_id));
    let new_page_id = doc.add_object(Object::Dictionary(page_dict));

    let mut ids = ordered_page_ids_of(doc);
    let insert_at = (after_page as usize).min(ids.len());
    ids.insert(insert_at, new_page_id);
    flatten_pages_tree_with_order(doc, ids)
}

fn insert_pdf_pages_in_doc(
    doc: &mut Document,
    source_path: &str,
    source_password: Option<&str>,
    ranges: &str,
    after_page: u32,
) -> Result<(), String> {
    let (src_session, _) = open_document_session(source_path, source_password)?;
    let src_doc = src_session.doc;
    let src_total = src_doc.get_pages().len() as u32;
    let selected_nums = if ranges.trim().is_empty() {
        (1..=src_total).collect::<Vec<u32>>()
    } else {
        parse_page_ranges(ranges, src_total)?
    };
    let mut sub = build_extracted_document(&src_doc, &selected_nums)?;

    let mut ids = ordered_page_ids_of(doc);
    let sub_page_ids = ordered_page_ids_of(&sub);

    // Renumérote les objets du sous-document au-dessus de doc.max_id
    doc.max_id = doc.objects.keys().map(|(id, _)| *id).max().unwrap_or(0);
    sub.renumber_objects_with(doc.max_id + 1);
    let shift = doc.max_id;
    let _ = shift;
    let shifted_sub_pages = ordered_page_ids_of(&sub);
    let _ = sub_page_ids;

    // Retire Catalog et racine /Pages du sous-document avant import
    let sub_catalog_id = sub.trailer.get(b"Root").and_then(|o| o.as_reference()).ok();
    let sub_pages_root = sub
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Pages").and_then(|o| o.as_reference()).ok());
    for (oid, obj) in sub.objects {
        if Some(oid) == sub_catalog_id || Some(oid) == sub_pages_root {
            continue;
        }
        doc.objects.insert(oid, obj);
    }
    doc.max_id = doc.objects.keys().map(|(id, _)| *id).max().unwrap_or(0);

    let insert_at = (after_page as usize).min(ids.len());
    for (offset, pid) in shifted_sub_pages.into_iter().enumerate() {
        ids.insert(insert_at + offset, pid);
    }
    flatten_pages_tree_with_order(doc, ids)
}

fn crop_or_resize_pages_in_doc(
    doc: &mut Document,
    ranges: &str,
    margin_left: f32,
    margin_bottom: f32,
    margin_right: f32,
    margin_top: f32,
    resize_preset: &str,
) -> Result<(), String> {
    let total = doc.get_pages().len() as u32;
    let targets = if ranges.trim().is_empty() {
        (1..=total).collect::<Vec<u32>>()
    } else {
        parse_page_ranges(ranges, total)?
    };
    let pages_map = doc.get_pages();
    for p in targets {
        let Some(&pid) = pages_map.get(&p) else {
            continue;
        };
        let mb = page_media_box(doc, pid);
        if let Ok(Object::Dictionary(d)) = doc.get_object_mut(pid) {
            match resize_preset {
                "A4" => {
                    d.set(
                        "MediaBox",
                        Object::Array(vec![
                            Object::Real(0.0),
                            Object::Real(0.0),
                            Object::Real(595.0),
                            Object::Real(842.0),
                        ]),
                    );
                    d.remove(b"CropBox");
                }
                "Letter" => {
                    d.set(
                        "MediaBox",
                        Object::Array(vec![
                            Object::Real(0.0),
                            Object::Real(0.0),
                            Object::Real(612.0),
                            Object::Real(792.0),
                        ]),
                    );
                    d.remove(b"CropBox");
                }
                _ => {
                    let x0 = mb[0] + (margin_left.max(0.0) as f64);
                    let y0 = mb[1] + (margin_bottom.max(0.0) as f64);
                    let x1 = (mb[2] - (margin_right.max(0.0) as f64)).max(x0 + 36.0);
                    let y1 = (mb[3] - (margin_top.max(0.0) as f64)).max(y0 + 36.0);
                    d.set(
                        "CropBox",
                        Object::Array(vec![
                            Object::Real(x0),
                            Object::Real(y0),
                            Object::Real(x1),
                            Object::Real(y1),
                        ]),
                    );
                }
            }
        }
    }
    Ok(())
}

fn decorate_pages_in_doc(
    doc: &mut Document,
    ranges: &str,
    header: &str,
    footer: &str,
    watermark: &str,
    page_numbers: bool,
) -> Result<(), String> {
    let total = doc.get_pages().len() as u32;
    let targets = if ranges.trim().is_empty() {
        (1..=total).collect::<Vec<u32>>()
    } else {
        parse_page_ranges(ranges, total)?
    };
    let pages_map = doc.get_pages();

    for p in targets {
        let Some(&pid) = pages_map.get(&p) else {
            continue;
        };
        let mb = page_media_box(doc, pid);
        let w = mb[2] - mb[0];
        let h = mb[3] - mb[1];
        let font_alias = ensure_standard_font(doc, pid, "Helvetica")?;
        let font_bytes = font_alias.as_bytes().to_vec();
        let wm_gs = if !watermark.trim().is_empty() {
            let mut gs_dict = Dictionary::new();
            gs_dict.set("Type", Object::Name(b"ExtGState".to_vec()));
            gs_dict.set("ca", Object::Real(0.22));
            gs_dict.set("CA", Object::Real(0.22));
            let gs_id = doc.add_object(Object::Dictionary(gs_dict));
            ensure_page_resource_entry(doc, pid, b"ExtGState", "GSWM", gs_id)?;
            Some(b"GSWM".to_vec())
        } else {
            None
        };

        let mut ops = Vec::new();
        ops.push(Operation::new("q", vec![]));

        if !header.trim().is_empty() {
            let text = header
                .replace("{n}", &p.to_string())
                .replace("{total}", &total.to_string());
            let enc = encode_winansi(&text);
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "rg",
                vec![Object::Real(0.35), Object::Real(0.35), Object::Real(0.4)],
            ));
            ops.push(Operation::new(
                "Tf",
                vec![Object::Name(font_bytes.clone()), Object::Real(9.5)],
            ));
            ops.push(Operation::new(
                "Tm",
                vec![
                    Object::Real(1.0),
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(1.0),
                    Object::Real(mb[0] + 36.0),
                    Object::Real(mb[3] - 24.0),
                ],
            ));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(enc, StringFormat::Literal)],
            ));
            ops.push(Operation::new("ET", vec![]));
        }

        let footer_str = if page_numbers && !footer.trim().is_empty() {
            format!("{} — Page {p} / {total}", footer.trim())
        } else if page_numbers {
            format!("Page {p} / {total}")
        } else {
            footer
                .replace("{n}", &p.to_string())
                .replace("{total}", &total.to_string())
        };
        if !footer_str.trim().is_empty() {
            let enc = encode_winansi(&footer_str);
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "rg",
                vec![Object::Real(0.35), Object::Real(0.35), Object::Real(0.4)],
            ));
            ops.push(Operation::new(
                "Tf",
                vec![Object::Name(font_bytes.clone()), Object::Real(9.5)],
            ));
            ops.push(Operation::new(
                "Tm",
                vec![
                    Object::Real(1.0),
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(1.0),
                    Object::Real(mb[0] + 36.0),
                    Object::Real(mb[1] + 18.0),
                ],
            ));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(enc, StringFormat::Literal)],
            ));
            ops.push(Operation::new("ET", vec![]));
        }

        if let Some(gs) = wm_gs {
            let enc = encode_winansi(watermark.trim());
            let rad = 35.0_f64.to_radians();
            let c = rad.cos();
            let s = rad.sin();
            ops.push(Operation::new("q", vec![]));
            ops.push(Operation::new("gs", vec![Object::Name(gs)]));
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "rg",
                vec![Object::Real(0.6), Object::Real(0.1), Object::Real(0.1)],
            ));
            ops.push(Operation::new(
                "Tf",
                vec![Object::Name(font_bytes), Object::Real(48.0)],
            ));
            ops.push(Operation::new(
                "Tm",
                vec![
                    Object::Real(c),
                    Object::Real(s),
                    Object::Real(-s),
                    Object::Real(c),
                    Object::Real(mb[0] + w * 0.22),
                    Object::Real(mb[1] + h * 0.32),
                ],
            ));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(enc, StringFormat::Literal)],
            ));
            ops.push(Operation::new("ET", vec![]));
            ops.push(Operation::new("Q", vec![]));
        }

        ops.push(Operation::new("Q", vec![]));
        doc.add_to_page_content(pid, Content { operations: ops })
            .map_err(|e| format!("Ajout décorations page: {e}"))?;
    }
    Ok(())
}

pub fn apply_page_tool_to_session(
    session: &OpenDocumentSession,
    action: PageToolAction,
    file_name: String,
) -> Result<(OpenDocumentSession, DocumentMetaSummary), String> {
    let mut doc = session.doc.clone();
    match action {
        PageToolAction::InsertBlank { after_page } => {
            insert_blank_page_in_doc(&mut doc, after_page)?
        }
        PageToolAction::Duplicate { page_number } => duplicate_page_in_doc(&mut doc, page_number)?,
        PageToolAction::InsertImagePage {
            after_page,
            pixel_width,
            pixel_height,
            rgb_base64,
            jpeg_base64,
        } => insert_image_page_in_doc(
            &mut doc,
            after_page,
            pixel_width,
            pixel_height,
            &rgb_base64,
            jpeg_base64.as_deref(),
        )?,
        PageToolAction::InsertPdfPages {
            after_page,
            source_path,
            source_password,
            ranges,
        } => insert_pdf_pages_in_doc(
            &mut doc,
            &source_path,
            source_password.as_deref(),
            &ranges,
            after_page,
        )?,
        PageToolAction::CropOrResize {
            ranges,
            margin_left,
            margin_bottom,
            margin_right,
            margin_top,
            resize_preset,
        } => crop_or_resize_pages_in_doc(
            &mut doc,
            &ranges,
            margin_left,
            margin_bottom,
            margin_right,
            margin_top,
            &resize_preset,
        )?,
        PageToolAction::DecoratePages {
            ranges,
            header,
            footer,
            watermark,
            page_numbers,
        } => decorate_pages_in_doc(
            &mut doc,
            &ranges,
            &header,
            &footer,
            &watermark,
            page_numbers,
        )?,
    }

    let mut display_bytes = Vec::new();
    doc.save_to(&mut display_bytes)
        .map_err(|e| format!("Impossible de générer l'aperçu PDF: {e}"))?;
    let file_size_bytes = display_bytes.len() as u64;
    let summary = DocumentMetaSummary {
        file_name,
        page_count: doc.get_pages().len() as u32,
        file_size_bytes,
        is_encrypted: session.was_encrypted,
        permissions: EncryptionPermissionsInfo::from_permissions(session.orig_permissions),
        metadata: read_metadata(&doc),
        form_fields: extract_form_fields(&doc),
    };
    let next_session = OpenDocumentSession {
        doc,
        was_encrypted: session.was_encrypted,
        orig_permissions: session.orig_permissions,
        display_bytes,
        file_size_bytes,
    };
    Ok((next_session, summary))
}

// === Compression réelle d'images & déduplication (EDI-32) ===
fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn replace_object_refs(obj: &mut Object, map: &HashMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            if let Some(&target) = map.get(id) {
                *id = target;
            }
        }
        Object::Array(arr) => {
            for item in arr.iter_mut() {
                replace_object_refs(item, map);
            }
        }
        Object::Dictionary(dict) => {
            for (_, v) in dict.iter_mut() {
                replace_object_refs(v, map);
            }
        }
        Object::Stream(stream) => {
            for (_, v) in stream.dict.iter_mut() {
                replace_object_refs(v, map);
            }
        }
        _ => {}
    }
}

/// Déduplique les objets XObject `/Subtype /Image` strictement identiques (même dimensions, espace couleur, filtre et octets).
pub fn deduplicate_image_xobjects(doc: &mut Document) -> usize {
    let mut seen: HashMap<(u64, usize, i64, i64), ObjectId> = HashMap::new();
    let mut replacements: HashMap<ObjectId, ObjectId> = HashMap::new();

    let mut ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    ids.sort();
    for oid in ids {
        let Some(Object::Stream(s)) = doc.objects.get(&oid) else {
            continue;
        };
        let is_img = s
            .dict
            .get(b"Subtype")
            .and_then(|o| o.as_name())
            .map(|n| n == b"Image")
            .unwrap_or(false);
        if !is_img || s.dict.has(b"SMask") {
            continue;
        }
        let w = s.dict.get(b"Width").and_then(|o| o.as_i64()).unwrap_or(0);
        let h = s.dict.get(b"Height").and_then(|o| o.as_i64()).unwrap_or(0);
        let key = (fnv1a_64(&s.content), s.content.len(), w, h);
        if let Some(&canon) = seen.get(&key) {
            if let Some(Object::Stream(canon_s)) = doc.objects.get(&canon) {
                if canon_s.content == s.content
                    && canon_s.dict.get(b"Filter").ok() == s.dict.get(b"Filter").ok()
                {
                    replacements.insert(oid, canon);
                }
            }
        } else {
            seen.insert(key, oid);
        }
    }

    if replacements.is_empty() {
        return 0;
    }
    let count = replacements.len();
    for obj in doc.objects.values_mut() {
        replace_object_refs(obj, &replacements);
    }
    doc.prune_objects();
    count
}

fn is_rgb_grayscale(rgb: &[u8]) -> bool {
    let step = ((rgb.len() / 3) / 1024).max(1) * 3;
    let mut i = 0;
    while i + 2 < rgb.len() {
        let r = rgb[i] as i16;
        let g = rgb[i + 1] as i16;
        let b = rgb[i + 2] as i16;
        if (r - g).abs() > 4 || (r - b).abs() > 4 {
            return false;
        }
        i += step;
    }
    true
}

/// Rééchantillonne et réencode en JPEG en parallèle (rayon) les images embarquées dépassant la résolution cible.
pub fn optimize_embedded_images(doc: &mut Document, preset: &str) -> usize {
    use image::codecs::jpeg::JpegEncoder;
    use image::imageops::FilterType;
    use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
    use rayon::prelude::*;

    let (max_dim, quality): (u32, u8) = match preset {
        "print" => (2480, 86),
        "email" => (1240, 74),
        "screen" => (800, 62),
        _ => return 0,
    };

    struct ImgJob {
        oid: ObjectId,
        width: u32,
        height: u32,
        is_jpeg: bool,
        is_gray: bool,
        orig_len: usize,
        bytes: Vec<u8>,
    }

    let mut jobs: Vec<ImgJob> = Vec::new();
    for (&oid, obj) in &doc.objects {
        let Object::Stream(s) = obj else { continue };
        let is_img = s
            .dict
            .get(b"Subtype")
            .and_then(|o| o.as_name())
            .map(|n| n == b"Image")
            .unwrap_or(false);
        if !is_img || s.dict.has(b"SMask") || s.dict.has(b"Mask") {
            continue;
        }
        if s.dict
            .get(b"ImageMask")
            .and_then(|o| o.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let bpc = s
            .dict
            .get(b"BitsPerComponent")
            .and_then(|o| o.as_i64())
            .unwrap_or(8);
        if bpc != 8 {
            continue;
        }
        let w = s.dict.get(b"Width").and_then(|o| o.as_i64()).unwrap_or(0) as u32;
        let h = s.dict.get(b"Height").and_then(|o| o.as_i64()).unwrap_or(0) as u32;
        if w < 64 || h < 64 || w > 16000 || h > 16000 {
            continue;
        }
        let cs_name = s.dict.get(b"ColorSpace").and_then(|o| o.as_name()).ok();
        let is_gray = matches!(cs_name, Some(b"DeviceGray"));
        let is_rgb = matches!(cs_name, Some(b"DeviceRGB"));
        if !is_gray && !is_rgb {
            continue;
        }
        let filter_name = s.dict.get(b"Filter").and_then(|o| o.as_name()).ok();
        let is_jpeg = matches!(filter_name, Some(b"DCTDecode"));
        let is_flate_or_raw = filter_name.is_none() || matches!(filter_name, Some(b"FlateDecode"));
        if !is_jpeg && !is_flate_or_raw {
            continue;
        }
        let raw_bytes = if is_jpeg {
            s.content.clone()
        } else if matches!(filter_name, Some(b"FlateDecode")) {
            let Ok(dec) = s.decompressed_content() else {
                continue;
            };
            dec
        } else {
            s.content.clone()
        };
        jobs.push(ImgJob {
            oid,
            width: w,
            height: h,
            is_jpeg,
            is_gray,
            orig_len: s.content.len(),
            bytes: raw_bytes,
        });
    }

    struct ImgResult {
        oid: ObjectId,
        new_w: u32,
        new_h: u32,
        is_gray: bool,
        jpeg: Vec<u8>,
    }

    let results: Vec<ImgResult> = jobs
        .into_par_iter()
        .filter_map(|job| {
            let img: DynamicImage = if job.is_jpeg {
                image::load_from_memory_with_format(&job.bytes, ImageFormat::Jpeg).ok()?
            } else if job.is_gray {
                let g = GrayImage::from_raw(job.width, job.height, job.bytes)?;
                DynamicImage::ImageLuma8(g)
            } else {
                let r = RgbImage::from_raw(job.width, job.height, job.bytes)?;
                DynamicImage::ImageRgb8(r)
            };

            let resized = if img.width() > max_dim || img.height() > max_dim {
                img.resize(max_dim, max_dim, FilterType::Triangle)
            } else {
                img
            };
            let new_w = resized.width();
            let new_h = resized.height();

            let mut out_buf = Vec::new();
            let final_gray = if job.is_gray {
                true
            } else {
                let rgb = resized.to_rgb8();
                is_rgb_grayscale(rgb.as_raw())
            };

            if final_gray {
                let luma = resized.to_luma8();
                let mut enc = JpegEncoder::new_with_quality(&mut out_buf, quality);
                enc.encode(luma.as_raw(), new_w, new_h, image::ExtendedColorType::L8)
                    .ok()?;
            } else {
                let rgb = resized.to_rgb8();
                let mut enc = JpegEncoder::new_with_quality(&mut out_buf, quality);
                enc.encode(rgb.as_raw(), new_w, new_h, image::ExtendedColorType::Rgb8)
                    .ok()?;
            }

            // N'applique que si la taille diminue effectivement
            if out_buf.len() >= job.orig_len {
                return None;
            }
            Some(ImgResult {
                oid: job.oid,
                new_w,
                new_h,
                is_gray: final_gray,
                jpeg: out_buf,
            })
        })
        .collect();

    let count = results.len();
    for res in results {
        if let Ok(Object::Stream(s)) = doc.get_object_mut(res.oid) {
            s.dict.set("Width", Object::Integer(res.new_w as i64));
            s.dict.set("Height", Object::Integer(res.new_h as i64));
            s.dict.set(
                "ColorSpace",
                Object::Name(if res.is_gray {
                    b"DeviceGray".to_vec()
                } else {
                    b"DeviceRGB".to_vec()
                }),
            );
            s.dict.set("BitsPerComponent", Object::Integer(8));
            s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            s.dict.remove(b"DecodeParms");
            s.dict.set("Length", Object::Integer(res.jpeg.len() as i64));
            s.content = res.jpeg;
        }
    }
    count
}

pub fn estimate_compression_sizes(session: &OpenDocumentSession) -> CompressionEstimate {
    let mut image_count = 0u32;
    let mut images_total_bytes = 0u64;
    for obj in session.doc.objects.values() {
        let Object::Stream(s) = obj else { continue };
        let is_img = s
            .dict
            .get(b"Subtype")
            .and_then(|o| o.as_name())
            .map(|n| n == b"Image")
            .unwrap_or(false);
        if is_img {
            image_count += 1;
            images_total_bytes += s.content.len() as u64;
        }
    }
    let current = session.file_size_bytes;
    let non_img = current.saturating_sub(images_total_bytes);
    CompressionEstimate {
        current_bytes: current,
        image_count,
        images_total_bytes,
        estimated_print: non_img + (images_total_bytes as f64 * 0.72) as u64,
        estimated_email: non_img + (images_total_bytes as f64 * 0.42) as u64,
        estimated_screen: non_img + (images_total_bytes as f64 * 0.22) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_sample_pdf(path: &str) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();

        let mut font_dict = Dictionary::new();
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(Object::Dictionary(font_dict));

        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let resources_id = doc.add_object(Object::Dictionary(resources));

        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), Object::Real(14.0)]),
                Operation::new("Td", vec![Object::Real(72.0), Object::Real(720.0)]),
                Operation::new(
                    "Tj",
                    vec![Object::String(
                        b"Bonjour PDF".to_vec(),
                        StringFormat::Literal,
                    )],
                ),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content.encode().unwrap()));

        // Champ formulaire AcroForm texte
        let mut widget = Dictionary::new();
        widget.set("Type", Object::Name(b"Annot".to_vec()));
        widget.set("Subtype", Object::Name(b"Widget".to_vec()));
        widget.set("FT", Object::Name(b"Tx".to_vec()));
        widget.set(
            "T",
            Object::String(b"nom_client".to_vec(), StringFormat::Literal),
        );
        widget.set(
            "V",
            Object::String(b"Initial".to_vec(), StringFormat::Literal),
        );
        widget.set(
            "Rect",
            Object::Array(vec![
                Object::Real(72.0),
                Object::Real(650.0),
                Object::Real(250.0),
                Object::Real(672.0),
            ]),
        );
        let widget_id = doc.add_object(Object::Dictionary(widget));

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ]),
        );
        page.set("Resources", Object::Reference(resources_id));
        page.set("Contents", Object::Reference(content_id));
        page.set("Annots", Object::Array(vec![Object::Reference(widget_id)]));
        let page_id = doc.add_object(Object::Dictionary(page));

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut acroform = Dictionary::new();
        acroform.set("Fields", Object::Array(vec![Object::Reference(widget_id)]));
        let acroform_id = doc.add_object(Object::Dictionary(acroform));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        catalog.set("AcroForm", Object::Reference(acroform_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        doc.save(path).unwrap();
    }

    #[test]
    fn test_edit_text_and_form_roundtrip() {
        let dir = std::env::temp_dir();
        let src = dir.join("editpdf_test_src.pdf");
        let out = dir.join("editpdf_test_out.pdf");
        let src_s = src.to_string_lossy().to_string();
        let out_s = out.to_string_lossy().to_string();

        create_sample_pdf(&src_s);

        let loaded = load_pdf_document(&src_s, None).expect("load_pdf_document devrait réussir");
        assert_eq!(loaded.page_count, 1);
        assert_eq!(loaded.form_fields.len(), 1);
        assert_eq!(loaded.form_fields[0].name, "nom_client");
        assert_eq!(loaded.form_fields[0].value, "Initial");

        let saved = save_pdf_document(SavePdfRequest {
            source_path: src_s.clone(),
            output_path: out_s.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 72.0,
                y: 720.0,
                box_x: 72.0,
                box_y: 716.0,
                box_width: 90.0,
                box_height: 16.0,
                new_text: "Texte modifié éàç".to_string(),
                font_size: 14.0,
                font_family: "Helvetica".to_string(),
                angle_deg: 0.0,
                color_hex: "#111827".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: false,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![FormFieldUpdate {
                widget_obj_id: None,
                name: "nom_client".to_string(),
                field_type: "text".to_string(),
                value: "Alice Dupont".to_string(),
                checked: false,
                on_state: "Yes".to_string(),
            }],
            page_ops: None,
            metadata: Some(PdfMetadata {
                title: "Facture révisée".to_string(),
                author: "EditPDF".to_string(),
                subject: "Test".to_string(),
                keywords: "pdf,rust".to_string(),
            }),
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("save_pdf_document devrait réussir");

        assert_eq!(saved.page_count, 1);
        assert_eq!(saved.metadata.title, "Facture révisée");
        assert_eq!(saved.form_fields[0].value, "Alice Dupont");

        let _ = fs::remove_file(src);
        let _ = fs::remove_file(out);
    }

    fn create_multipage_pdf(path: &str, count: usize) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();

        let mut font_dict = Dictionary::new();
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(Object::Dictionary(font_dict));

        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let resources_id = doc.add_object(Object::Dictionary(resources));

        let mut kids = Vec::new();
        for i in 1..=count {
            let label = format!("PAGE_MARKER_{i}");
            let content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), Object::Real(14.0)]),
                    Operation::new("Td", vec![Object::Real(72.0), Object::Real(720.0)]),
                    Operation::new(
                        "Tj",
                        vec![Object::String(label.into_bytes(), StringFormat::Literal)],
                    ),
                    Operation::new("ET", vec![]),
                ],
            };
            let content_id =
                doc.add_object(Stream::new(Dictionary::new(), content.encode().unwrap()));

            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(595),
                    Object::Integer(842),
                ]),
            );
            page.set("Resources", Object::Reference(resources_id));
            page.set("Contents", Object::Reference(content_id));
            let page_id = doc.add_object(Object::Dictionary(page));
            kids.push(Object::Reference(page_id));
        }

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(kids));
        pages.set("Count", Object::Integer(count as i64));
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        doc.save(path).unwrap();
    }

    #[test]
    fn test_page_reorder_rotate_and_delete() {
        let dir = std::env::temp_dir();
        let src = dir.join("editpdf_pages_src.pdf");
        let out = dir.join("editpdf_pages_out.pdf");
        let src_s = src.to_string_lossy().to_string();
        let out_s = out.to_string_lossy().to_string();

        create_multipage_pdf(&src_s, 3);

        let mut rotations = HashMap::new();
        rotations.insert(3, 90);

        let saved = save_pdf_document(SavePdfRequest {
            source_path: src_s.clone(),
            output_path: out_s.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: Some(PageOperation {
                rotations,
                deleted_pages: vec![2],
                page_order: Some(vec![3, 2, 1]),
            }),
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Réorganisation + rotation + suppression devrait réussir");

        assert_eq!(saved.page_count, 2);

        let reloaded = Document::load(&out_s).unwrap();
        let pages = reloaded.get_pages();
        assert_eq!(pages.len(), 2);

        // Nouvelle page 1 = ancienne page 3 (avec Rotate = 90)
        let p1_id = pages[&1];
        let p1_dict = reloaded.get_object(p1_id).unwrap().as_dict().unwrap();
        assert_eq!(p1_dict.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
        let p1_text = reloaded.extract_text(&[1]).unwrap();
        assert!(p1_text.contains("PAGE_MARKER_3"));

        // Nouvelle page 2 = ancienne page 1
        let p2_text = reloaded.extract_text(&[2]).unwrap();
        assert!(p2_text.contains("PAGE_MARKER_1"));

        let _ = fs::remove_file(src);
        let _ = fs::remove_file(out);
    }

    #[test]
    fn test_encrypt_decrypt_and_optimize_roundtrip() {
        let dir = std::env::temp_dir();
        let src = dir.join("editpdf_sec_src.pdf");
        let enc = dir.join("editpdf_sec_enc.pdf");
        let dec = dir.join("editpdf_sec_dec.pdf");
        let src_s = src.to_string_lossy().to_string();
        let enc_s = enc.to_string_lossy().to_string();
        let dec_s = dec.to_string_lossy().to_string();

        create_multipage_pdf(&src_s, 2);

        // 1. Protège avec mot de passe AES-256 + optimise
        let saved = save_pdf_document(SavePdfRequest {
            source_path: src_s.clone(),
            output_path: enc_s.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: Some(PdfMetadata {
                title: "Confidentiel".to_string(),
                author: "EditPDF".to_string(),
                subject: "Sécurité".to_string(),
                keywords: "aes256".to_string(),
            }),
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: true,
            image_preset: None,
            security: Some(PdfSecurityOptions {
                mode: "protect".to_string(),
                user_password: "secret123".to_string(),
                owner_password: "admin456".to_string(),
                allow_print: true,
                allow_copy: false,
                allow_modify: false,
                allow_annotate: true,
            }),
        })
        .expect("Chiffrement AES-256 + optimisation devrait réussir");

        assert!(saved.is_encrypted);
        assert_eq!(saved.page_count, 2);

        // 2. Sans mot de passe -> PASSWORD_REQUIRED
        let err_no_pwd = load_pdf_document(&enc_s, None).unwrap_err();
        assert!(err_no_pwd.starts_with("PASSWORD_REQUIRED"));

        // 3. Mauvais mot de passe -> PASSWORD_REQUIRED
        let err_bad_pwd = load_pdf_document(&enc_s, Some("wrong")).unwrap_err();
        assert!(err_bad_pwd.starts_with("PASSWORD_REQUIRED"));

        // 4. Bon mot de passe -> OK
        let unlocked = load_pdf_document(&enc_s, Some("secret123"))
            .expect("Le bon mot de passe doit déverrouiller le PDF");
        assert!(unlocked.is_encrypted);
        assert_eq!(unlocked.page_count, 2);
        assert_eq!(unlocked.metadata.title, "Confidentiel");

        // 5. Suppression du mot de passe -> ouvrable sans mot de passe
        let unprotected = save_pdf_document(SavePdfRequest {
            source_path: enc_s.clone(),
            output_path: dec_s.clone(),
            source_password: Some("secret123".to_string()),
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: false,
            image_preset: None,
            security: Some(PdfSecurityOptions {
                mode: "remove".to_string(),
                user_password: String::new(),
                owner_password: String::new(),
                allow_print: true,
                allow_copy: true,
                allow_modify: true,
                allow_annotate: true,
            }),
        })
        .expect("La suppression de la protection devrait réussir");

        assert!(!unprotected.is_encrypted);
        let reloaded_plain = load_pdf_document(&dec_s, None)
            .expect("Le PDF déprotégé doit s'ouvrir sans mot de passe");
        assert!(!reloaded_plain.is_encrypted);

        let _ = fs::remove_file(src);
        let _ = fs::remove_file(enc);
        let _ = fs::remove_file(dec);
    }

    #[test]
    fn test_annotations_highlight_drawing_and_image() {
        let dir = std::env::temp_dir();
        let src = dir.join("editpdf_ann_src.pdf");
        let out = dir.join("editpdf_ann_out.pdf");
        let src_s = src.to_string_lossy().to_string();
        let out_s = out.to_string_lossy().to_string();

        create_sample_pdf(&src_s);

        // Mini image 2x2 pixels RGB + alpha
        let rgb = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 17, 24, 39];
        let alpha = vec![255, 200, 128, 255];

        let saved = save_pdf_document(SavePdfRequest {
            source_path: src_s.clone(),
            output_path: out_s.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![HighlightOp {
                page_number: 1,
                x: 70.0,
                y: 715.0,
                width: 110.0,
                height: 18.0,
                color_hex: "#fde047".to_string(),
                opacity: 0.38,
            }],
            drawings: vec![DrawingOp {
                page_number: 1,
                points: vec![[100.0, 500.0], [140.0, 520.0], [180.0, 490.0]],
                color_hex: "#ef4444".to_string(),
                stroke_width: 2.5,
            }],
            images: vec![ImageOp {
                page_number: 1,
                x: 200.0,
                y: 400.0,
                width: 120.0,
                height: 60.0,
                pixel_width: 2,
                pixel_height: 2,
                rgb_base64: BASE64.encode(&rgb),
                alpha_base64: Some(BASE64.encode(&alpha)),
                jpeg_base64: None,
            }],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect(
            "Sauvegarde avec annotations (surlignage + dessin + image/signature) devrait réussir",
        );

        assert_eq!(saved.page_count, 1);

        // Vérifie que le PDF rechargé contient bien ExtGState et XObject sur la page 1
        let doc = Document::load(&out_s).unwrap();
        let page_id = doc.get_pages()[&1];
        let page_dict = doc.get_object(page_id).unwrap().as_dict().unwrap();
        let res_obj = page_dict.get(b"Resources").unwrap();
        let res_dict = match res_obj {
            Object::Reference(id) => doc.get_object(*id).unwrap().as_dict().unwrap(),
            Object::Dictionary(d) => d,
            _ => panic!("Resources invalides"),
        };
        assert!(
            res_dict.has(b"ExtGState"),
            "ExtGState de surlignage manquant"
        );
        assert!(res_dict.has(b"XObject"), "XObject image/signature manquant");

        let _ = fs::remove_file(src);
        let _ = fs::remove_file(out);
    }

    #[test]
    fn test_parse_page_ranges() {
        assert_eq!(parse_page_ranges("1-3, 5", 10).unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(parse_page_ranges("8-", 10).unwrap(), vec![8, 9, 10]);
        assert_eq!(parse_page_ranges("-2;4", 10).unwrap(), vec![1, 2, 4]);
        assert_eq!(parse_page_ranges("3-1", 10).unwrap(), vec![3, 2, 1]);
        assert_eq!(parse_page_ranges("2, 2, 1-2", 10).unwrap(), vec![2, 1]);
        assert!(parse_page_ranges("", 10).is_err());
        assert!(parse_page_ranges("0", 10).is_err());
        assert!(parse_page_ranges("11", 10).is_err());
        assert!(parse_page_ranges("abc", 10).is_err());
    }

    #[test]
    fn test_merge_extract_and_split() {
        let dir = std::env::temp_dir().join("editpdf_merge_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf").to_string_lossy().to_string();
        let b = dir.join("b.pdf").to_string_lossy().to_string();
        let merged = dir.join("merged.pdf").to_string_lossy().to_string();
        let extracted = dir.join("extract.pdf").to_string_lossy().to_string();
        let split_dir = dir.join("split");
        fs::create_dir_all(&split_dir).unwrap();

        create_multipage_pdf(&a, 2); // PAGE_MARKER_1, PAGE_MARKER_2
        create_sample_pdf(&b); // "Bonjour PDF" + champ nom_client

        // 1. Fusion A (2 pages) + B (1 page avec formulaire)
        let payload = merge_pdf_documents(
            &[
                MergeSource {
                    path: a.clone(),
                    password: None,
                },
                MergeSource {
                    path: b.clone(),
                    password: None,
                },
            ],
            &merged,
        )
        .expect("La fusion devrait réussir");
        assert_eq!(payload.page_count, 3);
        assert_eq!(
            payload.form_fields.len(),
            1,
            "Le champ AcroForm de B doit être conservé"
        );

        let doc = Document::load(&merged).unwrap();
        assert!(doc.extract_text(&[1]).unwrap().contains("PAGE_MARKER_1"));
        assert!(doc.extract_text(&[2]).unwrap().contains("PAGE_MARKER_2"));
        assert!(doc.extract_text(&[3]).unwrap().contains("Bonjour PDF"));

        // 2. Extraction des pages 3 puis 1 dans un nouveau fichier
        let res = extract_pdf_pages(&merged, None, "3, 1", "single", &extracted)
            .expect("L'extraction devrait réussir");
        assert_eq!(res.page_count, 2);
        let ex = Document::load(&extracted).unwrap();
        assert!(ex.extract_text(&[1]).unwrap().contains("Bonjour PDF"));
        assert!(ex.extract_text(&[2]).unwrap().contains("PAGE_MARKER_1"));

        // 3. Découpage : un fichier par page
        let split = extract_pdf_pages(&merged, None, "1-3", "split", &split_dir.to_string_lossy())
            .expect("Le découpage devrait réussir");
        assert_eq!(split.output_paths.len(), 3);
        for (i, path) in split.output_paths.iter().enumerate() {
            let d = Document::load(path).unwrap();
            assert_eq!(
                d.get_pages().len(),
                1,
                "page {} : un seul feuillet attendu",
                i + 1
            );
        }
        assert!(split.output_paths[0].ends_with("merged_page_1.pdf"));

        // 4. Moins de deux fichiers -> erreur
        assert!(merge_pdf_documents(
            &[MergeSource {
                path: a.clone(),
                password: None
            }],
            &merged
        )
        .is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_rejects_non_pdf_target_without_deleting_existing_file() {
        let dir = std::env::temp_dir().join("editpdf_non_pdf_guard");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("valid.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        let bystander = dir.join("important.txt");
        fs::write(&bystander, b"NE PAS SUPPRIMER").unwrap();
        let bystander_s = bystander.to_string_lossy().to_string();

        let res = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: bystander_s.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        });

        assert!(res.is_err(), "Écrire hors d'un .pdf doit être refusé");
        assert!(
            bystander.exists(),
            "Le fichier non-PDF existant ne doit jamais être supprimé"
        );
        assert_eq!(fs::read(&bystander).unwrap(), b"NE PAS SUPPRIMER");

        let _ = fs::remove_dir_all(&dir);
    }

    fn bytes_contain(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn test_edit_text_removes_original_from_content_stream() {
        let dir = std::env::temp_dir().join("editpdf_leak_text_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("src.pdf").to_string_lossy().to_string();
        let out1 = dir.join("out1.pdf").to_string_lossy().to_string();
        let out2 = dir.join("out2.pdf").to_string_lossy().to_string();
        let out3 = dir.join("out3.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        // 1. Remplacement de "Bonjour PDF" (à 72, 720) par "Nouveau Texte"
        let saved1 = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out1.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 72.0,
                y: 720.0,
                box_x: 72.0,
                box_y: 716.0,
                box_width: 90.0,
                box_height: 16.0,
                new_text: "Nouveau Texte".to_string(),
                font_size: 14.0,
                font_family: "Helvetica".to_string(),
                angle_deg: 0.0,
                color_hex: "#111827".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: false,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Remplacement texte devrait réussir");

        assert!(
            saved1.warnings.is_empty(),
            "Aucun repli ne doit être déclenché"
        );
        let doc1 = Document::load(&out1).unwrap();
        let text1 = doc1.extract_text(&[1]).unwrap();
        assert!(
            !text1.contains("Bonjour PDF"),
            "L'ancien texte ne doit plus être extrait"
        );
        assert!(
            text1.contains("Nouveau Texte"),
            "Le nouveau texte doit être présent"
        );
        let raw1 = fs::read(&out1).unwrap();
        assert!(
            !bytes_contain(&raw1, b"Bonjour PDF"),
            "L'ancien texte ne doit plus apparaître dans les octets du fichier"
        );

        // 2. Suppression totale du texte (new_text vide)
        let saved2 = save_pdf_document(SavePdfRequest {
            source_path: out1.clone(),
            output_path: out2.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 72.0,
                y: 720.0,
                box_x: 72.0,
                box_y: 716.0,
                box_width: 100.0,
                box_height: 16.0,
                new_text: String::new(),
                font_size: 14.0,
                font_family: "Helvetica".to_string(),
                angle_deg: 0.0,
                color_hex: "#111827".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: false,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Suppression texte devrait réussir");

        assert!(saved2.warnings.is_empty());
        let raw2 = fs::read(&out2).unwrap();
        assert!(!bytes_contain(&raw2, b"Nouveau Texte"));

        // 3. Repli avec avertissement si aucun opérateur texte ne correspond à la zone
        let saved3 = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out3.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 400.0,
                y: 100.0,
                box_x: 400.0,
                box_y: 96.0,
                box_width: 50.0,
                box_height: 14.0,
                new_text: "Repli".to_string(),
                font_size: 12.0,
                font_family: "Helvetica".to_string(),
                angle_deg: 0.0,
                color_hex: "#111827".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: false,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Repli devrait réussir avec avertissement");

        assert_eq!(
            saved3.warnings.len(),
            1,
            "Un avertissement de repli doit être renvoyé"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_delete_page_purges_deleted_content_from_file_bytes() {
        let dir = std::env::temp_dir().join("editpdf_leak_page_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("multi.pdf").to_string_lossy().to_string();
        let out = dir.join("after_delete.pdf").to_string_lossy().to_string();
        create_multipage_pdf(&src, 3);

        // Suppression de la page 2 avec optimize=false et compress=false
        let saved = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: Some(PageOperation {
                rotations: HashMap::new(),
                deleted_pages: vec![2],
                page_order: None,
            }),
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Suppression de page devrait réussir");

        assert_eq!(saved.page_count, 2);
        let raw = fs::read(&out).unwrap();
        assert!(
            !bytes_contain(&raw, b"PAGE_MARKER_2"),
            "Le contenu de la page supprimée doit être totalement purgé des octets du fichier"
        );
        assert!(bytes_contain(&raw, b"PAGE_MARKER_1"));
        assert!(bytes_contain(&raw, b"PAGE_MARKER_3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_clear_metadata_removes_info_and_xmp() {
        let dir = std::env::temp_dir().join("editpdf_leak_meta_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("with_meta.pdf").to_string_lossy().to_string();
        let out = dir.join("clean_meta.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        // Injecte /Info complet (Creator, CreationDate, Producer) + flux XMP /Metadata
        let mut doc = Document::load(&src).unwrap();
        let mut info = Dictionary::new();
        info.set(
            "Title",
            Object::String(b"Secret Title".to_vec(), StringFormat::Literal),
        );
        info.set(
            "Creator",
            Object::String(b"SecretTool".to_vec(), StringFormat::Literal),
        );
        info.set(
            "CreationDate",
            Object::String(b"D:20261212000000Z".to_vec(), StringFormat::Literal),
        );
        let info_id = doc.add_object(Object::Dictionary(info));
        doc.trailer.set("Info", Object::Reference(info_id));

        let mut xmp_dict = Dictionary::new();
        xmp_dict.set("Type", Object::Name(b"Metadata".to_vec()));
        xmp_dict.set("Subtype", Object::Name(b"XML".to_vec()));
        let xmp_stream = Stream::new(
            xmp_dict,
            b"<?xpacket begin=''?><x:xmpmeta>XMP_SECRET_DATA</x:xmpmeta><?xpacket end='w'?>"
                .to_vec(),
        );
        let xmp_id = doc.add_object(Object::Stream(xmp_stream));
        let cat_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        doc.get_object_mut(cat_id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("Metadata", Object::Reference(xmp_id));
        doc.save(&src).unwrap();

        save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: true,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Nettoyage complet des métadonnées devrait réussir");

        let cleaned = Document::load(&out).unwrap();
        assert!(
            cleaned.trailer.get(b"Info").is_err(),
            "/Info doit être supprimé du trailer"
        );
        assert!(
            cleaned.catalog().unwrap().get(b"Metadata").is_err(),
            "/Metadata (XMP) doit être supprimé du catalogue"
        );
        let raw = fs::read(&out).unwrap();
        assert!(!bytes_contain(&raw, b"Secret Title"));
        assert!(!bytes_contain(&raw, b"SecretTool"));
        assert!(!bytes_contain(&raw, b"XMP_SECRET_DATA"));
        assert!(!bytes_contain(&raw, b"EditPDF"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_keep_mode_preserves_owner_only_encryption_and_permissions() {
        let dir = std::env::temp_dir().join("editpdf_keep_owner_enc_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("plain.pdf").to_string_lossy().to_string();
        let owner_enc = dir.join("owner_only.pdf").to_string_lossy().to_string();
        let resaved = dir.join("resaved.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        // 1. Crée un PDF protégé par mot de passe propriétaire seul (user_password = "")
        let p1 = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: owner_enc.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: false,
            image_preset: None,
            security: Some(PdfSecurityOptions {
                mode: "protect".to_string(),
                user_password: String::new(),
                owner_password: "owner-strong-password-2026".to_string(),
                allow_print: true,
                allow_copy: false,
                allow_modify: false,
                allow_annotate: true,
            }),
        })
        .expect("Création PDF protégé propriétaire seul");

        assert!(p1.is_encrypted);
        assert!(p1.permissions.allow_print);
        assert!(!p1.permissions.allow_copy);
        assert!(!p1.permissions.allow_modify);
        assert!(p1.permissions.allow_annotate);

        // 2. Enregistre en mode "keep" avec source_password = None (ouvert sans mot de passe)
        let p2 = save_pdf_document(SavePdfRequest {
            source_path: owner_enc.clone(),
            output_path: resaved.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: true,
            optimize: false,
            image_preset: None,
            security: Some(PdfSecurityOptions {
                mode: "keep".to_string(),
                user_password: String::new(),
                owner_password: String::new(),
                allow_print: true,
                allow_copy: true,
                allow_modify: true,
                allow_annotate: true,
            }),
        })
        .expect("Réenregistrement en mode keep");

        assert!(
            p2.is_encrypted,
            "La protection ne doit pas être perdue en mode Conserver"
        );
        assert!(p2.permissions.allow_print);
        assert!(
            !p2.permissions.allow_copy,
            "La restriction de copie doit être conservée"
        );
        assert!(
            !p2.permissions.allow_modify,
            "La restriction de modification doit être conservée"
        );
        assert!(p2.permissions.allow_annotate);
        assert!(
            !p2.warnings.is_empty(),
            "Un avertissement doit signaler le nouveau mot de passe propriétaire"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_creates_backup_and_preserves_original_when_target_locked() {
        let dir = std::env::temp_dir().join("editpdf_backup_lock_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target = dir.join("contrat.pdf");
        let target_s = target.to_string_lossy().to_string();
        create_sample_pdf(&target_s);
        let original_bytes = fs::read(&target).unwrap();

        // 1. Sauvegarde sur place avec create_backup = true -> crée contrat.bak.pdf
        save_pdf_document(SavePdfRequest {
            source_path: target_s.clone(),
            output_path: target_s.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: Some(PdfMetadata {
                title: "Modifié".to_string(),
                author: String::new(),
                subject: String::new(),
                keywords: String::new(),
            }),
            clear_metadata: false,
            sanitize_document: false,
            create_backup: true,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Sauvegarde avec backup");

        let bak = dir.join("contrat.bak.pdf");
        assert!(
            bak.exists(),
            "contrat.bak.pdf doit être créé au premier enregistrement sur place"
        );
        assert_eq!(fs::read(&bak).unwrap(), original_bytes);

        // 2. Verrouille la cible en accès exclusif sur Windows -> erreur renvoyée, cible intacte
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let bytes_before_lock = fs::read(&target).unwrap();
            let _lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&target)
                .expect("Verrouillage exclusif du fichier cible");

            let err = save_pdf_document(SavePdfRequest {
                source_path: bak.to_string_lossy().to_string(),
                output_path: target_s.clone(),
                source_password: None,
                text_edits: vec![],
                highlights: vec![],
                drawings: vec![],
                images: vec![],
                redactions: vec![],
                form_updates: vec![],
                page_ops: None,
                metadata: None,
                clear_metadata: false,
                sanitize_document: false,
                create_backup: false,
                compress: false,
                optimize: false,
                image_preset: None,
                security: None,
            });
            assert!(
                err.is_err(),
                "L'écriture sur un fichier verrouillé doit échouer"
            );
            drop(_lock);

            assert!(
                target.exists(),
                "Le fichier cible verrouillé doit toujours exister"
            );
            assert_eq!(fs::read(&target).unwrap(), bytes_before_lock);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_unicode_pdf_strings_roundtrip() {
        let dir = std::env::temp_dir().join("editpdf_unicode_str_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("uni_src.pdf").to_string_lossy().to_string();
        let out1 = dir.join("uni_out1.pdf").to_string_lossy().to_string();
        let out2 = dir.join("uni_out2.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        let unicode_str = "日本語 Łódź €";

        // 1. Injecte un titre UTF-8 BOM (PDF 2.0) + Producer d'origine
        let mut doc = Document::load(&src).unwrap();
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(unicode_str.as_bytes());
        let mut info = Dictionary::new();
        info.set("Title", Object::String(utf8_bom, StringFormat::Literal));
        info.set(
            "Producer",
            Object::String(b"OriginalProducer".to_vec(), StringFormat::Literal),
        );
        let info_id = doc.add_object(Object::Dictionary(info));
        doc.trailer.set("Info", Object::Reference(info_id));
        doc.save(&src).unwrap();

        let loaded = load_pdf_document(&src, None).unwrap();
        assert_eq!(loaded.metadata.title, unicode_str);

        // 2. Sauvegarde SANS modifier les métadonnées (metadata: None) -> titre et Producer intacts
        let s1 = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out1.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .unwrap();
        assert_eq!(s1.metadata.title, unicode_str);
        let raw1 = fs::read(&out1).unwrap();
        assert!(bytes_contain(&raw1, b"OriginalProducer"));

        // 3. Sauvegarde AVEC modification Unicode du titre et du champ formulaire
        let s2 = save_pdf_document(SavePdfRequest {
            source_path: out1.clone(),
            output_path: out2.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![FormFieldUpdate {
                widget_obj_id: Some(loaded.form_fields[0].widget_obj_id),
                name: "nom_client".to_string(),
                field_type: "text".to_string(),
                value: unicode_str.to_string(),
                checked: false,
                on_state: "Yes".to_string(),
            }],
            page_ops: None,
            metadata: Some(PdfMetadata {
                title: unicode_str.to_string(),
                author: "Αθήνα".to_string(),
                subject: "Łódź".to_string(),
                keywords: "€".to_string(),
            }),
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .unwrap();
        assert_eq!(s2.metadata.title, unicode_str);
        assert_eq!(s2.metadata.author, "Αθήνα");
        assert_eq!(s2.form_fields[0].value, unicode_str);

        // 4. Vérifie PDFDocEncoding complet (0x95 = Ł, 0xA0 = €)
        assert_eq!(decode_pdf_string(&[0x95, 0xA0]), "Ł€");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_acroform_radios_duplicate_text_and_option_pairs() {
        let dir = std::env::temp_dir().join("editpdf_acroform_adv_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("forms.pdf").to_string_lossy().to_string();
        let out = dir.join("forms_out.pdf").to_string_lossy().to_string();

        // Construit un PDF avec : groupe de 3 radios, champ texte dupliqué (2 widgets),
        // liste déroulante [export, label], et une annotation commentaire portant le même /T.
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let page1_id = doc.new_object_id();
        let radio_parent_id = doc.new_object_id();
        let text_parent_id = doc.new_object_id();

        let make_radio_widget = |doc: &mut Document, state_name: &[u8], x: f64| -> ObjectId {
            let mut n_dict = Dictionary::new();
            n_dict.set(state_name.to_vec(), Object::Dictionary(Dictionary::new()));
            n_dict.set("Off", Object::Dictionary(Dictionary::new()));
            let mut ap = Dictionary::new();
            ap.set("N", Object::Dictionary(n_dict));
            let mut w = Dictionary::new();
            w.set("Type", Object::Name(b"Annot".to_vec()));
            w.set("Subtype", Object::Name(b"Widget".to_vec()));
            w.set("Parent", Object::Reference(radio_parent_id));
            w.set("AP", Object::Dictionary(ap));
            w.set("AS", Object::Name(b"Off".to_vec()));
            w.set(
                "Rect",
                Object::Array(vec![
                    Object::Real(x),
                    Object::Real(700.0),
                    Object::Real(x + 15.0),
                    Object::Real(715.0),
                ]),
            );
            doc.add_object(Object::Dictionary(w))
        };

        let r1 = make_radio_widget(&mut doc, b"Rouge", 50.0);
        let r2 = make_radio_widget(&mut doc, b"Vert", 80.0);
        let r3 = make_radio_widget(&mut doc, b"Bleu", 110.0);

        let mut radio_parent = Dictionary::new();
        radio_parent.set("FT", Object::Name(b"Btn".to_vec()));
        radio_parent.set("Ff", Object::Integer(1 << 15)); // Radio flag
        radio_parent.set(
            "T",
            Object::String(b"couleur".to_vec(), StringFormat::Literal),
        );
        radio_parent.set(
            "Kids",
            Object::Array(vec![
                Object::Reference(r1),
                Object::Reference(r2),
                Object::Reference(r3),
            ]),
        );
        doc.objects
            .insert(radio_parent_id, Object::Dictionary(radio_parent));

        // Champ texte dupliqué sur 2 widgets
        let make_text_widget = |doc: &mut Document, y: f64| -> ObjectId {
            let mut w = Dictionary::new();
            w.set("Type", Object::Name(b"Annot".to_vec()));
            w.set("Subtype", Object::Name(b"Widget".to_vec()));
            w.set("Parent", Object::Reference(text_parent_id));
            w.set(
                "Rect",
                Object::Array(vec![
                    Object::Real(50.0),
                    Object::Real(y),
                    Object::Real(200.0),
                    Object::Real(y + 20.0),
                ]),
            );
            doc.add_object(Object::Dictionary(w))
        };
        let tw1 = make_text_widget(&mut doc, 640.0);
        let tw2 = make_text_widget(&mut doc, 600.0);
        let mut text_parent = Dictionary::new();
        text_parent.set("FT", Object::Name(b"Tx".to_vec()));
        text_parent.set(
            "T",
            Object::String(b"ref_dossier".to_vec(), StringFormat::Literal),
        );
        text_parent.set("V", Object::String(b"OLD".to_vec(), StringFormat::Literal));
        text_parent.set(
            "Kids",
            Object::Array(vec![Object::Reference(tw1), Object::Reference(tw2)]),
        );
        doc.objects
            .insert(text_parent_id, Object::Dictionary(text_parent));

        // Liste déroulante avec paires [export, affichage]
        let mut choice = Dictionary::new();
        choice.set("Type", Object::Name(b"Annot".to_vec()));
        choice.set("Subtype", Object::Name(b"Widget".to_vec()));
        choice.set("FT", Object::Name(b"Ch".to_vec()));
        choice.set("T", Object::String(b"pays".to_vec(), StringFormat::Literal));
        choice.set(
            "Opt",
            Object::Array(vec![
                Object::Array(vec![
                    Object::String(b"FR".to_vec(), StringFormat::Literal),
                    Object::String(b"France".to_vec(), StringFormat::Literal),
                ]),
                Object::Array(vec![
                    Object::String(b"DE".to_vec(), StringFormat::Literal),
                    Object::String(b"Allemagne".to_vec(), StringFormat::Literal),
                ]),
            ]),
        );
        choice.set(
            "Rect",
            Object::Array(vec![
                Object::Real(50.0),
                Object::Real(550.0),
                Object::Real(200.0),
                Object::Real(570.0),
            ]),
        );
        let choice_id = doc.add_object(Object::Dictionary(choice));

        // Annotation commentaire portant /T = "couleur" (ne doit JAMAIS être modifiée)
        let mut comment = Dictionary::new();
        comment.set("Type", Object::Name(b"Annot".to_vec()));
        comment.set("Subtype", Object::Name(b"Text".to_vec()));
        comment.set(
            "T",
            Object::String(b"couleur".to_vec(), StringFormat::Literal),
        );
        comment.set(
            "Contents",
            Object::String(b"Note intacte".to_vec(), StringFormat::Literal),
        );
        let comment_id = doc.add_object(Object::Dictionary(comment));

        let mut page1 = Dictionary::new();
        page1.set("Type", Object::Name(b"Page".to_vec()));
        page1.set("Parent", Object::Reference(pages_id));
        page1.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ]),
        );
        page1.set(
            "Annots",
            Object::Array(vec![
                Object::Reference(r1),
                Object::Reference(r2),
                Object::Reference(r3),
                Object::Reference(tw1),
                Object::Reference(tw2),
                Object::Reference(choice_id),
                Object::Reference(comment_id),
            ]),
        );
        doc.objects.insert(page1_id, Object::Dictionary(page1));

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page1_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut acro = Dictionary::new();
        acro.set(
            "Fields",
            Object::Array(vec![
                Object::Reference(radio_parent_id),
                Object::Reference(text_parent_id),
                Object::Reference(choice_id),
            ]),
        );
        let acro_id = doc.add_object(Object::Dictionary(acro));

        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_id));
        cat.set("AcroForm", Object::Reference(acro_id));
        let cat_id = doc.add_object(Object::Dictionary(cat));
        doc.trailer.set("Root", Object::Reference(cat_id));
        doc.save(&src).unwrap();

        // Vérifie l'extraction des paires [export, label]
        let loaded = load_pdf_document(&src, None).unwrap();
        let pays_field = loaded
            .form_fields
            .iter()
            .find(|f| f.name == "pays")
            .unwrap();
        assert_eq!(pays_field.options.len(), 2);
        assert_eq!(pays_field.options[0].value, "FR");
        assert_eq!(pays_field.options[0].label, "France");

        // Enregistre : radio "Vert" sélectionné, champ texte dupliqué mis à jour, liste = "FR"
        let saved = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![
                FormFieldUpdate {
                    widget_obj_id: Some(r2),
                    name: "couleur".to_string(),
                    field_type: "radio".to_string(),
                    value: "Vert".to_string(),
                    checked: true,
                    on_state: "Vert".to_string(),
                },
                FormFieldUpdate {
                    widget_obj_id: Some(tw1),
                    name: "ref_dossier".to_string(),
                    field_type: "text".to_string(),
                    value: "DOS-2026".to_string(),
                    checked: false,
                    on_state: "Yes".to_string(),
                },
                FormFieldUpdate {
                    widget_obj_id: Some(choice_id),
                    name: "pays".to_string(),
                    field_type: "choice".to_string(),
                    value: "FR".to_string(),
                    checked: false,
                    on_state: "Yes".to_string(),
                },
            ],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Sauvegarde formulaires avancés");

        // Vérifie les 3 radios : seul "Vert" est coché
        let radios: Vec<&FormFieldInfo> = saved
            .form_fields
            .iter()
            .filter(|f| f.name == "couleur")
            .collect();
        assert_eq!(radios.len(), 3);
        assert!(!radios[0].checked);
        assert!(radios[1].checked);
        assert!(!radios[2].checked);

        // Vérifie les 2 widgets du champ texte dupliqué
        let texts: Vec<&FormFieldInfo> = saved
            .form_fields
            .iter()
            .filter(|f| f.name == "ref_dossier")
            .collect();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].value, "DOS-2026");
        assert_eq!(texts[1].value, "DOS-2026");

        // Vérifie la valeur d'export "FR" (et non "France")
        let pays_after = saved.form_fields.iter().find(|f| f.name == "pays").unwrap();
        assert_eq!(pays_after.value, "FR");

        // Vérifie que l'annotation de commentaire n'a pas reçu /V ni /AS
        let reloaded = Document::load(&out).unwrap();
        let cdict = reloaded.get_object(comment_id).unwrap().as_dict().unwrap();
        assert!(
            cdict.get(b"V").is_err(),
            "L'annotation commentaire ne doit pas être touchée"
        );
        assert!(cdict.get(b"AS").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_robustness_hostile_inputs_and_jpeg_dct() {
        let dir = std::env::temp_dir().join("editpdf_robust_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 1. parse_hex_color avec UTF-8 multi-octets de 6 octets ne doit jamais paniquer
        assert_eq!(parse_hex_color("ééé"), (0.0, 0.0, 0.0));
        assert!(!is_valid_hex_color("ééé"));

        // 2. PDF tronqué / malformé -> Err propre sans panique
        let bad = dir.join("truncated.pdf");
        fs::write(&bad, b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog").unwrap();
        assert!(open_document_session(&bad.to_string_lossy(), None).is_err());

        // 3. Taille de police hors bornes -> refusé par validate_save_request
        let src = dir.join("ok.pdf").to_string_lossy().to_string();
        let out = dir.join("out.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);
        let bad_font = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 10.0,
                y: 10.0,
                box_x: 10.0,
                box_y: 10.0,
                box_width: 20.0,
                box_height: 12.0,
                new_text: "X".to_string(),
                font_size: 9999.0,
                font_family: "Helvetica".to_string(),
                angle_deg: 0.0,
                color_hex: "#000000".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: true,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        });
        assert!(bad_font.is_err());

        // 4. Image JPEG incorporée en /DCTDecode + déduplication de 2 poses identiques
        let fake_jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD9];
        let jpeg_b64 = BASE64.encode(&fake_jpeg);
        save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![
                ImageOp {
                    page_number: 1,
                    x: 50.0,
                    y: 50.0,
                    width: 100.0,
                    height: 80.0,
                    pixel_width: 100,
                    pixel_height: 80,
                    rgb_base64: String::new(),
                    alpha_base64: None,
                    jpeg_base64: Some(jpeg_b64.clone()),
                },
                ImageOp {
                    page_number: 1,
                    x: 200.0,
                    y: 50.0,
                    width: 100.0,
                    height: 80.0,
                    pixel_width: 100,
                    pixel_height: 80,
                    rgb_base64: String::new(),
                    alpha_base64: None,
                    jpeg_base64: Some(jpeg_b64),
                },
            ],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("JPEG /DCTDecode doit réussir");

        let reloaded = Document::load(&out).unwrap();
        let dct_count = reloaded
            .objects
            .values()
            .filter(|o| match o {
                Object::Stream(s) => {
                    s.dict.get(b"Filter").and_then(|f| f.as_name()).ok()
                        == Some(b"DCTDecode".as_slice())
                }
                _ => false,
            })
            .count();
        assert_eq!(
            dct_count, 1,
            "Les deux poses de la même image JPEG doivent partager 1 seul XObject /DCTDecode"
        );

        // 5. Fusion de deux PDF contenant chacun un champ `nom_client` -> renommage en `nom_client#2`
        let src2 = dir.join("ok2.pdf").to_string_lossy().to_string();
        let merged = dir
            .join("merged_conflict.pdf")
            .to_string_lossy()
            .to_string();
        create_sample_pdf(&src2);
        let merged_res = merge_pdf_documents(
            &[
                MergeSource {
                    path: src.clone(),
                    password: None,
                },
                MergeSource {
                    path: src2,
                    password: None,
                },
            ],
            &merged,
        )
        .expect("Fusion avec champs en conflit");
        let names: Vec<&str> = merged_res
            .form_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert!(names.contains(&"nom_client"));
        assert!(names.contains(&"nom_client#2"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_redaction_and_sanitize_document() {
        let dir = std::env::temp_dir().join("editpdf_redact_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("sensitive.pdf").to_string_lossy().to_string();
        let out = dir.join("redacted.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        // Ajoute /OpenAction JavaScript et /Outlines pour tester sanitize_document
        let mut doc = Document::load(&src).unwrap();
        let cat_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let mut js_action = Dictionary::new();
        js_action.set("S", Object::Name(b"JavaScript".to_vec()));
        js_action.set(
            "JS",
            Object::String(b"app.alert(1)".to_vec(), StringFormat::Literal),
        );
        let js_id = doc.add_object(Object::Dictionary(js_action));
        let out_id = doc.add_object(Object::Dictionary(Dictionary::new()));
        if let Ok(Object::Dictionary(cat)) = doc.get_object_mut(cat_id) {
            cat.set("OpenAction", Object::Reference(js_id));
            cat.set("Outlines", Object::Reference(out_id));
        }
        doc.save(&src).unwrap();

        // Caviarde "Bonjour PDF" (72, 720) + champ nom_client (72..250, 650..672) + sanitize
        let saved = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![
                RedactionOp {
                    page_number: 1,
                    x: 68.0,
                    y: 714.0,
                    width: 110.0,
                    height: 20.0,
                    fill_color_hex: "#000000".to_string(),
                    expected_removed_texts: vec!["Bonjour PDF".to_string()],
                },
                RedactionOp {
                    page_number: 1,
                    x: 70.0,
                    y: 648.0,
                    width: 190.0,
                    height: 28.0,
                    fill_color_hex: "#000000".to_string(),
                    expected_removed_texts: vec![],
                },
            ],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: true,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Caviardage + nettoyage profond devrait réussir");

        assert!(
            saved.form_fields.is_empty(),
            "Le champ formulaire caviardé doit être supprimé"
        );
        let reloaded = Document::load(&out).unwrap();
        let extracted = reloaded.extract_text(&[1]).unwrap_or_default();
        assert!(
            !extracted.contains("Bonjour PDF"),
            "Le texte caviardé doit être introuvable"
        );
        let raw = fs::read(&out).unwrap();
        assert!(!bytes_contain(&raw, b"Bonjour PDF"));
        assert!(!bytes_contain(&raw, b"app.alert"));
        let cat = reloaded.catalog().unwrap();
        assert!(cat.get(b"OpenAction").is_err());
        assert!(cat.get(b"Outlines").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_standard_fonts_and_rotated_text() {
        let dir = std::env::temp_dir().join("editpdf_fonts_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("base.pdf").to_string_lossy().to_string();
        let out = dir.join("styled.pdf").to_string_lossy().to_string();
        create_sample_pdf(&src);

        let saved = save_pdf_document(SavePdfRequest {
            source_path: src.clone(),
            output_path: out.clone(),
            source_password: None,
            text_edits: vec![TextEditOp {
                page_number: 1,
                x: 150.0,
                y: 400.0,
                box_x: 150.0,
                box_y: 400.0,
                box_width: 0.0,
                box_height: 0.0,
                new_text: "Texte incliné 日本".to_string(),
                font_size: 16.0,
                font_family: "Times-BoldItalic".to_string(),
                angle_deg: 45.0,
                color_hex: "#1d4ed8".to_string(),
                bg_color_hex: "#ffffff".to_string(),
                is_new_text: true,
            }],
            highlights: vec![],
            drawings: vec![],
            images: vec![],
            redactions: vec![],
            form_updates: vec![],
            page_ops: None,
            metadata: None,
            clear_metadata: false,
            sanitize_document: false,
            create_backup: false,
            compress: false,
            optimize: false,
            image_preset: None,
            security: None,
        })
        .expect("Écriture avec police standard + rotation");

        assert!(
            saved.warnings.iter().any(|w| w.contains("Windows-1252")),
            "Les caractères hors WinAnsi doivent déclencher un avertissement visible"
        );
        let raw = fs::read(&out).unwrap();
        assert!(bytes_contain(&raw, b"Times-BoldItalic"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_advanced_page_tools_blank_duplicate_crop_decorate() {
        let dir = std::env::temp_dir().join("editpdf_pagetools_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("base.pdf").to_string_lossy().to_string();
        create_multipage_pdf(&src, 2);

        let (session, _) = open_document_session(&src, None).unwrap();
        // 1. Insérer une page blanche après page 1 -> 3 pages
        let (session, sum1) = apply_page_tool_to_session(
            &session,
            PageToolAction::InsertBlank { after_page: 1 },
            "base.pdf".to_string(),
        )
        .unwrap();
        assert_eq!(sum1.page_count, 3);

        // 2. Dupliquer la page 1 -> 4 pages
        let (session, sum2) = apply_page_tool_to_session(
            &session,
            PageToolAction::Duplicate { page_number: 1 },
            "base.pdf".to_string(),
        )
        .unwrap();
        assert_eq!(sum2.page_count, 4);

        // 3. Recadrage /CropBox sur page 1
        let (session, _) = apply_page_tool_to_session(
            &session,
            PageToolAction::CropOrResize {
                ranges: "1".to_string(),
                margin_left: 20.0,
                margin_bottom: 20.0,
                margin_right: 20.0,
                margin_top: 20.0,
                resize_preset: String::new(),
            },
            "base.pdf".to_string(),
        )
        .unwrap();
        let p1 = session.doc.get_pages()[&1];
        assert!(session
            .doc
            .get_object(p1)
            .unwrap()
            .as_dict()
            .unwrap()
            .has(b"CropBox"));

        // 4. Numérotation + filigrane
        let (session, _) = apply_page_tool_to_session(
            &session,
            PageToolAction::DecoratePages {
                ranges: "1-4".to_string(),
                header: "Confidentiel".to_string(),
                footer: "EditPDF".to_string(),
                watermark: "BROUILLON".to_string(),
                page_numbers: true,
            },
            "base.pdf".to_string(),
        )
        .unwrap();
        let txt = session.doc.extract_text(&[1]).unwrap_or_default();
        assert!(txt.contains("BROUILLON") || bytes_contain(&session.display_bytes, b"BROUILLON"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_image_downsampling_and_deduplication() {
        let mut doc = Document::with_version("1.5");
        let w = 1200u32;
        let h = 900u32;
        // Image RGB dégradée non triviale
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push(((x * 255) / w) as u8);
                rgb.push(((y * 255) / h) as u8);
                rgb.push((((x + y) * 127) / (w + h)) as u8);
            }
        }
        let mk_img = |d: &mut Document, data: Vec<u8>| {
            let mut dict = Dictionary::new();
            dict.set("Type", Object::Name(b"XObject".to_vec()));
            dict.set("Subtype", Object::Name(b"Image".to_vec()));
            dict.set("Width", Object::Integer(w as i64));
            dict.set("Height", Object::Integer(h as i64));
            dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
            dict.set("BitsPerComponent", Object::Integer(8));
            d.add_object(Stream::new(dict, data))
        };
        let img1 = mk_img(&mut doc, rgb.clone());
        let img2 = mk_img(&mut doc, rgb);

        let mut xobjs = Dictionary::new();
        xobjs.set("Im1", Object::Reference(img1));
        xobjs.set("Im2", Object::Reference(img2));
        let mut res = Dictionary::new();
        res.set("XObject", Object::Dictionary(xobjs));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Resources", Object::Dictionary(res));
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", Object::Integer(1));
        let pages_id = doc.add_object(Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cat_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cat_id));

        // 1. Déduplication retire le doublon img2
        let deduped = deduplicate_image_xobjects(&mut doc);
        assert_eq!(deduped, 1);

        // 2. Préréglage "screen" (800 px max, JPEG) réduit fortement la taille
        let reencoded = optimize_embedded_images(&mut doc, "screen");
        assert_eq!(reencoded, 1);
        let s = doc.get_object(img1).unwrap().as_stream().unwrap();
        assert!(s.dict.get(b"Width").unwrap().as_i64().unwrap() <= 800);
        assert_eq!(
            s.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert!(
            s.content.len() < 100_000,
            "L'image 1200x900 RGB doit être fortement compressée en JPEG"
        );
    }
}
