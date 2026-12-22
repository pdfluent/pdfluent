// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

use base64::{engine::general_purpose, Engine as _};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::ImageFormat;
use lopdf::dictionary;
use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat};
use pdf_annot::builder::{add_annotation_to_page, AnnotRect, AnnotationBuilder};
use pdf_annot::{
    Annotation as PdfAnnotation, AnnotationType as PdfAnnotationType, Color as AnnotColor,
};
use pdf_compliance::{ComplianceReport, PdfALevel, Severity};
use pdf_engine::{PdfDocument, RenderOptions, ThumbnailOptions};
use crate::open_error::{
    classify_engine_error, classify_lopdf_error, read_within_limits, OpenError, OpenErrorCode, OpenLimits,
};

// Re-export the SDK's canonical TextSpanInfo so the rest of the backend (and
// lib.rs's `use crate::pdf_engine::TextSpanInfo`) consumes the SDK's SSOT
// instead of a locally duplicated struct. The `serde` feature must be enabled
// on the `pdf-engine` crate for Tauri serialisation to work.
pub use pdf_engine::TextSpanInfo;

// Re-export the SDK document type so lib.rs (where `pdf_engine` names this
// module, shadowing the SDK crate) can reference render snapshots.
pub use pdf_engine::PdfDocument as SdkDocument;
use pdf_extract::ImageFilter;
use pdf_forms::{
    apply_choice_multi, apply_field_value, build_form_model, parse_acroform, FormAccess,
    WriteValue,
};
use pdf_manip::encrypt::{self, EncryptConfig, EncryptionAlgorithm, Permissions};
use pdf_manip::optimize::OptimizeConfig;
use pdf_manip::pages;
use pdf_manip::watermark::{self, PageSelection, TextWatermark};
use pdf_redact::{RedactionArea, Redactor};
use pdf_sign::signer::Pkcs12Signer;
use pdf_sign::ValidationStatus;
use pdf_sign::{sign_pdf, validate_signatures, SignOptions};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Serialize, Clone)]
pub struct DocumentInfo {
    pub page_count: u32,
    pub pages: Vec<PageInfo>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub form_type: String,
    pub xfa_detected: bool,
    pub xfa_notice: Option<String>,
    pub active_content: ActiveContentInfo,
    pub access: DocumentAccess,
    /// The open-document session this describes (J-90). Set by the commands
    /// that open or switch to a document; `OpenDocument` does not know it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

/// See `OpenDocument::password_removal`. Serialised as kebab-case for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PasswordRemoval {
    NotProtected,
    NeedsOwnerPassword,
    Ready,
}

/// What an encrypted document lets this session do (J-18).
///
/// A PDF can be protected two ways: a user password, without which it does not
/// open at all, and an owner password, which guards the permission flags. A
/// file with only an owner password opens without asking, and then its flags
/// apply unless the session proved it knows the owner password. When they
/// forbid changes the document is read-only: it can be read and, if allowed,
/// printed, but `save_to` refuses with [`DOCUMENT_READ_ONLY`].
#[derive(Debug, Serialize, Clone)]
pub struct DocumentAccess {
    pub encrypted: bool,
    /// Opened with the owner password (or not encrypted): no restrictions.
    pub owner: bool,
    pub can_print: bool,
    pub can_modify: bool,
    pub can_copy: bool,
    pub can_annotate: bool,
    pub can_fill_forms: bool,
    pub can_assemble: bool,
    pub read_only: bool,
}

impl DocumentAccess {
    pub fn unrestricted() -> Self {
        Self {
            encrypted: false,
            owner: true,
            can_print: true,
            can_modify: true,
            can_copy: true,
            can_annotate: true,
            can_fill_forms: true,
            can_assemble: true,
            read_only: false,
        }
    }
}

#[derive(Debug, Serialize, Clone, Default)]
pub struct ActiveContentInfo {
    pub has_active_content: bool,
    pub has_javascript: bool,
    pub has_open_action: bool,
    pub has_additional_actions: bool,
    pub has_launch_actions: bool,
    pub has_submit_form: bool,
    pub has_uri_actions: bool,
    pub has_xfa: bool,
    pub flags: Vec<String>,
}

impl ActiveContentInfo {
    fn mark(&mut self, flag: &str) {
        self.has_active_content = true;
        if !self.flags.iter().any(|existing| existing == flag) {
            self.flags.push(flag.to_string());
        }
    }
}

#[derive(Debug, Serialize, Clone)]
pub struct PageInfo {
    pub index: u32,
    /// MediaBox width in points.
    pub width_pt: f64,
    /// MediaBox height in points.
    pub height_pt: f64,
    /// The part of user space the renderer draws, `[x0, y0, x1, y1]`: the
    /// CropBox as `pdf-syntax` sizes the canvas (`Page::base_dimensions`).
    /// Overlays map user space through this box, not the MediaBox (S14).
    pub view_box: [f64; 4],
    /// The page's /Rotate, clockwise: 0, 90, 180 or 270.
    pub rotation: u32,
}

/// The visible box of a page as the renderer draws it. Mirrors
/// `pdf_syntax::page::Page::base_dimensions` and `initial_transform`: the
/// canvas origin is the raw CropBox's lower-left corner, and its size is the
/// CropBox clipped to the MediaBox when the CropBox starts inside it, the raw
/// CropBox otherwise, and US Letter when that is empty.
pub fn page_view_box(geom: &pdf_engine::PageGeometry) -> [f64; 4] {
    let (m, c) = (geom.media_box, geom.crop_box);
    let (cx0, cy0) = (c.x0.min(c.x1), c.y0.min(c.y1));
    let (cx1, cy1) = (c.x0.max(c.x1), c.y0.max(c.y1));
    let (mx0, my0) = (m.x0.min(m.x1), m.y0.min(m.y1));
    let (mx1, my1) = (m.x0.max(m.x1), m.y0.max(m.y1));
    let (w, h) = if cx0 >= mx0 && cy0 >= my0 {
        ((cx1.min(mx1) - cx0).max(0.0), (cy1.min(my1) - cy0).max(0.0))
    } else {
        (cx1 - cx0, cy1 - cy0)
    };
    let (w, h) = if w < 1e-3 || h < 1e-3 {
        (612.0, 792.0)
    } else {
        (w.max(1.0), h.max(1.0))
    };
    [cx0, cy0, cx0 + w, cy0 + h]
}

/// Bounding box of an annotation in PDF user space (origin bottom-left, y up).
#[derive(Debug, Serialize, Clone)]
pub struct AnnotationRectInfo {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Serializable annotation metadata returned by get_annotations.
#[derive(Debug, Serialize, Clone)]
pub struct AnnotationInfo {
    /// Stable id derived from page index and position in the annotation list.
    pub id: String,
    /// Zero-based page index (matches TypeScript convention).
    pub page_index: u32,
    /// Annotation subtype as a TypeScript-compatible string.
    pub annotation_type: String,
    /// Bounding rectangle in PDF user space.
    pub rect: AnnotationRectInfo,
    /// Text contents (/Contents).
    pub contents: Option<String>,
    /// Author (/T field).
    pub author: Option<String>,
    /// RGB color components in [0.0, 1.0] range, if present.
    pub color: Option<[f32; 3]>,
    /// `/Name` of a stamp or note (`Approved`, `Draft`, `Image`, `Comment`).
    pub name: Option<String>,
}


#[derive(Debug, Serialize, Clone)]
pub struct RenderedPage {
    pub index: u32,
    pub width: u32,
    pub height: u32,
    pub data_base64: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct FormFieldInfo {
    pub name: String,
    pub field_type: String,
    pub value: Option<String>,
    pub read_only: bool,
    pub required: bool,
    pub options: Vec<FormFieldOption>,
    pub page_index: Option<u32>,
    pub rect: Option<[f32; 4]>,
}

#[derive(Debug, Serialize, Clone)]
pub struct FormFieldOption {
    pub export: String,
    pub display: String,
}

// ── First-class AcroForm model (SDK `build_form_model` contract) ──────────
//
// These DTOs mirror `pdf_forms::FormFieldModel` 1:1 for the editor wire. The
// shape is protected by the `form_model_wire_contract_is_stable` drift-guard
// test below; if the SDK model changes, update both sides together.

/// One widget (visual occurrence) of a logical form field.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WidgetModelDto {
    pub page_index: Option<usize>,
    /// `[x0, y0, x1, y1]` in PDF user space (origin bottom-left).
    pub rect: [f32; 4],
    /// Button widgets: this widget's on-state name from `/AP /N`.
    pub on_state: Option<String>,
    /// Current `/AS` appearance state, when present.
    pub appearance_state: Option<String>,
}

/// Resolved default-appearance info (`/DA`, inherited).
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DaInfoDto {
    pub font_name: Option<String>,
    /// Font size in points; `0` means auto-size.
    pub font_size: f32,
    pub color: Vec<f32>,
}

/// Typed field kind with kind-specific data inline (serde-tagged).
#[derive(Debug, Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FormFieldKindDto {
    Text {
        multiline: bool,
        comb: bool,
        password: bool,
    },
    Checkbox {
        on_state: String,
        checked: bool,
    },
    RadioGroup {
        /// Export (on-state) value per option, in widget order.
        options: Vec<String>,
    },
    ComboBox {
        editable: bool,
        options: Vec<FormFieldOption>,
    },
    ListBox {
        multi_select: bool,
        options: Vec<FormFieldOption>,
    },
    PushButton,
    Signature,
}

/// A logical AcroForm field with everything the overlay UI needs.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FormFieldModelDto {
    pub name: String,
    pub kind: FormFieldKindDto,
    pub value: Option<String>,
    /// Array of selected export values for multi-select list boxes; `None` for
    /// all other field types.
    pub selected_values: Option<Vec<String>>,
    pub default_value: Option<String>,
    pub tooltip: Option<String>,
    pub read_only: bool,
    pub required: bool,
    pub max_len: Option<u32>,
    /// Text alignment: 0 = left, 1 = centered, 2 = right.
    pub quadding: u8,
    pub da: DaInfoDto,
    pub widgets: Vec<WidgetModelDto>,
}

impl From<&pdf_forms::FormFieldModel> for FormFieldModelDto {
    fn from(m: &pdf_forms::FormFieldModel) -> Self {
        use pdf_forms::FormFieldKind as K;
        let kind = match &m.kind {
            K::Text {
                multiline,
                comb,
                password,
            } => FormFieldKindDto::Text {
                multiline: *multiline,
                comb: *comb,
                password: *password,
            },
            K::Checkbox { on_state, checked } => FormFieldKindDto::Checkbox {
                on_state: on_state.clone(),
                checked: *checked,
            },
            K::RadioGroup { options } => FormFieldKindDto::RadioGroup {
                options: options.clone(),
            },
            K::ComboBox { editable, options } => FormFieldKindDto::ComboBox {
                editable: *editable,
                options: options.iter().map(form_field_option).collect(),
            },
            K::ListBox {
                multi_select,
                options,
            } => FormFieldKindDto::ListBox {
                multi_select: *multi_select,
                options: options.iter().map(form_field_option).collect(),
            },
            K::PushButton => FormFieldKindDto::PushButton,
            K::Signature => FormFieldKindDto::Signature,
        };
        let quadding = match m.quadding {
            pdf_forms::Quadding::Left => 0,
            pdf_forms::Quadding::Center => 1,
            pdf_forms::Quadding::Right => 2,
        };
        FormFieldModelDto {
            name: m.name.clone(),
            kind,
            value: m.value.clone(),
            selected_values: m.selected_values.clone(),
            default_value: m.default_value.clone(),
            tooltip: m.tooltip.clone(),
            read_only: m.read_only,
            required: m.required,
            max_len: m.max_len,
            quadding,
            da: DaInfoDto {
                font_name: m.da.font_name.clone(),
                font_size: m.da.font_size,
                color: m.da.color.clone(),
            },
            widgets: m
                .widgets
                .iter()
                .map(|w| WidgetModelDto {
                    page_index: w.page_index,
                    rect: w.rect,
                    on_state: w.on_state.clone(),
                    appearance_state: w.appearance_state.clone(),
                })
                .collect(),
        }
    }
}

fn form_field_option(o: &pdf_forms::tree::ChoiceOption) -> FormFieldOption {
    FormFieldOption {
        export: o.export.clone(),
        display: o.display.clone(),
    }
}

/// Parse a dictionary's `/Rect` into a normalized `[x0, y0, x1, y1]` (f32).
fn parse_rect_f32(dict: &lopdf::Dictionary) -> Option<[f32; 4]> {
    let lopdf::Object::Array(arr) = dict.get(b"Rect").ok()? else {
        return None;
    };
    if arr.len() != 4 {
        return None;
    }
    let mut r = [0f32; 4];
    for (i, o) in arr.iter().enumerate() {
        r[i] = match o {
            lopdf::Object::Integer(n) => *n as f32,
            lopdf::Object::Real(f) => *f,
            _ => return None,
        };
    }
    Some([r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])])
}

pub const FLATTEN_NO_FORM: &str = "This document has no form fields to flatten.";
pub const FLATTEN_SIGNED: &str =
    "This document is signed. Flattening its form would change the signed pages and break the signature.";
pub const FLATTEN_XFA: &str =
    "This is an XFA form. Convert it to a standard PDF first, then flatten that form.";

fn deref_obj<'a>(doc: &'a lopdf::Document, o: &'a lopdf::Object) -> Option<&'a lopdf::Object> {
    match o {
        lopdf::Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

fn acroform_dict(doc: &lopdf::Document) -> Option<&lopdf::Dictionary> {
    let root = doc.trailer.get(b"Root").ok()?;
    let catalog = deref_obj(doc, root)?.as_dict().ok()?;
    deref_obj(doc, catalog.get(b"AcroForm").ok()?)?.as_dict().ok()
}

fn acroform_need_appearances(doc: &lopdf::Document) -> bool {
    acroform_dict(doc)
        .and_then(|a| a.get(b"NeedAppearances").ok())
        .and_then(|o| o.as_bool().ok())
        .unwrap_or(false)
}

/// `/FT` of a widget, inherited through `/Parent`.
fn widget_field_type(doc: &lopdf::Document, widget: &lopdf::Dictionary) -> Option<Vec<u8>> {
    let mut dict = widget;
    for _ in 0..32 {
        if let Ok(lopdf::Object::Name(ft)) = dict.get(b"FT") {
            return Some(ft.clone());
        }
        dict = deref_obj(doc, dict.get(b"Parent").ok()?)?.as_dict().ok()?;
    }
    None
}

fn number(o: &lopdf::Object) -> Option<f32> {
    match o {
        lopdf::Object::Integer(i) => Some(*i as f32),
        lopdf::Object::Real(r) => Some(*r),
        _ => None,
    }
}

fn numbers<const N: usize>(doc: &lopdf::Document, o: Option<&lopdf::Object>) -> Option<[f32; N]> {
    let arr = deref_obj(doc, o?)?.as_array().ok()?;
    if arr.len() != N {
        return None;
    }
    let mut out = [0f32; N];
    for (i, v) in arr.iter().enumerate() {
        out[i] = number(deref_obj(doc, v)?)?;
    }
    Some(out)
}

/// The object id of a widget's current normal appearance stream: `/AP /N`
/// itself, or the `/AS` entry of an `/AP /N` state dictionary. A stream
/// stored inline is moved into its own object so a page can reference it.
fn widget_normal_appearance(
    doc: &mut lopdf::Document,
    widget: &lopdf::Dictionary,
) -> Option<lopdf::ObjectId> {
    let ap = deref_obj(doc, widget.get(b"AP").ok()?)?.as_dict().ok()?;
    let normal = ap.get(b"N").ok()?;
    let chosen = match deref_obj(doc, normal)? {
        lopdf::Object::Stream(_) => normal.clone(),
        lopdf::Object::Dictionary(states) => {
            let state = widget.get(b"AS").ok()?.as_name().ok()?;
            states.get(state).ok()?.clone()
        }
        _ => return None,
    };
    match chosen {
        lopdf::Object::Reference(id) => match doc.get_object(id) {
            Ok(lopdf::Object::Stream(_)) => Some(id),
            _ => None,
        },
        lopdf::Object::Stream(st) => Some(doc.add_object(st)),
        _ => None,
    }
}

/// `[a b c d e f]` that maps an appearance (its `/BBox` through its `/Matrix`)
/// onto the widget's `/Rect` — PDF 32000-1 §12.5.5, algorithm 8.1.
fn appearance_placement(
    doc: &lopdf::Document,
    ap_id: lopdf::ObjectId,
    rect: [f32; 4],
) -> Option<[f32; 6]> {
    let lopdf::Object::Stream(st) = doc.get_object(ap_id).ok()? else { return None };
    let bbox: [f32; 4] = numbers(doc, st.dict.get(b"BBox").ok())?;
    let m: [f32; 6] = numbers(doc, st.dict.get(b"Matrix").ok()).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let corners = [(bbox[0], bbox[1]), (bbox[2], bbox[1]), (bbox[0], bbox[3]), (bbox[2], bbox[3])];
    let pts: Vec<(f32, f32)> = corners
        .iter()
        .map(|&(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]))
        .collect();
    let bx0 = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let bx1 = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let by0 = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let by1 = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    if bw.abs() < f32::EPSILON || bh.abs() < f32::EPSILON {
        return None;
    }
    let (rx0, ry0) = (rect[0].min(rect[2]), rect[1].min(rect[3]));
    let sx = (rect[2] - rect[0]).abs() / bw;
    let sy = (rect[3] - rect[1]).abs() / bh;
    Some([sx, 0.0, 0.0, sy, rx0 - bx0 * sx, ry0 - by0 * sy])
}

/// The page's own `/Resources` dictionary, made direct on the page when it is
/// inherited from the page tree, so adding to it changes this page only.
fn page_xobjects_mut(
    doc: &mut lopdf::Document,
    page_id: lopdf::ObjectId,
) -> Result<&mut lopdf::Dictionary, String> {
    let err = || "Failed to flatten the form: a page has no usable resources".to_string();
    let page = doc.get_object(page_id).and_then(|o| o.as_dict()).map_err(|_| err())?;
    let resources_ref = match page.get(b"Resources") {
        Ok(lopdf::Object::Reference(id)) => Some(*id),
        Ok(_) => None,
        Err(_) => {
            // Inherited: copy the nearest ancestor's resources onto the page.
            let mut inherited = lopdf::Dictionary::new();
            let mut parent = page.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
            while let Some(pid) = parent {
                let Ok(pd) = doc.get_object(pid).and_then(|o| o.as_dict()) else { break };
                if let Ok(r) = pd.get(b"Resources") {
                    if let Some(lopdf::Object::Dictionary(d)) = deref_obj(doc, r) {
                        inherited = d.clone();
                    }
                    break;
                }
                parent = pd.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
            }
            let page = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()).map_err(|_| err())?;
            page.set("Resources", lopdf::Object::Dictionary(inherited));
            None
        }
    };
    let xobject_ref = {
        let res = match resources_ref {
            Some(id) => doc.get_object(id).and_then(|o| o.as_dict()).map_err(|_| err())?,
            None => doc
                .get_object(page_id)
                .and_then(|o| o.as_dict())
                .and_then(|p| p.get(b"Resources"))
                .and_then(|r| r.as_dict())
                .map_err(|_| err())?,
        };
        match res.get(b"XObject") {
            Ok(lopdf::Object::Reference(id)) => Some(*id),
            _ => None,
        }
    };
    if let Some(id) = xobject_ref {
        return doc.get_object_mut(id).and_then(|o| o.as_dict_mut()).map_err(|_| err());
    }
    let res = match resources_ref {
        Some(id) => doc.get_object_mut(id).and_then(|o| o.as_dict_mut()).map_err(|_| err())?,
        None => doc
            .get_object_mut(page_id)
            .and_then(|o| o.as_dict_mut())
            .and_then(|p| p.get_mut(b"Resources"))
            .and_then(|r| r.as_dict_mut())
            .map_err(|_| err())?,
    };
    if !matches!(res.get(b"XObject"), Ok(lopdf::Object::Dictionary(_))) {
        res.set("XObject", lopdf::Object::Dictionary(lopdf::Dictionary::new()));
    }
    res.get_mut(b"XObject").and_then(|x| x.as_dict_mut()).map_err(|_| err())
}

/// Draw every visible non-signature widget's appearance into its page and
/// remove the widgets and the fields. Returns the number of widgets drawn.
fn flatten_widgets_into_pages(doc: &mut lopdf::Document) -> Result<usize, String> {
    let mut drawn = 0usize;
    let mut kept_signature_fields = false;
    let pages: Vec<lopdf::ObjectId> = doc.get_pages().into_values().collect();
    for page_id in pages {
        let annots: Vec<lopdf::Object> = {
            let page = doc
                .get_object(page_id)
                .and_then(|o| o.as_dict())
                .map_err(|_| "Failed to flatten the form: a page is not a dictionary".to_string())?;
            match page.get(b"Annots").ok().and_then(|a| deref_obj(doc, a)) {
                Some(lopdf::Object::Array(arr)) => arr.clone(),
                _ => continue,
            }
        };
        let mut keep = Vec::with_capacity(annots.len());
        let mut ops = String::new();
        for annot in annots {
            let Some(widget) = deref_obj(doc, &annot).and_then(|o| o.as_dict().ok()).cloned() else {
                keep.push(annot);
                continue;
            };
            if !matches!(widget.get(b"Subtype"), Ok(lopdf::Object::Name(n)) if n == b"Widget") {
                keep.push(annot);
                continue;
            }
            if widget_field_type(doc, &widget).as_deref() == Some(&b"Sig"[..]) {
                kept_signature_fields = true;
                keep.push(annot);
                continue;
            }
            // Hidden (bit 2) and NoView (bit 6) widgets are not shown, so they
            // leave nothing behind.
            let flags = widget.get(b"F").ok().and_then(|f| f.as_i64().ok()).unwrap_or(0);
            if flags & (2 | 32) != 0 {
                continue;
            }
            let Some(rect) = numbers::<4>(doc, widget.get(b"Rect").ok()) else { continue };
            let Some(ap_id) = widget_normal_appearance(doc, &widget) else { continue };
            let Some(m) = appearance_placement(doc, ap_id, rect) else { continue };
            if let Ok(lopdf::Object::Stream(st)) = doc.get_object_mut(ap_id) {
                st.dict.set("Type", lopdf::Object::Name(b"XObject".to_vec()));
                st.dict.set("Subtype", lopdf::Object::Name(b"Form".to_vec()));
            }
            let name = format!("PdfluentFlat{}_{}", ap_id.0, ap_id.1);
            page_xobjects_mut(doc, page_id)?.set(name.as_bytes().to_vec(), lopdf::Object::Reference(ap_id));
            ops.push_str(&format!(
                "q {} {} {} {} {} {} cm /{} Do Q\n",
                m[0], m[1], m[2], m[3], m[4], m[5], name
            ));
            drawn += 1;
        }
        if !ops.is_empty() {
            // The page's own content may leave the graphics state changed;
            // wrap it so the appearances land where their rects say.
            let open = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"q\n".to_vec()));
            let close = doc.add_object(lopdf::Stream::new(
                lopdf::Dictionary::new(),
                format!("Q\n{ops}").into_bytes(),
            ));
            let existing: Vec<lopdf::Object> = {
                let page = doc.get_object(page_id).and_then(|o| o.as_dict()).map_err(|e| e.to_string())?;
                match page.get(b"Contents") {
                    Ok(lopdf::Object::Reference(id)) => match doc.get_object(*id) {
                        Ok(lopdf::Object::Array(arr)) => arr.clone(),
                        _ => vec![lopdf::Object::Reference(*id)],
                    },
                    Ok(lopdf::Object::Array(arr)) => arr.clone(),
                    _ => Vec::new(),
                }
            };
            let mut contents = vec![lopdf::Object::Reference(open)];
            contents.extend(existing);
            contents.push(lopdf::Object::Reference(close));
            let page = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()).map_err(|e| e.to_string())?;
            page.set("Contents", lopdf::Object::Array(contents));
        }
        let page = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()).map_err(|e| e.to_string())?;
        if keep.is_empty() {
            page.remove(b"Annots");
        } else {
            page.set("Annots", lopdf::Object::Array(keep));
        }
    }
    remove_flattened_fields(doc, kept_signature_fields);
    Ok(drawn)
}

/// Drop the AcroForm, or — when signature fields stay — every field but those.
fn remove_flattened_fields(doc: &mut lopdf::Document, kept_signature_fields: bool) {
    let Some(catalog_id) = doc.trailer.get(b"Root").ok().and_then(|r| r.as_reference().ok()) else {
        return;
    };
    if !kept_signature_fields {
        if let Ok(cat) = doc.get_object_mut(catalog_id).and_then(|o| o.as_dict_mut()) {
            cat.remove(b"AcroForm");
        }
        return;
    }
    let Some(form) = acroform_dict(doc) else { return };
    let fields: Vec<lopdf::Object> = match form.get(b"Fields").ok().and_then(|f| deref_obj(doc, f)) {
        Some(lopdf::Object::Array(arr)) => arr
            .iter()
            .filter(|f| {
                deref_obj(doc, f)
                    .and_then(|o| o.as_dict().ok())
                    .and_then(|d| widget_field_type(doc, d))
                    .as_deref()
                    == Some(&b"Sig"[..])
            })
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    let form_ref = doc
        .get_object(catalog_id)
        .ok()
        .and_then(|c| c.as_dict().ok())
        .and_then(|c| c.get(b"AcroForm").ok())
        .and_then(|a| a.as_reference().ok());
    let form = match form_ref {
        Some(id) => doc.get_object_mut(id).and_then(|o| o.as_dict_mut()),
        None => doc
            .get_object_mut(catalog_id)
            .and_then(|o| o.as_dict_mut())
            .and_then(|c| c.get_mut(b"AcroForm"))
            .and_then(|a| a.as_dict_mut()),
    };
    if let Ok(form) = form {
        form.set("Fields", lopdf::Object::Array(fields));
        form.remove(b"NeedAppearances");
    }
}

/// A typed write request from the editor: the field family decides which
/// `pdf_forms::WriteValue` is applied.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FormWriteRequest {
    /// Text / comb / multiline field.
    Text { name: String, value: String },
    /// Checkbox on/off.
    Checkbox { name: String, checked: bool },
    /// Radio group selection by export (on-state) name.
    Radio { name: String, export: String },
    /// Choice field selection (export or display value).
    Choice { name: String, value: String },
    /// Multi-select list box: zero or more selected export values.
    MultiChoice { name: String, values: Vec<String> },
}

/// A field whose value a recalculation set.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FormCalcUpdate {
    pub name: String,
    pub value: String,
}

/// A calculation that did not complete. `name` is empty when the form as a
/// whole could not be recalculated.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FormCalcFailure {
    pub name: String,
    pub message: String,
}

/// What the recalculation after a field change did. The editor shows the
/// updated values; the failures are reported, never swallowed.
#[derive(Debug, Serialize, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FormCalcReport {
    pub updated: Vec<FormCalcUpdate>,
    pub failed: Vec<FormCalcFailure>,
}

/// A `/Link` annotation with a URI action — the clickable-link layer's data.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinkAnnotationDto {
    pub page_index: usize,
    /// `[x0, y0, x1, y1]` in PDF user space (origin bottom-left).
    pub rect: [f32; 4],
    pub uri: String,
}

#[derive(Debug, Deserialize)]
pub struct SetFieldValueRequest {
    pub name: String,
    pub value: String,
}

// ── XFA form model (Phase 1 fill) ─────────────────────────────────────
//
// Mirrors `pdf_engine::xfa::XfaFieldModel` for the frontend. Distinct from the
// AcroForm `FormFieldModelDto`: XFA rects are in page space with a TOP-LEFT
// origin (y grows downward), so the overlay maps them without the y-flip the
// AcroForm overlay applies.

/// Rectangle in XFA page space: points, top-left origin (y grows downward).
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaRectDto {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A selectable option of a dropdown / choice field.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaFieldOptionDto {
    pub display: String,
    pub save: String,
}

/// One layouted widget occurrence of an XFA field.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaWidgetDto {
    /// 0-based page index in the XFA layout.
    pub page: usize,
    pub rect: XfaRectDto,
    /// For radio groups: the on-value this member widget asserts.
    pub on_value: Option<String>,
}

/// One logical XFA form field, flattened for the overlay UI.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaFieldDto {
    pub name: String,
    pub som_path: String,
    /// Lowercase-ish kind tag: text|checkbox|radioGroup|button|dropdown|
    /// signature|dateTime|numeric|password|image|barcode.
    pub field_type: String,
    pub value: String,
    pub read_only: bool,
    pub required: bool,
    pub multiline: bool,
    pub hidden: bool,
    pub options: Vec<XfaFieldOptionDto>,
    pub on_value: Option<String>,
    pub off_value: Option<String>,
    /// First layout page (0-based); `None` when not in the current layout.
    pub page: Option<usize>,
    pub rect: Option<XfaRectDto>,
    pub widgets: Vec<XfaWidgetDto>,
    pub bound_to_data: bool,
    pub bind_none: bool,
}

/// The XFA form model: layout page count plus enumerated fields.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaFormModelDto {
    pub page_count: usize,
    pub fields: Vec<XfaFieldDto>,
    /// Scripts the form was due to run that this build cannot: FormCalc, and any
    /// script with no declared language (which XFA reads as FormCalc). The
    /// sandboxed runtime runs JavaScript only. The count is the engine's script
    /// report for this call, so a script counts once it was due: at open for
    /// the open lifecycle and calculate scripts, at the commit for a change
    /// script. The overlay says so instead of leaving a stale total looking like
    /// a result.
    pub unsupported_scripts: usize,
    /// Scripts that ran and threw, timed out or were refused, from the same
    /// report. The overlay names the field and the kind once per document.
    pub script_errors: Vec<XfaScriptErrorDto>,
}

/// One script that did not complete (`script_id` is `<field>:<activity>#<n>`,
/// where `<field>` is the qualified SOM path from SDK 1.7 on, e.g.
/// `order[0].lines[0].total[0]:calculate#0`).
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaScriptErrorDto {
    pub script_id: String,
    /// `threw`, `timeout` or `refused`.
    pub kind: String,
}

fn xfa_script_errors(session: &pdf_engine::xfa::XfaSession) -> Vec<XfaScriptErrorDto> {
    use pdf_engine::xfa::XfaScriptErrorKind as K;
    session
        .script_report()
        .runtime_errors
        .iter()
        .map(|e| XfaScriptErrorDto {
            script_id: e.script_id.clone(),
            kind: match e.kind {
                K::Threw => "threw",
                K::Timeout => "timeout",
                // Refused, and any kind a later engine adds: the script did not run.
                _ => "refused",
            }
            .to_string(),
        })
        .collect()
}

/// A refused XFA write as a coded message the frontend shows in the user's
/// language (`XFA_FIELD_*` → `xfa.commit*` in the locale files). The code comes
/// first, then the field, then (for a rejected value) the engine's reason.
fn xfa_commit_error(name: &str, error: &pdf_engine::xfa::XfaError) -> String {
    use pdf_engine::xfa::XfaError as E;
    match error {
        E::FieldReadOnly(_) => format!("XFA_FIELD_READ_ONLY: {name}"),
        E::InvalidFieldValue { reason, .. } => format!("XFA_FIELD_REJECTED: {name}: {reason}"),
        E::FieldNotFound(_) => format!("XFA_FIELD_NOT_FOUND: {name}"),
        other => format!("Could not commit XFA field '{name}': {other}"),
    }
}

/// Scripts the session was due to run and could not: FormCalc and any other
/// non-JavaScript language, as the engine's script report counts them.
fn xfa_unsupported_scripts(session: &pdf_engine::xfa::XfaSession) -> usize {
    let skipped = &session.script_report().skipped;
    skipped.formcalc + skipped.other
}

/// Stable string tag for an XFA field type (matches the frontend union).
fn xfa_field_type_tag(t: pdf_engine::xfa::XfaFieldType) -> &'static str {
    use pdf_engine::xfa::XfaFieldType as T;
    match t {
        T::Text => "text",
        T::Checkbox => "checkbox",
        T::RadioGroup => "radioGroup",
        T::Button => "button",
        T::Dropdown => "dropdown",
        T::Signature => "signature",
        T::DateTime => "dateTime",
        T::Numeric => "numeric",
        T::Password => "password",
        T::Image => "image",
        T::Barcode => "barcode",
    }
}

impl From<&pdf_engine::xfa::XfaFieldModel> for XfaFieldDto {
    fn from(f: &pdf_engine::xfa::XfaFieldModel) -> Self {
        let rect = |r: &pdf_engine::xfa::XfaRect| XfaRectDto {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        };
        XfaFieldDto {
            name: f.name.clone(),
            som_path: f.som_path.clone(),
            field_type: xfa_field_type_tag(f.field_type).to_string(),
            value: f.value.clone(),
            read_only: f.read_only,
            required: f.required,
            multiline: f.multiline,
            hidden: f.hidden,
            options: f
                .options
                .iter()
                .map(|o| XfaFieldOptionDto {
                    display: o.display.clone(),
                    save: o.save.clone(),
                })
                .collect(),
            on_value: f.on_value.clone(),
            off_value: f.off_value.clone(),
            page: f.page,
            rect: f.rect.as_ref().map(rect),
            widgets: f
                .widgets
                .iter()
                .map(|w| XfaWidgetDto {
                    page: w.page,
                    rect: rect(&w.rect),
                    on_value: w.on_value.clone(),
                })
                .collect(),
            bound_to_data: f.bound_to_data,
            bind_none: f.bind_none,
        }
    }
}

/// A typed XFA write request from the editor (serde-tagged on `kind`).
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum XfaWriteRequest {
    /// Text / multiline / numeric / date-time / password / dropdown field.
    Text { name: String, value: String },
    /// Checkbox on/off.
    Checkbox { name: String, checked: bool },
    /// Radio group selection by member on-value.
    Radio { name: String, export: String },
}

/// One field/subform whose presence changed during a Phase 2 interactive commit
/// (revealed or hidden by a change/click/calculate script).
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaPresenceChangeDto {
    pub name: String,
    /// Lowercased presence before the commit: visible|hidden|invisible|inactive.
    pub before: String,
    /// Lowercased presence after re-layout.
    pub after: String,
}

/// Result of a Phase 2 interactive commit (`commit_xfa_field_value`): the value
/// write outcome, what the commit-loop scripts revealed/hid, the page-count
/// delta, and the refreshed field model so the overlay can update in one round
/// trip. When the `xfa-interactive` feature is off this carries the Phase 1
/// fallback shape (`interactive=false`, no scripts, no presence changes, equal
/// page counts).
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct XfaCommitResultDto {
    /// Normalized written value (e.g. dropdown display → save value).
    pub raw_value: String,
    /// Whether the value reached the datasets packet (persists across reopen).
    pub persisted_to_datasets: bool,
    /// Whether interactive scripts ran (false in the Phase 1 fallback / when the
    /// `xfa-js-sandboxed` runtime is not compiled in).
    pub interactive: bool,
    /// Number of event scripts executed during the commit.
    pub scripts_executed: usize,
    /// XFA layout page count before the commit.
    pub page_count_before: usize,
    /// XFA layout page count after re-layout.
    pub page_count_after: usize,
    /// Fields/subforms revealed or hidden by the commit.
    pub presence_changes: Vec<XfaPresenceChangeDto>,
    /// Refreshed model after the commit (revealed/hidden fields, new geometry).
    pub model: XfaFormModelDto,
}

/// Resolve a write request into the SDK `(name, value)` pair.
fn xfa_request_parts(request: &XfaWriteRequest) -> (&str, pdf_engine::xfa::XfaWriteValue<'_>) {
    match request {
        XfaWriteRequest::Text { name, value } => {
            (name, pdf_engine::xfa::XfaWriteValue::Text(value))
        }
        XfaWriteRequest::Checkbox { name, checked } => {
            (name, pdf_engine::xfa::XfaWriteValue::Checkbox(*checked))
        }
        XfaWriteRequest::Radio { name, export } => {
            (name, pdf_engine::xfa::XfaWriteValue::Radio(export))
        }
    }
}

/// One node in the document outline (table of contents).
/// Serialises to `{ title, page_index, children }` matching the TypeScript
/// `TauriOutlineItem` interface consumed by `TauriDocumentEngine.getOutline`.
#[derive(Debug, Serialize, Clone)]
pub struct OutlineItemInfo {
    pub title: String,
    /// Zero-based page index.
    pub page_index: u32,
    pub children: Vec<OutlineItemInfo>,
}

#[derive(Debug, Serialize, Clone)]
pub struct CompressResult {
    pub objects_before: usize,
    pub objects_after: usize,
    pub streams_compressed: usize,
    pub duplicates_merged: usize,
    pub unused_removed: usize,
    /// Size of the open document as loaded or last saved, and of the file written.
    pub bytes_before: usize,
    pub bytes_after: usize,
}

#[derive(Debug, Serialize, Clone)]
pub struct RedactReport {
    pub areas_redacted: usize,
    pub operations_removed: usize,
    pub pages_affected: usize,
    pub metadata_cleaned: bool,
}

/// One distinct piece of personal data proposed for review (J-66): the text
/// as it is written, where, how often, and how sure we are. The user reviews
/// these before anything is redacted.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct PiiCandidate {
    pub kind: crate::pii::PiiKind,
    pub text: String,
    /// 0-based pages the text appears on, ascending.
    pub pages: Vec<u32>,
    pub occurrences: usize,
    /// What sort of identifier ("BSN", "NINO", ...) when the kind has several.
    pub detail: Option<String>,
    /// Found by a checksum/context rule, by the model, or by both.
    pub source: crate::pii_model::Source,
    /// The model's score as a percentage; 100 for a validated pattern.
    pub score_pct: u8,
    /// A checksum or context rule proved it.
    pub validated: bool,
    /// Ticked by default in the review list. Ticking is not redacting.
    pub preselected: bool,
}

/// Merge the suggestions of every page into distinct candidates, in reading
/// order. `ner` is the model, when the component is installed.
pub fn pii_candidates_from_pages(
    pages: &[String],
    ner: Option<&dyn crate::pii_model::NerBackend>,
) -> Result<Vec<PiiCandidate>, String> {
    use crate::pii_model::Source;
    let mut found: Vec<PiiCandidate> = Vec::new();
    for (page, text) in pages.iter().enumerate() {
        let page = page as u32;
        for s in crate::pii_model::analyse(text, ner)? {
            let surface = s.text(text).to_string();
            let pct = (s.score.clamp(0.0, 1.0) * 100.0).round() as u8;
            match found.iter_mut().find(|c| c.kind == s.kind && c.text == surface) {
                Some(c) => {
                    c.occurrences += 1;
                    if c.pages.last() != Some(&page) {
                        c.pages.push(page);
                    }
                    c.validated |= s.validated;
                    c.score_pct = c.score_pct.max(pct);
                    if c.source != s.source {
                        c.source = Source::Both;
                    }
                    c.preselected = c.validated || c.score_pct >= (crate::pii_model::MODEL_PRESELECT_SCORE * 100.0) as u8;
                }
                None => found.push(PiiCandidate {
                    kind: s.kind,
                    text: surface,
                    pages: vec![page],
                    occurrences: 1,
                    detail: s.detail.clone(),
                    source: s.source,
                    score_pct: pct,
                    validated: s.validated,
                    preselected: s.preselected(),
                }),
            }
        }
    }
    Ok(found)
}

#[derive(Debug, Serialize, Clone)]
pub struct PiiRedactReport {
    pub texts_redacted: usize,
    pub matches_found: usize,
    pub operations_removed: usize,
    pub pages_affected: usize,
}

#[derive(Debug, Serialize, Clone)]
pub struct SearchRedactReport {
    pub matches_found: usize,
    pub areas_redacted: usize,
    pub operations_removed: usize,
    pub pages_affected: usize,
    pub metadata_cleaned: bool,
}

/// Where on the page the user was pointing when the edit was made.
///
/// PDF user space, y up — the same space `get_page_text_spans` reports, so the
/// selection rectangle the editor already holds can be sent unchanged. Used to
/// pick between several occurrences of the same text on one page.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SpanAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A text block the extraction engine found on a page (#640): a paragraph,
/// heading, list item, caption, table cell region… The editor groups its
/// selectable paragraphs inside these, so a column or a table cell is never
/// joined with its neighbour.
#[derive(Debug, Serialize, Clone)]
pub struct TextBlockDto {
    pub kind: String,
    /// `[x0, y0, x1, y1]`, PDF user space, y up.
    pub bbox: [f64; 4],
}

/// One line of a paragraph the user edited as a whole (J-42): the line's text
/// as shown and where it is, to tell it apart from the same words elsewhere.
#[derive(Debug, Deserialize, Clone)]
pub struct ParagraphLine {
    pub text: String,
    pub anchor: Option<SpanAnchor>,
}

/// One coded observation the writer made about an edit.
#[derive(Debug, Serialize, Clone, Default)]
pub struct TextReplaceDiagnostic {
    pub code: String,
    pub message: String,
}

/// Result of a text span replacement attempt.
///
/// Everything the writer decided is on this struct, because a decision the user
/// cannot see is one they cannot correct: which occurrence changed, which font
/// wrote the replacement, whether a standard font had to stand in, and — when
/// nothing changed — the typed reason plus the engine's own sentence.
#[derive(Debug, Serialize, Clone, Default)]
pub struct TextReplaceResult {
    /// True when the content stream was mutated.
    pub replaced: bool,
    /// Machine-readable reason when replaced is false.  Null when replaced is true.
    pub reason: Option<String>,
    /// The engine's own message, verbatim. Present on every refusal.
    pub detail: Option<String>,
    /// 0-based position of the edited occurrence among the page's matches.
    pub occurrence_index: Option<u32>,
    /// How many occurrences the page held.
    pub occurrence_count: Option<u32>,
    /// Resource name of the font that wrote the replacement.
    pub font_used: Option<String>,
    /// Whether a fallback font stood in for the original. Never silent.
    pub font_substituted: Option<bool>,
    /// Fit policy that was applied, lower-case (`"exact"`).
    pub fit_applied: Option<String>,
    /// Whether the document carries digital signatures.
    pub signatures_present: Option<bool>,
    /// Whether this edit destroyed a Reader-enablement (`/Perms /UR3`)
    /// signature. Present on every applied edit, `None` on a refusal: nothing
    /// was invalidated by an edit that did not happen.
    pub usage_rights_invalidated: Option<bool>,
    /// Whether the edited page participates in a structure tree.
    pub tags_affected: Option<bool>,
    /// Coded observations from the writer (approximate metrics, dropped
    /// kerning, a flattened TJ array).
    pub diagnostics: Vec<TextReplaceDiagnostic>,
}

impl TextReplaceResult {
    /// A refusal the editor decided itself, before the engine was asked.
    fn reason(code: &str) -> Self {
        Self {
            reason: Some(code.to_string()),
            ..Default::default()
        }
    }

    /// A refusal from the text-edit engine, mapped to a code the UI has a
    /// sentence for. The engine's own message always travels with it: the code
    /// says what class of thing happened, the detail says which one.
    fn refused(error: &pdf_manip::text_edit::TextEditError) -> Self {
        use pdf_manip::text_edit::TextEditError as E;
        let (code, signatures_present) = match error {
            E::SignedDocumentRejected { .. } => ("document-signed", Some(true)),
            E::PermissionsDenied => ("permissions-denied", None),
            E::TaggedTextConflict { .. } => ("tagged-text-conflict", None),
            E::UnsupportedContainer { .. } => ("unsupported-container", None),
            E::UnsupportedStyleSpan { .. } => ("mixed-style-span", None),
            E::EncodingFailed { .. } | E::FontFallbackDenied { .. } => {
                ("encoding-not-supported", None)
            }
            E::InvalidQuery { .. } => ("empty-original-text", None),
            _ => ("internal-error", None),
        };
        let detail = match error {
            E::TaggedTextConflict {
                visual_text,
                actual_text,
                ..
            } => format!(
                "{error}: the glyphs read {visual_text:?} while /ActualText says {actual_text:?}"
            ),
            other => other.to_string(),
        };
        Self {
            replaced: false,
            reason: Some(code.to_string()),
            detail: Some(detail),
            signatures_present,
            ..Default::default()
        }
    }

    /// A committed edit, described by the engine's report.
    ///
    /// `usage_rights_invalidated` is a parameter rather than something the
    /// caller patches on afterwards: it can only be read from the document
    /// *before* the commit, and a field you can forget to set is a field that
    /// will be missing on the one path that mattered.
    fn applied(
        report: &pdf_manip::text_edit::TextReplacementReport,
        index: usize,
        count: usize,
        usage_rights_invalidated: bool,
    ) -> Self {
        let first = report.results.first();
        Self {
            replaced: true,
            reason: None,
            detail: None,
            occurrence_index: Some(index as u32),
            occurrence_count: Some(count as u32),
            font_used: first.map(|r| r.font_used.clone()),
            font_substituted: first.map(|r| r.font_substituted),
            fit_applied: first.map(|r| format!("{:?}", r.fit_applied).to_ascii_lowercase()),
            signatures_present: Some(report.signatures_present),
            usage_rights_invalidated: Some(usage_rights_invalidated),
            tags_affected: first.map(|r| r.tags_affected),
            diagnostics: match first {
                Some(result) => result
                    .diagnostics
                    .iter()
                    .map(|d| TextReplaceDiagnostic {
                        code: d.code.clone(),
                        message: d.message.clone(),
                    })
                    .collect(),
                // Unreachable: the caller checks `replacements_applied == 1`
                // before building an applied result, so there is a result to
                // read. Written out rather than `unwrap_or_default` so the
                // swallowed-failure lint stays a signal.
                None => Vec::new(),
            },
        }
    }

    fn with_occurrence(mut self, index: usize, count: usize) -> Self {
        self.occurrence_index = Some(index as u32);
        self.occurrence_count = Some(count as u32);
        self
    }

    fn with_detail(mut self, detail: String) -> Self {
        self.detail = Some(detail);
        self
    }

    /// Prefer the per-edit failure sentence over the transaction-level one:
    /// "commit failed" says less than the reason the edit itself gave.
    fn with_detail_from(mut self, results: &[pdf_manip::text_edit::TextReplacementResult]) -> Self {
        use pdf_manip::text_edit::ReplacementStatus;
        if let Some(reason) = results.iter().find_map(|r| match &r.status {
            ReplacementStatus::Failed { reason } => Some(reason.clone()),
            ReplacementStatus::Applied => None,
        }) {
            self.detail = Some(reason);
        }
        self
    }
}

/// The run a paragraph line was read from: the one with the line's text,
/// nearest the anchor when the text occurs more than once.
fn locate_line_run<'a>(
    runs: &'a [pdf_manip::text_run::TextRun],
    line: &ParagraphLine,
) -> Option<&'a pdf_manip::text_run::TextRun> {
    let wanted = line.text.trim();
    let same = runs.iter().filter(|r| r.text.trim() == wanted);
    match line.anchor {
        None => same.into_iter().next(),
        Some(a) => same.min_by(|r, s| {
            let d = |t: &pdf_manip::text_run::TextRun| (t.x - a.x).abs() + (t.y - a.y).abs();
            d(r).partial_cmp(&d(s)).unwrap_or(std::cmp::Ordering::Equal)
        }),
    }
}

/// The lines `flowing` was broken into, read back from the runs of the page
/// after a reflow: from the first line's position downwards, in the same
/// column, at the same size, taking only runs that continue `flowing` word
/// for word. `None` when the runs do not add up to exactly `flowing`; the
/// reflow is then not understood well enough to build on.
fn wrapped_lines_from(
    runs: &[pdf_manip::text_run::TextRun],
    first: (f64, f64),
    font_size: f64,
    flowing: &str,
) -> Option<Vec<String>> {
    let mut candidates: Vec<&pdf_manip::text_run::TextRun> = runs
        .iter()
        .filter(|r| {
            !r.text.trim().is_empty()
                && (r.x - first.0).abs() <= 1.0
                && r.y <= first.1 + 0.5
                && (r.font_size - font_size).abs() <= font_size * 0.05
        })
        .collect();
    candidates.sort_by(|a, b| b.y.partial_cmp(&a.y).unwrap_or(std::cmp::Ordering::Equal));
    let mut taken: Vec<String> = Vec::new();
    let mut so_far = String::new();
    for run in candidates {
        let text = run.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let next = if so_far.is_empty() { text.clone() } else { format!("{so_far} {text}") };
        if next == flowing {
            taken.push(text);
            return Some(taken);
        }
        if flowing.starts_with(&format!("{next} ")) {
            so_far = next;
            taken.push(text);
        }
    }
    None
}

/// The whole text into the first line with the SDK's reflow, every other
/// line emptied: the reflowed text takes their place at the SDK's own line
/// advance.
fn reflow_in_first_line(line_count: usize, flowing: &str) -> Vec<(String, pdf_manip::text_edit::FitPolicy)> {
    use pdf_manip::text_edit::FitPolicy;
    (0..line_count)
        .map(|i| if i == 0 { (flowing.to_string(), FitPolicy::ReflowInBounds) } else { (String::new(), FitPolicy::Exact) })
        .collect()
}

/// Put the broken lines into the original lines, in order. Fewer lines than
/// the paragraph had: the rest are emptied. More: the last original line takes
/// all the remaining text and the SDK reflows it downwards.
fn texts_per_original_line(
    original: usize,
    wrapped: Vec<String>,
) -> Vec<(String, pdf_manip::text_edit::FitPolicy)> {
    use pdf_manip::text_edit::FitPolicy;
    (0..original)
        .map(|i| match wrapped.get(i) {
            None => (String::new(), FitPolicy::Exact),
            Some(_) if i + 1 == original && wrapped.len() > original => {
                (wrapped[i..].join(" "), FitPolicy::ReflowInBounds)
            }
            Some(line) => (line.clone(), FitPolicy::Exact),
        })
        .collect()
}

/// Stage one replacement per paragraph line and commit them as one
/// transaction (all or nothing). The refusal is the result to hand back.
// The refusal is the finished answer for the caller, not an error to bubble up,
// and this runs once per paragraph edit: boxing it would only add a layer.
#[allow(clippy::result_large_err)]
fn stage_paragraph(
    doc: &mut lopdf::Document,
    page_num: u32,
    lines: &[&ParagraphLine],
    texts: &[(String, pdf_manip::text_edit::FitPolicy)],
) -> Result<pdf_manip::text_edit::TextReplacementReport, TextReplaceResult> {
    use pdf_manip::text_edit::{
        begin_text_edit, CommitPolicy, DocumentRevision, FontFallback, ReplaceOptions, SignaturePolicy,
        TaggedTextPolicy, TextQuery,
    };
    let mut session =
        begin_text_edit(doc, DocumentRevision::from_source_bytes(&[])).map_err(|e| TextReplaceResult::refused(&e))?;
    for (i, (line, (text, fit))) in lines.iter().zip(texts).enumerate() {
        let matches = session
            .find_text(TextQuery::exact(line.text.trim()).pages(page_num..=page_num))
            .map_err(|e| TextReplaceResult::refused(&e))?;
        if matches.is_empty() {
            return Err(TextReplaceResult::reason("text-not-found-in-content-stream")
                .with_detail(format!("line {} of the paragraph was not found", i + 1)));
        }
        let target = matches[pick_occurrence(&matches, line.anchor)].id.clone();
        let options = ReplaceOptions {
            fit: *fit,
            font_fallback: FontFallback::InjectStandard,
            commit_policy: CommitPolicy::AllOrNothing,
            signature_policy: SignaturePolicy::RejectSignedDocuments,
            tagged_text_policy: TaggedTextPolicy::Reject,
        };
        session.stage_replace(&target, text, options).map_err(|e| {
            TextReplaceResult::refused(&e).with_detail(format!("line {} of the paragraph cannot be edited", i + 1))
        })?;
    }
    session
        .commit()
        .map_err(|commit| TextReplaceResult::refused(&commit.error).with_detail_from(&commit.results))
}

/// Which of the page's matches the user meant.
///
/// Without an anchor: the first one, which is what the golden gate and the
/// batch callers expect. With one: the match whose box overlaps it most, and
/// otherwise the nearest centre — the engine's boxes are estimated from run
/// metrics, so a zero overlap is a measurement artefact, not an answer.
/// `TextQuery::region` is deliberately not used for this: filtering on a
/// positive-area intersection would turn "possibly the wrong occurrence" into
/// "text not found", which is the worse of the two answers.
fn pick_occurrence(matches: &[pdf_manip::text_edit::TextMatch], anchor: Option<SpanAnchor>) -> usize {
    let Some(anchor) = anchor else {
        return 0;
    };
    let rect = [
        anchor.x,
        anchor.y,
        anchor.x + anchor.width,
        anchor.y + anchor.height,
    ];
    let mut best = 0usize;
    let mut best_overlap = 0.0_f64;
    for (index, found) in matches.iter().enumerate() {
        let overlap = (found.bbox[2].min(rect[2]) - found.bbox[0].max(rect[0])).max(0.0)
            * (found.bbox[3].min(rect[3]) - found.bbox[1].max(rect[1])).max(0.0);
        if overlap > best_overlap {
            best_overlap = overlap;
            best = index;
        }
    }
    if best_overlap > 0.0 {
        return best;
    }

    let (cx, cy) = (
        anchor.x + anchor.width / 2.0,
        anchor.y + anchor.height / 2.0,
    );
    let mut best_distance = f64::MAX;
    for (index, found) in matches.iter().enumerate() {
        let mx = (found.bbox[0] + found.bbox[2]) / 2.0;
        let my = (found.bbox[1] + found.bbox[3]) / 2.0;
        let distance = (mx - cx).powi(2) + (my - cy).powi(2);
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
    }
    best
}

#[derive(Debug, Serialize, Clone)]
pub struct ExtractedImageInfo {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    pub color_space: String,
    pub path: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct InvoiceData {
    pub profile: String,
    pub invoice_number: String,
    pub type_code: String,
    pub issue_date: String,
    pub seller_name: String,
    pub buyer_name: String,
    pub currency: String,
    pub tax_basis_total: f64,
    pub tax_total: f64,
    pub grand_total: f64,
    pub due_payable: f64,
    pub line_items: Vec<InvoiceLineItem>,
    pub seller: InvoiceParty,
    pub buyer: InvoiceParty,
    pub payment_terms: Option<String>,
    pub buyer_reference: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct InvoiceLineItem {
    pub id: String,
    pub description: String,
    pub quantity: f64,
    pub unit_code: String,
    pub unit_price: f64,
    pub line_total: f64,
    pub tax_rate: f64,
    pub tax_category: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct InvoiceParty {
    pub name: String,
    pub street: Option<String>,
    pub city: Option<String>,
    pub postal_code: Option<String>,
    pub country_code: String,
    pub tax_id: Option<String>,
    pub registration_id: Option<String>,
    pub email: Option<String>,
}

// ── Invoice validation types ──────────────────────────────────────────

#[derive(Debug, Serialize, Clone)]
pub struct InvoiceValidationResult {
    pub valid: bool,
    pub profile: String,
    pub error_count: usize,
    pub warning_count: usize,
    pub issues: Vec<InvoiceValidationIssue>,
}

#[derive(Debug, Serialize, Clone)]
pub struct InvoiceValidationIssue {
    pub rule: String,
    pub severity: String,
    pub message: String,
}

// ── Digital signature types ───────────────────────────────────────────

#[derive(Debug, Serialize, Clone)]
pub struct SignatureVerifyResult {
    pub field_name: String,
    pub signer: Option<String>,
    pub timestamp: Option<String>,
    pub status: String,
    pub valid: bool,
    /// True for a Reader-enablement (`/Perms /UR3`) signature: it grants
    /// features rather than attesting to the content, and editing the document
    /// destroys it. False for an author signature.
    pub usage_rights: bool,
}

/// Walk an AcroForm `/Fields` array and collect every signature field that has
/// a value, as `(fully qualified name, object id of its /V dictionary)`.
///
/// The name is assembled the way `pdf-sign` assembles it — a parent `/T` joined
/// to a child `/T` with a dot — because lining these fields up with what
/// `validate_signatures` reported is the only reason to collect them.
fn collect_signature_fields(
    doc: &lopdf::Document,
    fields: &[Object],
    parent: Option<&str>,
    out: &mut Vec<(String, ObjectId)>,
) {
    for object in fields {
        let dict = match object {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(Object::Dictionary(dict)) => dict,
                _ => continue,
            },
            Object::Dictionary(dict) => dict,
            _ => continue,
        };

        let partial = dict
            .get(b"T")
            .ok()
            .and_then(|o| o.as_str().ok())
            .map(|s| String::from_utf8_lossy(s).into_owned());
        let name = match (parent, partial.as_deref()) {
            (Some(parent), Some(child)) => format!("{parent}.{child}"),
            (None, Some(child)) => child.to_string(),
            (Some(parent), None) => parent.to_string(),
            (None, None) => String::new(),
        };

        let is_signature = dict
            .get(b"FT")
            .ok()
            .and_then(|o| o.as_name().ok())
            .is_some_and(|kind| kind == b"Sig");
        if is_signature {
            if let Ok(Object::Reference(value)) = dict.get(b"V") {
                out.push((name.clone(), *value));
            }
        }

        if let Ok(kids) = dict.get(b"Kids") {
            let kids = match kids {
                Object::Array(kids) => Some(kids),
                Object::Reference(id) => doc
                    .get_object(*id)
                    .ok()
                    .and_then(|object| object.as_array().ok()),
                _ => None,
            };
            if let Some(kids) = kids {
                collect_signature_fields(doc, kids, Some(&name), out);
            }
        }
    }
}

// ── PDF/A compliance types ───────────────────────────────────────────

#[derive(Debug, Serialize, Clone)]
pub struct PdfAValidationResult {
    pub compliant: bool,
    pub conformance_level: Option<String>,
    pub error_count: usize,
    pub warning_count: usize,
    pub issues: Vec<PdfAIssue>,
}

#[derive(Debug, Serialize, Clone)]
pub struct PdfAIssue {
    pub rule: String,
    pub severity: String,
    pub message: String,
    pub location: Option<String>,
}

/// What the SDK's PDF/A pipeline repaired on the way through, flattened for the
/// wire.
///
/// The engine's `PdfAConvertReport` carries four nested sub-reports and derives
/// no `Serialize`, so it cannot cross the IPC boundary as it stands. Flattening
/// it here rather than asking the engine for serde keeps the editor out of the
/// engine's API surface, and lets this side name the fields the panel actually
/// shows.
///
/// A report describes attempted repairs. It is not a conformance verdict — that
/// is `PdfAConvertResult::validation`.
#[derive(Debug, Serialize, Clone)]
pub struct PdfAConvertReportDto {
    pub page_count: usize,
    pub text_streams_repositioned: usize,
    pub output_intent_added: bool,
    pub page_tree_repaired: bool,
    pub fonts_inspected: usize,
    pub fonts_non_embedded: usize,
    pub fonts_embedded: usize,
    /// `"name: reason"` per font that could not be embedded.
    pub fonts_failed: Vec<String>,
    pub encryption_removed: bool,
    pub js_actions_removed: usize,
    pub embedded_files_removed: usize,
    pub file_attachment_annotations_removed: usize,
    pub long_string_fixes: usize,
    pub programs_subsetted: usize,
    pub subset_bytes_saved: usize,
    /// Best-effort repairs the pipeline could not complete.
    pub warnings: Vec<String>,
}

impl From<&pdf_manip::pdfa::PdfAConvertReport> for PdfAConvertReportDto {
    fn from(report: &pdf_manip::pdfa::PdfAConvertReport) -> Self {
        let fonts = report.fonts.as_ref();
        Self {
            page_count: report.page_count,
            text_streams_repositioned: report.text_streams_repositioned,
            output_intent_added: report.output_intent_added,
            page_tree_repaired: report.page_tree_repaired,
            // `fonts: None` means the font step failed outright, which the
            // warnings already say. Zeroes here, never a silent omission.
            fonts_inspected: fonts.map_or(0, |f| f.fonts_inspected),
            fonts_non_embedded: fonts.map_or(0, |f| f.non_embedded_found),
            fonts_embedded: fonts.map_or(0, |f| f.fonts_embedded),
            fonts_failed: fonts.map_or_else(Vec::new, |f| {
                f.failed
                    .iter()
                    .map(|(name, reason)| format!("{name}: {reason}"))
                    .collect()
            }),
            encryption_removed: report.cleanup.encryption_removed,
            js_actions_removed: report.cleanup.js_actions_removed,
            embedded_files_removed: report.cleanup.embedded_files_removed,
            file_attachment_annotations_removed: report
                .cleanup
                .file_attachment_annotations_removed,
            long_string_fixes: report.cleanup.long_string_fixes,
            programs_subsetted: report.subsets.programs_subsetted,
            subset_bytes_saved: report.subsets.bytes_saved,
            warnings: report.warnings.clone(),
        }
    }
}

/// The reply to "Save as PDF/A…": where the file went, what it cost, what the
/// pipeline repaired, and whether the result conforms.
#[derive(Debug, Serialize, Clone)]
pub struct PdfAConvertResult {
    pub validation: PdfAValidationResult,
    pub report: PdfAConvertReportDto,
    pub output_path: String,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub size_ratio: f64,
    pub elapsed_ms: u64,
}

/// A copy of the document for an OCR run outside the lock (see
/// [`OpenDocument::ocr_inputs`]).
pub struct OcrInputs {
    pub document: lopdf::Document,
    pub render: Arc<PdfDocument>,
    pub fingerprint: OcrFingerprint,
}

/// The document generation an OCR run started from, plus the render source
/// it read, so a change that landed meanwhile is noticed instead of being
/// overwritten by the run's copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrFingerprint {
    pdf_doc: usize,
    generation: u64,
}

/// How `OpenDocument::sign` begins its error when the certificate password is
/// wrong. The Sign panel matches on this prefix (`src/viewer/v3/signFailure.ts`)
/// to say so in the user's language, so the two change together.
pub const SIGN_WRONG_PASSWORD: &str = "Wrong password for the PKCS#12 certificate";

/// How `OpenDocument::sign` begins its error when the engine cannot use the
/// PKCS#12 file for any other reason; the engine's reason follows after `": "`.
/// Matched by the Sign panel like `SIGN_WRONG_PASSWORD`.
pub const SIGN_CERTIFICATE_UNUSABLE: &str = "This PKCS#12 certificate cannot be used";

/// The Sign panel's message for a PKCS#12 file the engine did not load.
///
/// It used to be "Failed to load PKCS#12 certificate: PKCS#12 load error: ..."
/// for every cause, which the panel showed as one undifferentiated failure: a
/// certificate with a MAC the engine does not implement read the same as a
/// mistyped password. A failed MAC check is the wrong password (the MAC key is
/// derived from it); anything else carries the engine's own reason, unwrapped.
fn pkcs12_failure_message(error: pdf_sign::signer::SignError) -> String {
    use pdf_sign::signer::SignError;
    match error {
        SignError::Pkcs12Load(reason) if reason.starts_with("MAC verification failed") => {
            format!("{SIGN_WRONG_PASSWORD} (the PKCS#12 MAC does not verify)")
        }
        SignError::Pkcs12Load(reason) => format!("{SIGN_CERTIFICATE_UNUSABLE}: {reason}"),
        other => format!("{SIGN_CERTIFICATE_UNUSABLE}: {other}"),
    }
}

/// Wraps a `pdf_engine::PdfDocument` and a `lopdf::Document` for mutation operations.
pub struct OpenDocument {
    /// Read-only PDF handle for rendering, text extraction, compliance checking.
    pub pdf_doc: Arc<PdfDocument>,
    /// Render source. The SDK re-flattens XFA documents on *every* render call
    /// (`open_flattened_xfa_for_render`), which costs ~100ms+ per render on real
    /// XFA forms. We pay that flatten once here instead; non-XFA documents share
    /// the same Arc as `pdf_doc`.
    render_doc: Arc<PdfDocument>,
    /// Mutable PDF handle for forms, annotations, manipulation, signing.
    pub lopdf_doc: lopdf::Document,
    /// Raw PDF bytes (kept for re-parsing after mutation).
    pub raw_bytes: Vec<u8>,
    /// Whether the document has unsaved changes.
    pub modified: bool,
    /// Bumped by every change to the document, saved or not. An OCR run
    /// started from one generation may only land on that same generation.
    generation: u64,
    /// The bytes of the last revision read from or written to disk, kept only
    /// when that revision carries a signature (an author signature or Reader
    /// usage rights). A save then appends an incremental update to exactly
    /// these bytes, so the ranges the signatures were computed over stay
    /// byte-for-byte what was signed (J-19, J-64). `None` for an unsigned
    /// document, which is rewritten whole as before.
    signed_revision: Option<Vec<u8>>,
    /// An operation ran whose whole point is that the old content is gone:
    /// redaction, metadata removal. An incremental update would keep the old
    /// revision in the file, so the next save must be a full rewrite with the
    /// unreferenced objects pruned — and a signed document cannot have one
    /// without losing its signatures, so that save is refused (see
    /// [`SIGNED_NEEDS_FULL_REWRITE`]).
    requires_full_rewrite: bool,
    /// Permissions of an encrypted document for this session.
    pub access: DocumentAccess,
    /// Content-stream text runs per page, valid until the next mutation.
    runs_cache: PageCache<Vec<pdf_manip::text_run::TextRun>>,
    /// Rendered text spans per page, valid until the next mutation.
    spans_cache: PageCache<Vec<TextSpanInfo>>,
    /// Undo/redo steps of this document (J-85); see [`Self::edit`].
    history: crate::history::History<DocSnapshot>,
    /// Identity of the current content. Every change gets a new one; undo and
    /// redo put an earlier one back. `modified` is "differs from the saved
    /// identity", so undoing back to what was saved is clean again.
    state_id: u64,
    next_state_id: u64,
    saved_state_id: Option<u64>,
    /// Whether this document's scripts may run. Closed until the user allows
    /// them (script_consent.rs); not part of an undo snapshot.
    scripts: crate::script_consent::ScriptGuard,
    /// SHA-256 of the file as opened, the key a script choice is remembered by.
    content_hash: String,
}

/// What an undo step restores: the editable document and the session facts
/// an edit can change (decrypting changes `access`).
pub(crate) struct DocSnapshot {
    lopdf_doc: lopdf::Document,
    access: DocumentAccess,
    state_id: u64,
    requires_full_rewrite: bool,
    /// Only kept for a signed document, and only used when the current state
    /// has lost it (an edit that replaced the whole document, XFA flatten).
    signed_revision: Option<Vec<u8>>,
}

/// Per-page memo, thrown away whole on any mutation.
///
/// Locating a text run means decoding the page's content stream and walking it;
/// extracting spans means interpreting the page through the rendering engine.
/// Neither result was kept, so a commit that changed text, size and weight paid
/// for three of them, and the viewer paid for another every time the page's
/// spans were re-read after the edit.
///
/// Invalidation is all-or-nothing on purpose. A commit touches one page and
/// re-extracting one page costs milliseconds; per-page invalidation would need
/// every mutation in this file to report which pages it touched, and a mutation
/// that forgot would serve stale text with no visible symptom.
#[derive(Default)]
struct PageCache<T> {
    entries: std::collections::HashMap<u32, Arc<T>>,
    #[cfg(test)]
    hits: std::cell::Cell<u32>,
    #[cfg(test)]
    misses: std::cell::Cell<u32>,
}

impl<T> PageCache<T> {
    fn get(&self, page: u32) -> Option<Arc<T>> {
        let found = self.entries.get(&page).map(Arc::clone);
        #[cfg(test)]
        if found.is_some() {
            self.hits.set(self.hits.get() + 1);
        } else {
            self.misses.set(self.misses.get() + 1);
        }
        found
    }

    fn put(&mut self, page: u32, value: T) -> Arc<T> {
        let shared = Arc::new(value);
        self.entries.insert(page, Arc::clone(&shared));
        shared
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

// Render snapshots cross thread boundaries (renders run off the state mutex).
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PdfDocument>();
};

/// The compliance verdict for one parsed document at one level, as the panel
/// shows it. Shared by "Check this document" and by the conversion, which
/// validates the bytes it wrote at the level that was asked for rather than the
/// level the fresh XMP happens to declare.
fn pdfa_validation_result(doc: &PdfDocument, level: PdfALevel) -> PdfAValidationResult {
    let report: ComplianceReport = pdf_compliance::validate_pdfa(doc.pdf(), level);

    PdfAValidationResult {
        compliant: report.is_compliant(),
        conformance_level: report
            .pdfa_level
            .map(|l| format!("PDF/A-{}{}", l.part(), l.conformance())),
        error_count: report.error_count(),
        warning_count: report.warning_count(),
        issues: report
            .issues
            .iter()
            .map(|issue| PdfAIssue {
                rule: issue.rule.clone(),
                severity: match issue.severity {
                    Severity::Error => "error".to_string(),
                    Severity::Warning => "warning".to_string(),
                    Severity::Info => "info".to_string(),
                },
                message: issue.message.clone(),
                location: issue.location.clone(),
            })
            .collect(),
    }
}

/// The conformance the converter takes, for a level the editor accepts.
///
/// The engine's XMP writer covers parts 1 to 3. The five-pass route this
/// replaced mapped everything else onto A2b without saying so, which meant a
/// caller who asked for PDF/A-4 got an A2b file whose metadata claimed A2b and
/// no indication that the request had been changed. Refusing is the honest
/// answer; the panel offers 1b, 2b, 2u and 3b, so no reachable choice is lost.
fn pdfa_conformance_for(level: PdfALevel) -> Result<pdf_manip::pdfa::PdfAConformance, String> {
    use pdf_manip::pdfa::PdfAConformance;
    match level {
        PdfALevel::A1a => Ok(PdfAConformance::A1a),
        PdfALevel::A1b => Ok(PdfAConformance::A1b),
        PdfALevel::A2a => Ok(PdfAConformance::A2a),
        PdfALevel::A2b => Ok(PdfAConformance::A2b),
        PdfALevel::A2u => Ok(PdfAConformance::A2u),
        PdfALevel::A3a => Ok(PdfAConformance::A3a),
        PdfALevel::A3b => Ok(PdfAConformance::A3b),
        PdfALevel::A3u => Ok(PdfAConformance::A3u),
        _ => Err(
            "PDF/A-4 is not supported by the converter; choose 1b, 2a, 2b, 2u, 3a, 3b or 3u"
                .to_string(),
        ),
    }
}

/// Convert a (cloned) lopdf document to PDF/A and write it to `output_path`.
///
/// A free function, like the DOCX and XLSX exports, so the command can run it on
/// a worker thread with nothing but a cloned document: conversions took up to
/// 3.9 s on the route this replaced, and the UI thread must not hold the
/// document mutex for that long. By value rather than by reference — unlike the
/// DOCX export — because `save_to` writes the xref back into the document it
/// serializes, and this conversion must never do that to the one the user has
/// open.
///
/// The pipeline is `pdf_manip::pdfa::convert_bytes_with_report` — the same entry
/// point the SDK's own bindings ship, roughly forty repair steps in an order
/// that matters, and the route the published size and retention numbers were
/// measured on. The editor used to run five of those steps by hand.
pub fn convert_doc_to_pdfa(
    mut doc: lopdf::Document,
    level: &str,
    output_path: &str,
) -> Result<PdfAConvertResult, String> {
    let pdfa_level = parse_pdfa_level(level)?;
    let conformance = pdfa_conformance_for(pdfa_level)?;
    let started = std::time::Instant::now();

    // Serialized rather than read back from `raw_bytes`: this is the same route
    // `sync_after_mutation` takes, so unsaved edits and XFA dataset writes are
    // in the document that gets converted.
    let mut input = Vec::new();
    doc.save_to(&mut input)
        .map_err(|e| format!("Failed to serialize document: {e}"))?;

    let opts = pdf_manip::pdfa::PdfAConvertOptions {
        conformance,
        ..Default::default()
    };
    let (converted, report) = pdf_manip::pdfa::convert_bytes_with_report(&input, &opts)
        .map_err(|e| format!("PDF/A conversion failed: {e}"))?;

    // Replace, not truncate-and-write: a failure must leave the previous file whole (#925).
    crate::atomic_file::replace(Path::new(output_path), &converted)
        .map_err(|e| format!("Failed to save PDF/A document: {e}"))?;

    let input_bytes = input.len() as u64;
    let output_bytes = converted.len() as u64;

    // Validate what was written, not an in-memory document that resembles it.
    let written = PdfDocument::open(converted)
        .map_err(|e| format!("The PDF/A output could not be re-parsed: {e}"))?;

    Ok(PdfAConvertResult {
        validation: pdfa_validation_result(&written, pdfa_level),
        report: PdfAConvertReportDto::from(&report),
        output_path: output_path.to_string(),
        input_bytes,
        output_bytes,
        size_ratio: output_bytes as f64 / input_bytes.max(1) as f64,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Convert a (cloned) lopdf document to DOCX and write it to `output_path`.
///
/// A free function (not an `OpenDocument` method) so a heavy export can run on a
/// worker thread with just a cloned `lopdf::Document` — never holding the
/// document mutex or blocking the UI. See the async `convert_to_docx` command.
pub fn convert_doc_to_docx(doc: &lopdf::Document, output_path: &str) -> Result<(), String> {
    let bytes = pdf_docx::pdf_to_docx(doc).map_err(|e| format!("Failed to convert to DOCX: {e}"))?;
    write_export_bytes(
        &bytes,
        output_path,
        "DOCX",
        "The document may not contain extractable content.",
    )
}

/// Convert a (cloned) lopdf document to XLSX and write it to `output_path`.
pub fn convert_doc_to_xlsx(doc: &lopdf::Document, output_path: &str) -> Result<(), String> {
    let bytes = pdf_xlsx::pdf_to_xlsx(doc).map_err(|e| format!("Failed to convert to XLSX: {e}"))?;
    write_export_bytes(
        &bytes,
        output_path,
        "XLSX",
        "The document may not contain structured tables.",
    )
}

/// Convert a (cloned) lopdf document to PPTX and write it to `output_path`.
pub fn convert_doc_to_pptx(doc: &lopdf::Document, output_path: &str) -> Result<(), String> {
    let bytes = pdf_pptx::pdf_to_pptx(doc).map_err(|e| format!("Failed to convert to PPTX: {e}"))?;
    write_export_bytes(
        &bytes,
        output_path,
        "PPTX",
        "The document may not contain extractable content.",
    )
}

/// Validate non-empty conversion bytes and write them to `output_path`.
fn write_export_bytes(
    bytes: &[u8],
    output_path: &str,
    kind: &str,
    empty_hint: &str,
) -> Result<(), String> {
    write_export_bytes_with(bytes, output_path, kind, empty_hint, |file, bytes| {
        std::io::Write::write_all(file, bytes)
    })
}

/// [`write_export_bytes`] with the write itself injectable, so a test can fail it
/// halfway the way a full disk does.
fn write_export_bytes_with<W>(
    bytes: &[u8],
    output_path: &str,
    kind: &str,
    empty_hint: &str,
    write: W,
) -> Result<(), String>
where
    W: FnOnce(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
{
    if bytes.is_empty() {
        return Err(format!(
            "Conversion produced an empty {kind} file. {empty_hint}"
        ));
    }
    // Replace, not truncate-and-write (#925): `std::fs::write` empties the target first, so a
    // stall or failure after that left the user a 0-byte file where an export used to be.
    crate::atomic_file::replace_with_writer(Path::new(output_path), bytes, write)
        .map_err(|e| format!("Failed to save {kind} file: {e}"))?;
    let written =
        std::fs::metadata(output_path).map_err(|e| format!("Failed to verify {kind} output: {e}"))?;
    if written.len() == 0 {
        return Err(format!("Written {kind} file is empty (0 bytes)."));
    }
    Ok(())
}

/// Typed answers of [`OpenDocument::open_bytes_with_password`] and
/// [`OpenDocument::save_to`] for protected documents. The frontend matches the
/// leading code and shows its own (translated) text.
/// The typed refusal for printing a protected document whose permissions do
/// not allow it.
pub const PRINT_NOT_PERMITTED: &str = "print-not-permitted: this PDF's permissions do not allow \
     printing.";

pub const PASSWORD_REQUIRED: &str = "password-required: this PDF is protected with a password.";
pub const PASSWORD_INCORRECT: &str = "password-incorrect: that password does not open this PDF.";
pub const DOCUMENT_READ_ONLY: &str = "document-read-only: this PDF's permissions do not allow \
     changes. Open it with the owner password to save changes.";

/// Whether `password` is the owner password of the document `doc` was
/// decrypted from. lopdf drops `/Encrypt` from the trailer once it has
/// decrypted, so the check runs against a probe document holding the
/// encryption dictionary re-encoded from the state and the original `/ID`.
fn opened_as_owner(doc: &lopdf::Document, state: &lopdf::EncryptionState, password: &str) -> bool {
    let Ok(dict) = state.encode() else {
        return false;
    };
    let mut probe = lopdf::Document::new();
    if let Ok(id) = doc.trailer.get(b"ID") {
        probe.trailer.set("ID", id.clone());
    }
    let encrypt_id = probe.add_object(dict);
    probe.trailer.set("Encrypt", Object::Reference(encrypt_id));
    probe.authenticate_owner_password(password).is_ok()
}

fn document_access(doc: &lopdf::Document, password: &str) -> DocumentAccess {
    let Some(state) = doc.encryption_state.as_ref() else {
        return DocumentAccess::unrestricted();
    };
    if opened_as_owner(doc, state, password) {
        return DocumentAccess { encrypted: true, ..DocumentAccess::unrestricted() };
    }
    let p = state.permissions();
    let can_modify = p.contains(lopdf::Permissions::MODIFIABLE);
    let can_annotate = p.contains(lopdf::Permissions::ANNOTABLE);
    let can_fill_forms = p.contains(lopdf::Permissions::FILLABLE);
    DocumentAccess {
        encrypted: true,
        owner: false,
        can_print: p.contains(lopdf::Permissions::PRINTABLE),
        can_modify,
        can_copy: p.contains(lopdf::Permissions::COPYABLE),
        can_annotate,
        can_fill_forms,
        can_assemble: p.contains(lopdf::Permissions::ASSEMBLABLE),
        // Read-only means no change of any kind is permitted. Most protected
        // government forms forbid content changes and allow filling; those
        // stay savable, or filling them in would be impossible.
        read_only: !(can_modify || can_annotate || can_fill_forms),
    }
}

/// The typed refusal for an area redaction the engine did not carry out.
/// See the check in [`OpenDocument::redact_text`]; search redaction locates
/// text the way the renderer does and is not affected.
pub const REDACTION_INCOMPLETE: &str = "redaction-incomplete: the text under the box could not \
     be removed from this page, so nothing was changed. Redact it by searching for the text \
     instead.";

/// The typed refusal for redacting an XFA form. The page content of an XFA
/// form is a rendering; the form's own text lives in the XFA packet, which a
/// page redaction does not reach, so the redacted words would ship anyway
/// (J-65). Flattening first turns the form into page content the redactor can
/// remove, and drops the packet.
pub const XFA_REDACTION_NEEDS_FLATTEN: &str = "xfa-redaction-needs-flatten: this is an XFA \
     form, which keeps a second copy of its text that a redaction cannot reach. Flatten the \
     form first, then redact the flattened document.";

/// The typed refusal for saving a signed document over itself when its
/// changes cannot be appended. The frontend recognises the leading code.
pub const SIGNED_NEEDS_FULL_REWRITE: &str = "signed-document-needs-full-rewrite: this document is \
     signed, and the redaction removes content the signature covers. Saving it over the \
     original would break the signature. Save a copy without the signature instead.";

/// Whether any object is a signature dictionary: a `/ByteRange` beside a
/// `/Contents`. That covers author signatures, document timestamps and the
/// `/UR3` usage-rights signature alike — all of them are broken by a rewrite.
fn carries_signature(doc: &lopdf::Document) -> bool {
    doc.objects.values().any(|obj| match obj {
        Object::Dictionary(d) => d.has(b"ByteRange") && d.has(b"Contents"),
        _ => false,
    })
}

/// Mark every string in `object` (dictionary values, arrays and stream
/// dictionaries included) as hexadecimal, so its written length depends only
/// on its byte count.
fn hex_encode_strings(object: &mut Object) {
    match object {
        Object::String(_, format) => *format = lopdf::StringFormat::Hexadecimal,
        Object::Array(items) => items.iter_mut().for_each(hex_encode_strings),
        Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, v)| hex_encode_strings(v)),
        Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, v)| hex_encode_strings(v)),
        _ => {}
    }
}

/// A stable lower-case name for a block kind; the enum is non-exhaustive.
fn block_kind_name(kind: &pdf_engine::BlockKind) -> &'static str {
    use pdf_engine::BlockKind as K;
    match kind {
        K::Paragraph => "paragraph",
        K::Heading { .. } => "heading",
        _ => "other",
    }
}

/// Page-tree attributes a page may inherit from its ancestors (ISO 32000-2
/// §7.7.3.4). Moving a page to a new parent must take them along.
const INHERITABLE_PAGE_KEYS: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Put the pages in `new_order` (0-based indices, a permutation of all pages)
/// under the root `/Pages` node, in that order.
fn reorder_page_tree(doc: &mut lopdf::Document, new_order: &[u32]) -> Result<(), String> {
    let pages = doc.get_pages();
    let count = pages.len();
    let mut seen = vec![false; count];
    if new_order.len() != count
        || new_order.iter().any(|&i| (i as usize) >= count || std::mem::replace(&mut seen[i as usize], true))
    {
        return Err(format!(
            "Failed to reorder pages: the new order must name each of the {count} pages once"
        ));
    }
    let ids: Vec<ObjectId> = pages.values().copied().collect();
    let root_pages = doc
        .catalog()
        .and_then(|c| c.get(b"Pages"))
        .and_then(Object::as_reference)
        .map_err(|e| format!("Failed to reorder pages: no page tree ({e})"))?;

    for &id in &ids {
        // Resolve inherited attributes before the page leaves its parent.
        let mut inherited: Vec<(&[u8], Object)> = Vec::new();
        for key in INHERITABLE_PAGE_KEYS {
            let own = doc.get_dictionary(id).map(|d| d.has(key)).unwrap_or(false);
            if own {
                continue;
            }
            let mut parent = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Parent").ok()).and_then(|o| o.as_reference().ok());
            let mut guard = 0;
            while let Some(pid) = parent {
                guard += 1;
                if guard > 64 {
                    break;
                }
                let Ok(node) = doc.get_dictionary(pid) else { break };
                if let Ok(v) = node.get(key) {
                    inherited.push((key, v.clone()));
                    break;
                }
                parent = node.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
            }
        }
        let page = doc
            .get_dictionary_mut(id)
            .map_err(|e| format!("Failed to reorder pages: {e}"))?;
        for (key, value) in inherited {
            page.set(key, value);
        }
        page.set("Parent", Object::Reference(root_pages));
    }

    let kids: Vec<Object> = new_order.iter().map(|&i| Object::Reference(ids[i as usize])).collect();
    let root = doc
        .get_dictionary_mut(root_pages)
        .map_err(|e| format!("Failed to reorder pages: {e}"))?;
    root.set("Kids", Object::Array(kids));
    root.set("Count", Object::Integer(count as i64));
    Ok(())
}


/// Append the difference between `base` (the signed bytes on disk) and
/// `current` as an incremental update (ISO 32000-2 §7.5.6).
///
/// Every object of `current` that `base` does not hold identically is written
/// after the old `%%EOF`; nothing before it changes, so each signature's
/// `/ByteRange` still covers exactly the bytes that were signed. Objects that
/// were deleted are simply no longer referenced from the new revision.
fn incremental_update(base: &[u8], current: &lopdf::Document) -> Result<Vec<u8>, String> {
    let prev = lopdf::Document::load_mem(base)
        .map_err(|e| format!("Failed to save PDF: could not re-read the signed revision: {e}"))?;
    let mut inc = lopdf::IncrementalDocument::create_from(base.to_vec(), prev);
    let changed: Vec<(ObjectId, Object)> = current
        .objects
        .iter()
        .filter(|(id, obj)| inc.get_prev_documents().objects.get(*id) != Some(*obj))
        .map(|(id, obj)| (*id, obj.clone()))
        .collect();
    for (id, obj) in changed {
        inc.new_document.objects.insert(id, obj);
    }
    for key in [b"Root".as_ref(), b"Info".as_ref()] {
        if let Ok(value) = current.trailer.get(key) {
            inc.new_document.trailer.set(key, value.clone());
        }
    }
    inc.new_document.max_id = inc.new_document.max_id.max(current.max_id);
    let mut out = Vec::with_capacity(base.len() + 4096);
    inc.save_to(&mut out)
        .map_err(|e| format!("Failed to save PDF: could not append the incremental update: {e}"))?;
    Ok(out)
}

/// Remove every signature from the document: the signature fields' values,
/// the catalog's `/Perms` (usage rights, DocMDP) and the AcroForm
/// `/SigFlags`. The dictionaries themselves become unreferenced and are pruned
/// by the full rewrite that follows.
fn strip_signatures(doc: &mut lopdf::Document) {
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        let Ok(Object::Dictionary(dict)) = doc.get_object_mut(id) else {
            continue;
        };
        let is_sig_field = dict
            .get(b"FT")
            .ok()
            .and_then(|v| v.as_name().ok())
            .is_some_and(|n| n == b"Sig");
        if is_sig_field {
            dict.remove(b"V");
        }
        if dict.has(b"Fields") {
            dict.remove(b"SigFlags");
        }
        let is_catalog = dict
            .get(b"Type")
            .ok()
            .and_then(|v| v.as_name().ok())
            .is_some_and(|n| n == b"Catalog");
        if is_catalog {
            dict.remove(b"Perms");
        }
    }
}

impl OpenDocument {
    pub fn open(path: &str) -> Result<Self, String> {
        Self::open_with_password(path, None)
    }

    pub fn open_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        Self::open_bytes_with_password(bytes, None)
    }

    /// Open a document that may be password-protected.
    ///
    /// A document that needs a user password answers [`PASSWORD_REQUIRED`]
    /// when none is given and [`PASSWORD_INCORRECT`] when the one given does
    /// not open it, so the app can ask, and ask again, instead of showing a
    /// parser error. The password is used and dropped; it is never stored.
    pub fn open_with_password(path: &str, password: Option<&str>) -> Result<Self, String> {
        Self::open_checked(path, password, &OpenLimits::default()).map_err(|e| e.to_string())
    }

    pub fn open_bytes_with_password(bytes: Vec<u8>, password: Option<&str>) -> Result<Self, String> {
        Self::open_bytes_checked(bytes, password, &OpenLimits::default()).map_err(|e| e.to_string())
    }

    /// [`Self::open_with_password`], answering why it failed as an
    /// [`OpenError`] the app can explain (J-17), and refusing a file beyond
    /// `limits` before it is read (J-16).
    pub fn open_checked(path: &str, password: Option<&str>, limits: &OpenLimits) -> Result<Self, OpenError> {
        let raw_bytes = read_within_limits(path, limits)?;
        Self::open_bytes_checked(raw_bytes, password, limits).map_err(|e| e.scrubbed(path))
    }

    pub fn open_bytes_checked(
        bytes: Vec<u8>,
        password: Option<&str>,
        limits: &OpenLimits,
    ) -> Result<Self, OpenError> {
        if bytes.is_empty() {
            return Err(OpenError::new(OpenErrorCode::Empty, "the file is 0 bytes"));
        }
        if bytes.len() as u64 > limits.max_bytes {
            return Err(OpenError::new(
                OpenErrorCode::TooLarge,
                format!("the file is {} bytes; the limit is {}", bytes.len(), limits.max_bytes),
            ));
        }
        let password = password.filter(|p| !p.is_empty());
        let parsed = match password {
            None => PdfDocument::open(bytes.clone()),
            Some(pw) => PdfDocument::open_with_password(bytes.clone(), pw),
        };
        let pdf_doc = Arc::new(parsed.map_err(|e| classify_engine_error(&e, password.is_some(), &bytes))?);
        // Checked before the editing parser, which loads every object.
        let pages = pdf_doc.page_count();
        if pages > limits.max_pages {
            return Err(OpenError::new(
                OpenErrorCode::TooManyPages,
                format!("the document has {pages} pages; the limit is {}", limits.max_pages),
            ));
        }

        let lopdf_doc = match password {
            None => lopdf::Document::load_mem(&bytes),
            Some(pw) => lopdf::Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password(pw)),
        }
        .map_err(|e| classify_lopdf_error(&e))?;
        let access = document_access(&lopdf_doc, password.unwrap_or(""));

        let render_doc = Self::make_render_doc(&pdf_doc);
        let signed_revision = carries_signature(&lopdf_doc).then(|| bytes.clone());
        let content_hash = {
            use sha2::{Digest, Sha256};
            Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()
        };

        Ok(Self {
            pdf_doc,
            render_doc,
            lopdf_doc,
            raw_bytes: bytes,
            modified: false,
            generation: 0,
            signed_revision,
            requires_full_rewrite: false,
            access,
            runs_cache: PageCache::default(),
            spans_cache: PageCache::default(),
            history: crate::history::History::default(),
            state_id: 0,
            next_state_id: 0,
            saved_state_id: Some(0),
            scripts: crate::script_consent::ScriptGuard::closed(),
            content_hash,
        })
    }

    /// What the document's scripts are and whether they may run. Reads the
    /// document; runs nothing.
    pub fn form_scripts_status(&self) -> crate::script_consent::FormScriptsStatus {
        let s = crate::script_consent::scan_scripts(&self.lopdf_doc);
        crate::script_consent::FormScriptsStatus {
            javascript: s.javascript,
            formcalc: s.formcalc,
            acroform: s.acroform,
            total: s.total(),
            allowed: self.scripts.is_open(),
            content_hash: self.content_hash.clone(),
        }
    }

    /// Give or take back the permission to run this document's scripts. On a
    /// grant the document's initial scripts run once (see
    /// [`Self::run_granted_scripts`]); a refusal changes nothing in the file.
    pub fn set_scripts_allowed(
        &mut self,
        allowed: bool,
    ) -> Result<crate::script_consent::FormScriptsRunReport, String> {
        if !allowed {
            self.scripts.revoke();
            return Ok(crate::script_consent::FormScriptsRunReport::default());
        }
        let was_open = self.scripts.is_open();
        self.scripts.grant();
        if was_open {
            return Ok(crate::script_consent::FormScriptsRunReport::default());
        }
        self.run_granted_scripts()
    }

    /// The scripts that run once, the moment permission is given: the form's
    /// initialize / docReady / calculate events. Every engine entry that
    /// executes a script is called from behind `self.scripts` (see
    /// `script_entry_points_sit_behind_the_guard`).
    ///
    /// Here: the XFA open lifecycle (docReady, calculate) runs once for an XFA
    /// form, and the AcroForm calculations run once for any other, so a total the
    /// file stores stale is recomputed the moment the user agrees.
    fn run_granted_scripts(&mut self) -> Result<crate::script_consent::FormScriptsRunReport, String> {
        #[cfg(feature = "xfa-interactive")]
        {
            if pdf_engine::xfa::has_xfa(&self.pdf_doc) {
                let mut buf = Vec::new();
                self.lopdf_doc
                    .save_to(&mut buf)
                    .map_err(|e| format!("Could not serialize the XFA document: {e}"))?;
                let values = |s: &pdf_engine::xfa::XfaSession| -> Vec<(String, String)> {
                    s.fields().iter().map(XfaFieldDto::from).map(|f| (f.name, f.value)).collect()
                };
                let stored = pdf_engine::xfa::XfaSession::open(&buf)
                    .map_err(|e| format!("The XFA form could not be opened: {e}"))?;
                let before = values(&stored);
                // The guard is open: this is the interactive open.
                let session = self.xfa_session()?;
                let after = values(&session);
                // A script that hit its time limit may already have written a
                // value; the engine keeps those writes. They are not a result the
                // user asked for, so a timed-out open leaves the document as it
                // was and opening a form then closing it does not offer to save.
                let timed_out = xfa_script_errors(&session).iter().any(|e| e.kind == "timeout");
                let fields_changed = if timed_out {
                    0
                } else {
                    before.iter().zip(&after).filter(|(b, a)| b != a).count()
                };
                if fields_changed > 0 {
                    session
                        .write_into_document(&mut self.lopdf_doc)
                        .map_err(|e| format!("Could not write the XFA value: {e}"))?;
                    self.sync_after_mutation()?;
                }
                let failed = xfa_script_errors(&session)
                    .into_iter()
                    .map(|e| crate::script_consent::FormScriptFailure { name: e.script_id, message: e.kind })
                    .collect();
                return Ok(crate::script_consent::FormScriptsRunReport { ran: true, fields_changed, failed });
            }
        }
        // An AcroForm: its calculations run once over the form.
        let report = self.recalculate_forms();
        for failure in &report.failed {
            crate::applog(&format!(
                "form calculation failed for '{}': {}",
                failure.name, failure.message
            ));
        }
        let fields_changed = report.updated.len();
        if fields_changed > 0 {
            self.sync_after_mutation()?;
        }
        let failed = report
            .failed
            .iter()
            .map(|f| crate::script_consent::FormScriptFailure { name: f.name.clone(), message: f.message.clone() })
            .collect();
        Ok(crate::script_consent::FormScriptsRunReport { ran: true, fields_changed, failed })
    }

    /// The document as a save would write it now, for the recovery copy
    /// (`recovery.rs`): appended to the signed revision when signed, encrypted
    /// with its own state when protected. Nothing is written and nothing is
    /// marked saved.
    pub fn recovery_bytes(&mut self) -> Result<Vec<u8>, String> {
        match (&self.signed_revision, self.requires_full_rewrite) {
            (Some(base), false) => incremental_update(base, &self.lopdf_doc),
            _ => self.serialize_full(),
        }
    }

    /// The document as it is now, unsaved changes included, as the bytes of a
    /// PDF to hand to the system's print path (J-34).
    ///
    /// Until 1.0.1 Print called `window.print()`, which prints the webview —
    /// the toolbar and the canvas, not the document — or, in the old shell,
    /// opened the file on disk in another viewer, without the changes made
    /// since the last save. An XFA form prints as it is shown: flattened.
    /// The copy is plaintext; the caller keeps it in the app's own cache.
    pub fn print_copy(&self) -> Result<Vec<u8>, String> {
        if self.access.encrypted && !self.access.owner && !self.access.can_print {
            return Err(PRINT_NOT_PERMITTED.to_string());
        }
        if pdf_engine::xfa::has_xfa(&self.pdf_doc) {
            return pdf_engine::xfa::flatten(&self.pdf_doc)
                .map_err(|e| format!("Failed to prepare the form for printing: {e}"));
        }
        let mut copy = self.lopdf_doc.clone();
        copy.encryption_state = None;
        let mut bytes = Vec::new();
        copy.save_to(&mut bytes)
            .map_err(|e| format!("Failed to prepare the document for printing: {e}"))?;
        Ok(bytes)
    }

    /// What an OCR run works on, taken under the document lock so the run
    /// itself can go without it: a copy of the editable document, the render
    /// source, and a fingerprint to check on the way back that nothing else
    /// changed the document meanwhile (J-60).
    ///
    /// Refused for a signed document -- a text layer changes the page content
    /// the signature covers -- and for one whose permissions forbid changes.
    pub fn ocr_inputs(&self) -> Result<OcrInputs, String> {
        if self.is_signed() {
            return Err(crate::ocr::ERR_SIGNED.to_string());
        }
        if self.access.encrypted && !self.access.owner && !self.access.can_modify {
            return Err(crate::ocr::ERR_NOT_PERMITTED.to_string());
        }
        Ok(OcrInputs {
            document: self.lopdf_doc.clone(),
            render: Arc::clone(&self.pdf_doc),
            fingerprint: self.ocr_fingerprint(),
        })
    }

    /// Names this state of this document: it changes with every edit and with
    /// every reload. A cached result made from the document is valid only for
    /// the key it was made under.
    pub fn revision_key(&self) -> (usize, u64) {
        (Arc::as_ptr(&self.pdf_doc) as usize, self.generation)
    }

    fn ocr_fingerprint(&self) -> OcrFingerprint {
        OcrFingerprint {
            pdf_doc: Arc::as_ptr(&self.pdf_doc) as usize,
            generation: self.generation,
        }
    }

    /// Put the document an OCR run produced in place of the current one, if
    /// the current one is still the one the run started from. The text layer
    /// is then part of the document: the next save writes it.
    pub fn apply_ocr_result(
        &mut self,
        document: lopdf::Document,
        fingerprint: OcrFingerprint,
    ) -> Result<(), String> {
        if self.ocr_fingerprint() != fingerprint {
            return Err(crate::ocr::ERR_CHANGED.to_string());
        }
        self.lopdf_doc = document;
        self.sync_after_mutation()
    }

    /// Recognise the scanned pages among `pages` (1-based; empty is all) with
    /// `engine` and add the text layer, in one call. The app splits this in
    /// two around the lock (see `ocr_inputs`); tests and anything that already
    /// owns the document use this.
    pub fn add_ocr_text_layer<E: pdf_ocr::OcrEngine>(
        &mut self,
        engine: &E,
        pages: &[u32],
        language: &str,
    ) -> Result<crate::ocr::OcrTextLayerReport, String> {
        let OcrInputs { mut document, render, fingerprint } = self.ocr_inputs()?;
        let report = crate::ocr::add_text_layer(&mut document, &render, engine, pages, language, &|_, _| {})?;
        if report.pages_recognised > 0 {
            self.apply_ocr_result(document, fingerprint)?;
        }
        Ok(report)
    }

    /// Whether the revision on disk carries a signature, so that a save
    /// appends to it instead of rewriting it.
    pub fn is_signed(&self) -> bool {
        self.signed_revision.is_some()
    }

    /// Build the render source for a freshly parsed document: XFA documents are
    /// flattened once so per-render flattening inside the SDK is skipped; any
    /// flatten failure falls back to the canonical document (the SDK then keeps
    /// its own per-render fallback behaviour).
    fn make_render_doc(pdf_doc: &Arc<PdfDocument>) -> Arc<PdfDocument> {
        if !pdf_engine::xfa::has_xfa(pdf_doc) {
            return Arc::clone(pdf_doc);
        }
        let flattened = match pdf_engine::xfa::flatten(pdf_doc) {
            Ok(bytes) => bytes,
            Err(_) => return Arc::clone(pdf_doc),
        };
        match PdfDocument::open(flattened) {
            Ok(flat) => Arc::new(flat),
            Err(_) => Arc::clone(pdf_doc),
        }
    }

    /// Page count as the editor's open path sees it.
    ///
    /// Named here rather than reached through `pdf_doc` so the golden
    /// round-trip gate (src-tauri/tests/golden_roundtrip.rs) does not have to
    /// depend on the SDK crate to count pages.
    pub fn page_count(&self) -> usize {
        self.pdf_doc.page_count()
    }

    /// Cheap clone of the render source for lock-free rendering on another thread.
    pub fn render_snapshot(&self) -> Arc<PdfDocument> {
        Arc::clone(&self.render_doc)
    }

    #[cfg(test)]
    fn render_doc_page_count(&self) -> usize {
        self.render_doc.page_count()
    }

    pub fn flatten_xfa(&mut self) -> Result<(), String> {
        if !pdf_engine::xfa::has_xfa(&self.pdf_doc) {
            return Err("This document has no active XFA template to convert.".to_string());
        }

        let flattened = pdf_engine::xfa::flatten(&self.pdf_doc)
            .map_err(|e| format!("Converting XFA to a static PDF failed: {e}"))?;
        let mut replacement = Self::open_bytes(flattened)?;
        // The flattened document continues this one's session: its history,
        // so the flatten itself can be undone, and its identities.
        replacement.history = std::mem::take(&mut self.history);
        replacement.next_state_id = self.next_state_id;
        replacement.saved_state_id = self.saved_state_id;
        *self = replacement;
        self.mark_mutated();
        Ok(())
    }

    // ── XFA form fill (Phase 1) ───────────────────────────────────────
    //
    // The editor drives `pdf_engine::xfa::XfaSession` directly — the same engine
    // layer the flatten path uses — rather than the higher-level
    // `pdfluent::PdfDocument` wrapper, because `OpenDocument` already holds the
    // `lopdf::Document` that `write_into_document` needs. No reflow, no event
    // scripts: geometry stays that of the opened document (Phase 0 layout).
    //
    // The session is built fresh per call and never stored on `OpenDocument`:
    // `XfaSession` holds a `dyn XfaJsRuntime` and is therefore `!Send`, while
    // `OpenDocument` lives behind the `AppState` mutex and must stay `Send`. The
    // transient session is cheap relative to a fill round-trip, and rebuilding
    // from the current `lopdf_doc` keeps accumulated edits (each write persists
    // into that document's datasets packet before the session is dropped).

    /// Open a transient XFA session over the current document state. Serializing
    /// the live `lopdf_doc` (the same non-destructive `save_to` `sync_after_mutation`
    /// uses) means accumulated datasets edits are included, so sequential fills
    /// build on each other without storing the `!Send` session.
    fn xfa_session(&mut self) -> Result<pdf_engine::xfa::XfaSession, String> {
        let mut buf = Vec::new();
        self.lopdf_doc
            .save_to(&mut buf)
            .map_err(|e| format!("Could not serialize the XFA document: {e}"))?;
        // With the commit loop compiled in, open through the interactive
        // lifecycle (docReady, calculate) so a reopened form shows its
        // calculated totals the way a viewer does. A script's result is
        // recomputed on open, not stored: only the typed values are in the
        // datasets packet.
        //
        // The lifecycle scripts are the document's code, so they run only once
        // the user has allowed them (script_consent.rs): until then the form
        // opens with its stored values, as in a build without the loop.
        #[cfg(feature = "xfa-interactive")]
        let session = if self
            .scripts
            .check(crate::script_consent::ScriptKind::XfaJavaScript)
            .is_ok()
        {
            pdf_engine::xfa::XfaSession::open_interactive(&buf)
        } else {
            pdf_engine::xfa::XfaSession::open(&buf)
        };
        #[cfg(not(feature = "xfa-interactive"))]
        let session = pdf_engine::xfa::XfaSession::open(&buf);
        session.map_err(|e| format!("The XFA form could not be opened: {e}"))
    }

    /// The XFA form model: layout page count plus one entry per logical field
    /// (radio groups fold their member widgets into a single field), with values,
    /// flags, options and per-widget geometry, read from the current document.
    pub fn xfa_form_model(&mut self) -> Result<XfaFormModelDto, String> {
        let session = self.xfa_session()?;
        Ok(XfaFormModelDto {
            page_count: session.page_count(),
            fields: session.fields().iter().map(XfaFieldDto::from).collect(),
            unsupported_scripts: xfa_unsupported_scripts(&session),
            script_errors: xfa_script_errors(&session),
        })
    }

    /// Set one XFA field value. Writes through to the bound `datasets` node in
    /// `lopdf_doc` so a subsequent `save_to` produces a PDF Adobe reopens with
    /// the value. The rendered (flattened) layout is intentionally NOT recomputed
    /// — Phase 1 has no reflow — so the page bitmaps stay as opened and the
    /// overlay inputs remain the visual truth for edited values.
    pub fn set_xfa_field_value(&mut self, request: &XfaWriteRequest) -> Result<(), String> {
        let mut session = self.xfa_session()?;
        let (name, value) = xfa_request_parts(request);
        session
            .set_value(name, value)
            .map_err(|e| xfa_commit_error(name, &e))?;
        session
            .write_into_document(&mut self.lopdf_doc)
            .map_err(|e| format!("Could not write the XFA value: {e}"))?;
        self.mark_mutated();
        Ok(())
    }

    /// Phase 2 interactive commit. Prefers the SDK commit loop
    /// (`XfaSession::commit_value`: change/click + calculate scripts → re-layout
    /// → presence changes) over the static Phase 1 value write, and returns the
    /// commit outcome together with the refreshed field model so the overlay can
    /// update revealed/hidden fields in a single round trip. The re-layout is
    /// mirrored into the rendered pages via `sync_after_mutation`.
    ///
    /// When the `xfa-interactive` feature is not compiled in (e.g. an SDK build
    /// without the Phase 2 commit loop), this degrades to the Phase 1 static
    /// value write and reports `interactive=false` with no presence changes.
    pub fn commit_xfa_field_value(
        &mut self,
        request: &XfaWriteRequest,
    ) -> Result<XfaCommitResultDto, String> {
        // The commit loop executes the form's change/click/calculate scripts.
        // Without the user's permission the value is written statically, the
        // same as a build without the loop.
        #[cfg(feature = "xfa-interactive")]
        if self
            .scripts
            .check(crate::script_consent::ScriptKind::XfaJavaScript)
            .is_ok()
        {
            let mut session = self.xfa_session()?;
            let (name, value) = xfa_request_parts(request);
            let outcome = session
                .commit_value(name, value)
                .map_err(|e| xfa_commit_error(name, &e))?;
            session
                .write_into_document(&mut self.lopdf_doc)
                .map_err(|e| format!("Could not write the XFA value: {e}"))?;
            // Snapshot the post-commit model (revealed/hidden fields, new
            // geometry) before the session is dropped.
            let model = XfaFormModelDto {
                page_count: session.page_count(),
                fields: session.fields().iter().map(XfaFieldDto::from).collect(),
                unsupported_scripts: xfa_unsupported_scripts(&session),
            script_errors: xfa_script_errors(&session),
            };
            let presence_changes = outcome
                .presence_changes
                .iter()
                .map(|pc| XfaPresenceChangeDto {
                    name: pc.name.clone(),
                    before: format!("{:?}", pc.before).to_lowercase(),
                    after: format!("{:?}", pc.after).to_lowercase(),
                })
                .collect();
            // Re-layout changed the document: re-parse + re-flatten so the
            // rendered pages reflect the new datasets and page count.
            self.sync_after_mutation()?;
            return Ok(XfaCommitResultDto {
                raw_value: outcome.set.raw_value,
                persisted_to_datasets: outcome.set.persisted_to_datasets,
                interactive: outcome.interactive,
                scripts_executed: outcome.scripts_executed,
                page_count_before: outcome.page_count_before,
                page_count_after: outcome.page_count_after,
                presence_changes,
                model,
            });
        }
        // Static value write, no scripts, no reflow: a build without the
        // commit loop, or a document whose scripts the user has not allowed.
        {
            let mut session = self.xfa_session()?;
            let (name, value) = xfa_request_parts(request);
            let outcome = session
                .set_value(name, value)
                .map_err(|e| xfa_commit_error(name, &e))?;
            session
                .write_into_document(&mut self.lopdf_doc)
                .map_err(|e| format!("Could not write the XFA value: {e}"))?;
            let page_count = session.page_count();
            let model = XfaFormModelDto {
                page_count,
                fields: session.fields().iter().map(XfaFieldDto::from).collect(),
                unsupported_scripts: xfa_unsupported_scripts(&session),
            script_errors: xfa_script_errors(&session),
            };
            self.mark_mutated();
            Ok(XfaCommitResultDto {
                raw_value: outcome.raw_value,
                persisted_to_datasets: outcome.persisted_to_datasets,
                interactive: false,
                scripts_executed: 0,
                page_count_before: page_count,
                page_count_after: page_count,
                presence_changes: Vec::new(),
                model,
            })
        }
    }

    pub fn document_info(&self) -> DocumentInfo {
        let info = self.pdf_doc.info();

        // Detect XFA before reading page count: dynamic XFA shell PDFs have only
        // 1 page in pdf_doc but render_doc (the pre-flattened layout) contains the
        // full rendered page set.  We must pick the right source first.
        let xfa_detected = (|| -> Option<bool> {
            let root_ref = self
                .lopdf_doc
                .trailer
                .get(b"Root")
                .ok()?
                .as_reference()
                .ok()?;
            let catalog = self.lopdf_doc.get_object(root_ref).ok()?.as_dict().ok()?;
            let acro_obj = catalog.get(b"AcroForm").ok()?;
            let acro_form = if let Ok(r) = acro_obj.as_reference() {
                self.lopdf_doc.get_object(r).ok()?.as_dict().ok()?
            } else {
                acro_obj.as_dict().ok()?
            };
            Some(acro_form.has(b"XFA"))
        })()
        .unwrap_or(false);

        // For XFA documents use the pre-flattened render_doc as the authoritative
        // page source.  For normal PDFs and AcroForms, render_doc == pdf_doc.
        let page_src: &PdfDocument = if xfa_detected {
            &self.render_doc
        } else {
            &self.pdf_doc
        };

        let page_count = page_src.page_count();
        let mut pages = Vec::with_capacity(page_count);

        for i in 0..page_count {
            if let Ok(geom) = page_src.page_geometry(i) {
                pages.push(PageInfo {
                    index: i as u32,
                    width_pt: geom.media_box.width(),
                    height_pt: geom.media_box.height(),
                    view_box: page_view_box(&geom),
                    rotation: geom.rotation.degrees(),
                });
            }
        }

        let form_type = {
            let form_result = pdf_forms::parse_acroform(self.pdf_doc.pdf());
            match form_result {
                Some(_) => "acro_form".to_string(),
                None => "none".to_string(),
            }
        };

        let mut active_content = self.scan_active_content();
        if xfa_detected {
            active_content.has_xfa = true;
            active_content.mark("xfa");
        }

        let xfa_notice = if xfa_detected {
            Some(
                "XFA document: all pages are shown read-only. \
                 Convert to a standard PDF to edit and search."
                    .to_string(),
            )
        } else {
            None
        };

        DocumentInfo {
            page_count: page_count as u32,
            pages,
            title: info.title,
            author: info.author,
            form_type,
            xfa_detected,
            xfa_notice,
            active_content,
            access: self.access.clone(),
            session_id: None,
        }
    }

    fn scan_active_content(&self) -> ActiveContentInfo {
        let mut info = ActiveContentInfo::default();
        let mut visited = HashSet::<ObjectId>::new();

        self.scan_active_dictionary(&self.lopdf_doc.trailer, &mut info, &mut visited, 0);
        for (id, object) in &self.lopdf_doc.objects {
            visited.insert(*id);
            self.scan_active_object(object, &mut info, &mut visited, 0);
        }

        info
    }

    fn scan_active_object(
        &self,
        object: &Object,
        info: &mut ActiveContentInfo,
        visited: &mut HashSet<ObjectId>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }

        match object {
            Object::Array(items) => {
                for item in items {
                    self.scan_active_object(item, info, visited, depth + 1);
                }
            }
            Object::Dictionary(dict) => {
                self.scan_active_dictionary(dict, info, visited, depth + 1);
            }
            Object::Stream(stream) => {
                self.scan_active_dictionary(&stream.dict, info, visited, depth + 1);
            }
            Object::Reference(id) if visited.insert(*id) => {
                if let Ok(referenced) = self.lopdf_doc.get_object(*id) {
                    self.scan_active_object(referenced, info, visited, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn scan_active_dictionary(
        &self,
        dict: &Dictionary,
        info: &mut ActiveContentInfo,
        visited: &mut HashSet<ObjectId>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }

        for (key, value) in dict.iter() {
            match key.as_slice() {
                b"JavaScript" | b"JS" => {
                    info.has_javascript = true;
                    info.mark("javascript");
                }
                b"OpenAction" => {
                    info.has_open_action = true;
                    info.mark("open-action");
                }
                b"AA" => {
                    info.has_additional_actions = true;
                    info.mark("additional-actions");
                }
                b"Launch" => {
                    info.has_launch_actions = true;
                    info.mark("launch");
                }
                b"SubmitForm" => {
                    info.has_submit_form = true;
                    info.mark("submit-form");
                }
                b"URI" => {
                    info.has_uri_actions = true;
                    info.mark("uri");
                }
                b"XFA" => {
                    info.has_xfa = true;
                    info.mark("xfa");
                }
                b"S" => {
                    if let Object::Name(name) = value {
                        self.scan_action_name(name, info);
                    }
                }
                _ => {}
            }

            self.scan_active_object(value, info, visited, depth + 1);
        }
    }

    fn scan_action_name(&self, name: &[u8], info: &mut ActiveContentInfo) {
        match name {
            b"JavaScript" => {
                info.has_javascript = true;
                info.mark("javascript");
            }
            b"Launch" => {
                info.has_launch_actions = true;
                info.mark("launch");
            }
            b"SubmitForm" => {
                info.has_submit_form = true;
                info.mark("submit-form");
            }
            b"URI" => {
                info.has_uri_actions = true;
                info.mark("uri");
            }
            _ => {}
        }
    }

    pub fn render_page(&self, page_index: u32, scale: f32) -> Result<RenderedPage, String> {
        let dpi = (scale * 72.0) as f64;
        let options = RenderOptions {
            dpi,
            render_annotations: true,
            ..Default::default()
        };

        let rendered = self
            .render_doc
            .render_page(page_index as usize, &options)
            .map_err(|e| format!("Failed to render page {page_index}: {e}"))?;

        encode_rendered_page(page_index, &rendered)
    }

    pub fn render_thumbnail(&self, page_index: u32) -> Result<RenderedPage, String> {
        let options = ThumbnailOptions { max_dimension: 280 };

        let rendered = self
            .render_doc
            .thumbnail(page_index as usize, &options)
            .map_err(|e| format!("Failed to render thumbnail {page_index}: {e}"))?;

        encode_rendered_page(page_index, &rendered)
    }

    #[allow(dead_code)]
    pub fn extract_page_text(&self, page_index: u32) -> Result<String, String> {
        self.pdf_doc
            .extract_text(page_index as usize)
            .map_err(|e| format!("Failed to extract text from page {page_index}: {e}"))
    }

    /// Extract all annotation metadata from a single page (0-based index).
    ///
    /// Uses pdf-annot to parse annotation dictionaries directly from the PDF.
    /// Returns PDF-coordinate rects (origin bottom-left, y increases upward).
    pub fn get_page_annotations(&self, page_index: u32) -> Vec<AnnotationInfo> {
        let pages = self.pdf_doc.pdf().pages();
        let page = match pages.get(page_index as usize) {
            Some(p) => p,
            None => return Vec::new(),
        };
        let annots = PdfAnnotation::from_page(page);
        annots
            .iter()
            .enumerate()
            .map(|(i, annot)| {
                let rect = annot
                    .rect()
                    .map(|r| AnnotationRectInfo {
                        x: r.x0,
                        y: r.y0,
                        width: (r.x1 - r.x0).abs(),
                        height: (r.y1 - r.y0).abs(),
                    })
                    .unwrap_or(AnnotationRectInfo {
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                    });

                let annotation_type = match annot.annotation_type() {
                    PdfAnnotationType::Text => "text",
                    PdfAnnotationType::Highlight => "highlight",
                    PdfAnnotationType::Underline => "underline",
                    PdfAnnotationType::StrikeOut => "strikeout",
                    PdfAnnotationType::Squiggly => "squiggly",
                    PdfAnnotationType::Ink => "ink",
                    PdfAnnotationType::Line => "line",
                    PdfAnnotationType::Square => "square",
                    PdfAnnotationType::Circle => "circle",
                    PdfAnnotationType::Polygon => "polygon",
                    PdfAnnotationType::PolyLine => "polyline",
                    PdfAnnotationType::Stamp => "stamp",
                    PdfAnnotationType::FileAttachment => "file-attachment",
                    PdfAnnotationType::Sound => "sound",
                    PdfAnnotationType::Widget => "widget",
                    PdfAnnotationType::Watermark => "watermark",
                    PdfAnnotationType::FreeText => "freetext",
                    PdfAnnotationType::Redact => "redaction",
                    PdfAnnotationType::Link => "link",
                    PdfAnnotationType::Popup => "popup",
                    PdfAnnotationType::Caret => "caret",
                    _ => "unknown",
                };

                let color = annot.color().and_then(|c| match c {
                    AnnotColor::Rgb(r, g, b) => Some([r, g, b]),
                    AnnotColor::Gray(v) => Some([v, v, v]),
                    _ => None,
                });

                let id = format!("annot-p{page_index}-{i}");
                let name = self
                    .resolve_annotation_obj_id(&id)
                    .ok()
                    .and_then(|obj| self.lopdf_doc.get_object(obj).ok())
                    .and_then(|o| o.as_dict().ok())
                    .and_then(|d| d.get(b"Name").ok())
                    .and_then(|n| n.as_name().ok())
                    .map(|n| String::from_utf8_lossy(n).into_owned());
                AnnotationInfo {
                    id,
                    page_index,
                    annotation_type: annotation_type.to_string(),
                    rect,
                    contents: annot.contents(),
                    author: annot.author(),
                    color,
                    name,
                }
            })
            .collect()
    }

    /// Extract annotation metadata from all pages.
    pub fn get_all_annotations(&self) -> Vec<AnnotationInfo> {
        let page_count = self.pdf_doc.page_count();
        (0..page_count as u32)
            .flat_map(|i| self.get_page_annotations(i))
            .collect()
    }

    /// Extract positioned text spans for a single page.
    ///
    /// Returns one span per text run as extracted by the rendering engine.
    /// Coordinates are PDF user space (origin bottom-left, y increases upward).
    /// Width comes from real glyph advance data (WidthSource::Metric) when the
    /// font exposes hmtx/CFF metrics; falls back to `font_size * 0.5 * char_count`
    /// (WidthSource::Estimate) otherwise.  G1/G2 metadata fields are populated
    /// from the same extraction pass — no extra SDK call required.
    ///
    /// Memoised per page until the next mutation. This is the most-called
    /// command at open — once per page — and the viewer asks again for the
    /// current page after every commit and every time the reader navigates
    /// back to it. Interpreting the page again for an unchanged page was the
    /// whole cost.
    pub fn extract_page_text_spans(&mut self, page_index: u32) -> Result<Vec<TextSpanInfo>, String> {
        if let Some(cached) = self.spans_cache.get(page_index) {
            return Ok((*cached).clone());
        }

        let blocks = self
            .pdf_doc
            .extract_text_blocks(page_index as usize)
            .map_err(|e| format!("Failed to extract text spans from page {page_index}: {e}"))?;

        let spans: Vec<TextSpanInfo> = blocks
            .into_iter()
            .flat_map(|block| block.spans.into_iter())
            .filter(|span| !span.text.trim().is_empty())
            .map(TextSpanInfo::from)
            .collect();

        Ok((*self.spans_cache.put(page_index, spans)).clone())
    }

    /// Content-stream text runs for one page, memoised until the next mutation.
    ///
    /// A commit that changes size and weight looks the run up twice, and each
    /// lookup decodes the page's content stream and walks it.
    fn page_runs(
        &mut self,
        page_num: u32,
    ) -> Result<Arc<Vec<pdf_manip::text_run::TextRun>>, String> {
        if let Some(cached) = self.runs_cache.get(page_num) {
            return Ok(cached);
        }
        let runs = pdf_manip::text_run::extract_page_text_runs(&self.lopdf_doc, page_num)
            .map_err(|e| format!("Failed to extract text runs for page {}: {e}", page_num - 1))?;
        Ok(self.runs_cache.put(page_num, runs))
    }

    pub fn search_text(&self, query: &str) -> Vec<u32> {
        self.pdf_doc
            .search_text(query)
            .into_iter()
            .map(|i| i as u32)
            .collect()
    }

    /// Returns the document outline (table of contents) as a flat list.
    /// Returns an empty Vec when the document has no `/Outlines` entry.
    pub fn outline(&self) -> Vec<OutlineItemInfo> {
        match self.lopdf_doc.get_toc() {
            Ok(toc) => toc
                .toc
                .into_iter()
                .map(|item| OutlineItemInfo {
                    title: item.title,
                    page_index: item.page.saturating_sub(1) as u32,
                    children: Vec::new(),
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn get_form_fields(&self) -> Vec<FormFieldInfo> {
        let tree = match parse_acroform(self.pdf_doc.pdf()) {
            Some(tree) => tree,
            None => return Vec::new(),
        };

        tree.terminal_fields()
            .into_iter()
            .map(|id| {
                let node = tree.get(id);
                let name = tree.fully_qualified_name(id);
                let ft = tree.effective_field_type(id);
                let field_type = match ft {
                    Some(pdf_forms::FieldType::Text) => "text",
                    Some(pdf_forms::FieldType::Button) => "button",
                    Some(pdf_forms::FieldType::Choice) => "choice",
                    Some(pdf_forms::FieldType::Signature) => "signature",
                    None => "unknown",
                };
                let value = tree.get_value(&name);
                let flags = tree.effective_flags(id);

                FormFieldInfo {
                    name,
                    field_type: field_type.to_string(),
                    value,
                    read_only: flags.read_only(),
                    required: flags.required(),
                    options: node
                        .options
                        .iter()
                        .map(|o| FormFieldOption {
                            export: o.export.clone(),
                            display: o.display.clone(),
                        })
                        .collect(),
                    page_index: node.page_index.map(|p| p as u32),
                    rect: node.rect,
                }
            })
            .collect()
    }

    pub fn set_form_field_value(&mut self, name: &str, value: &str) -> Result<(), String> {
        let mut tree = parse_acroform(self.pdf_doc.pdf()).ok_or("Document has no form fields")?;

        tree.set_value(name, value)
            .map_err(|e| format!("Failed to set field value: {e}"))?;

        // Write the value back to the lopdf document
        let id = tree
            .find_by_name(name)
            .ok_or_else(|| format!("Field not found: {name}"))?;
        let node = tree.get(id);

        if let Some((obj_num, gen_num)) = node.object_id {
            let obj_id = (obj_num as u32, gen_num as u16);
            if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
                self.lopdf_doc.get_object_mut(obj_id)
            {
                dict.set(
                    b"V",
                    lopdf::Object::String(value.as_bytes().to_vec(), lopdf::StringFormat::Literal),
                );
            }
            let report = self.recalculate_forms();
            for failure in &report.failed {
                crate::applog(&format!(
                    "form calculation failed for '{}': {}",
                    failure.name, failure.message
                ));
            }
            self.sync_after_mutation()?;
        }
        Ok(())
    }

    /// The complete first-class AcroForm model: one entry per logical field,
    /// with typed kind, per-page widget rects, on-states, options, comb/maxlen
    /// and resolved `/DA`. Empty when the document has no AcroForm.
    pub fn get_form_model(&self) -> Vec<FormFieldModelDto> {
        match parse_acroform(self.pdf_doc.pdf()) {
            Some(tree) => build_form_model(&tree)
                .iter()
                .map(FormFieldModelDto::from)
                .collect(),
            None => Vec::new(),
        }
    }

    /// Apply a typed form value through the SDK writeback chain (`/V` + `/AS` +
    /// `/AP` + `NeedAppearances` fallback), then re-sync so our own renderer
    /// shows the filled value. This is the single save-pariteit write path.
    pub fn apply_form_value(&mut self, request: &FormWriteRequest) -> Result<FormCalcReport, String> {
        match request {
            FormWriteRequest::MultiChoice { name, values } => {
                apply_choice_multi(&mut self.lopdf_doc, name, values)
                    .map_err(|e| format!("Could not fill field '{name}': {e}"))?;
            }
            _ => {
                let (name, write): (&str, WriteValue<'_>) = match request {
                    FormWriteRequest::Text { name, value } => (name, WriteValue::Text(value)),
                    FormWriteRequest::Checkbox { name, checked } => {
                        (name, WriteValue::Checkbox(*checked))
                    }
                    FormWriteRequest::Radio { name, export } => (name, WriteValue::Radio(export)),
                    FormWriteRequest::Choice { name, value } => (name, WriteValue::Choice(value)),
                    FormWriteRequest::MultiChoice { .. } => unreachable!(),
                };
                apply_field_value(&mut self.lopdf_doc, name, write)
                    .map_err(|e| format!("Could not fill field '{name}': {e}"))?;
                if let FormWriteRequest::Text { value, .. } = request {
                    if value.contains(['\n', '\r']) {
                        self.store_value_as_utf16(name, value);
                    }
                }
            }
        }
        let report = self.recalculate_forms();
        self.sync_after_mutation()?;
        Ok(report)
    }

    /// Run the AcroForm calculate actions (`/AA /C`, in `/CO` order) after a
    /// field changed, and write the results into `/V` and the appearances.
    ///
    /// XFA forms are recalculated by their own session, so a document with an
    /// XFA packet is left alone. A failing script is reported with its field
    /// and cause; it never undoes the edit that triggered it.
    fn recalculate_forms(&mut self) -> FormCalcReport {
        if pdf_engine::xfa::has_xfa(&self.pdf_doc) {
            return FormCalcReport::default();
        }
        // The calculate actions are the document's code: they run only with
        // the user's permission (script_consent.rs). Without it the typed
        // value stays and nothing is calculated.
        if self
            .scripts
            .check(crate::script_consent::ScriptKind::AcroFormAction)
            .is_err()
        {
            return FormCalcReport::default();
        }
        match pdf_forms::calculate::recalculate(&mut self.lopdf_doc) {
            Ok(out) => FormCalcReport {
                updated: out
                    .updated
                    .into_iter()
                    .map(|u| FormCalcUpdate { name: u.name, value: u.value })
                    .collect(),
                failed: out
                    .failed
                    .into_iter()
                    .map(|f| FormCalcFailure { name: f.name, message: f.message })
                    .collect(),
            },
            Err(e) => FormCalcReport {
                updated: Vec::new(),
                failed: vec![FormCalcFailure {
                    name: String::new(),
                    message: format!("The form could not be recalculated: {e}"),
                }],
            },
        }
    }

    /// A line break in a PDFDocEncoded text string is lost on the way back:
    /// the engine's decoder drops the control byte, so "Line one\nLine two"
    /// read back as "Line oneLine two" after save and reopen (J-56). The same
    /// text as UTF-16BE (BOM + code units) keeps it.
    fn store_value_as_utf16(&mut self, name: &str, value: &str) {
        let Some(tree) = parse_acroform(self.pdf_doc.pdf()) else { return };
        let Some((num, gen)) = tree.find_by_name(name).and_then(|id| tree.get(id).object_id) else {
            return;
        };
        if let Ok(lopdf::Object::Dictionary(dict)) = self.lopdf_doc.get_object_mut((num as u32, gen as u16)) {
            if matches!(dict.get(b"V"), Ok(lopdf::Object::String(..))) {
                let mut bytes = vec![0xFE, 0xFF];
                bytes.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
                dict.set("V", lopdf::Object::String(bytes, lopdf::StringFormat::Hexadecimal));
            }
        }
    }

    /// Flatten the AcroForm (J-58): each visible widget's normal appearance —
    /// the one a viewer shows now — is drawn into its page as a Form XObject,
    /// then the widgets and the form are removed. Values stay visible and become
    /// page text; nothing is left to fill. Signature fields are kept: drawing a
    /// signature into the page would show a signature that no longer verifies.
    ///
    /// Returns the number of widgets drawn into the pages.
    pub fn flatten_acroform(&mut self) -> Result<usize, String> {
        if self.signed_revision.is_some() {
            return Err(FLATTEN_SIGNED.to_string());
        }
        if pdf_engine::xfa::has_xfa(&self.pdf_doc) {
            return Err(FLATTEN_XFA.to_string());
        }
        if self.get_form_model().is_empty() {
            return Err(FLATTEN_NO_FORM.to_string());
        }
        // A form that asks the viewer to build its appearances has values no
        // appearance shows yet; build them first, or flatten would drop them.
        if acroform_need_appearances(&self.lopdf_doc) {
            pdf_forms::regenerate_appearances(&mut self.lopdf_doc)
                .map_err(|e| format!("Failed to flatten the form: could not build its appearances: {e}"))?;
        }
        let drawn = flatten_widgets_into_pages(&mut self.lopdf_doc)?;
        self.sync_after_mutation()?;
        Ok(drawn)
    }

    /// All `/Link` annotations carrying a `/URI` action, with page + rect, for
    /// the clickable-link layer. URI-opening is gated by the UI's capability
    /// trust (ask-on-first-use); this only surfaces where the links are.
    pub fn get_link_annotations(&self) -> Vec<LinkAnnotationDto> {
        let mut out = Vec::new();
        let pages = self.lopdf_doc.get_pages();
        for (&page_num, &page_id) in &pages {
            let annots_arr: Vec<lopdf::Object> = {
                let Ok(page_obj) = self.lopdf_doc.get_object(page_id) else {
                    continue;
                };
                let Ok(dict) = page_obj.as_dict() else { continue };
                match dict.get(b"Annots") {
                    Ok(lopdf::Object::Reference(id)) => match self.lopdf_doc.get_object(*id) {
                        Ok(lopdf::Object::Array(arr)) => arr.clone(),
                        _ => continue,
                    },
                    Ok(lopdf::Object::Array(arr)) => arr.clone(),
                    _ => continue,
                }
            };
            for ann_obj in &annots_arr {
                let lopdf::Object::Reference(ann_id) = ann_obj else {
                    continue;
                };
                let Ok(obj) = self.lopdf_doc.get_object(*ann_id) else {
                    continue;
                };
                let Ok(dict) = obj.as_dict() else { continue };
                // Only /Subtype /Link.
                if !matches!(dict.get(b"Subtype"), Ok(lopdf::Object::Name(n)) if n == b"Link") {
                    continue;
                }
                let Some(rect) = parse_rect_f32(dict) else { continue };
                let Some(uri) = self.resolve_link_uri(dict) else {
                    continue;
                };
                out.push(LinkAnnotationDto {
                    page_index: page_num.saturating_sub(1) as usize,
                    rect,
                    uri,
                });
            }
        }
        out
    }

    /// Resolve a link annotation's `/A /S /URI /URI` string (following one ref).
    fn resolve_link_uri(&self, annot: &lopdf::Dictionary) -> Option<String> {
        let action = match annot.get(b"A").ok()? {
            lopdf::Object::Reference(id) => self.lopdf_doc.get_object(*id).ok()?.as_dict().ok()?,
            lopdf::Object::Dictionary(d) => d,
            _ => return None,
        };
        if !matches!(action.get(b"S"), Ok(lopdf::Object::Name(n)) if n == b"URI") {
            return None;
        }
        match action.get(b"URI").ok()? {
            lopdf::Object::String(bytes, _) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    // ── Manipulation operations ──────────────────────────────────────

    /// Rotate specific pages by a multiple of 90 degrees.
    /// `page_indices` are 0-based (from the UI), internally converted to 1-based for pdf-manip.
    pub fn rotate_pages(&mut self, page_indices: &[u32], rotation: i32) -> Result<(), String> {
        for &idx in page_indices {
            let page_num = idx + 1; // pdf-manip uses 1-based page numbers
            pages::rotate_page(&mut self.lopdf_doc, page_num, rotation as i64)
                .map_err(|e| format!("Failed to rotate page {idx}: {e}"))?;
        }
        self.sync_after_mutation()
    }

    /// Rotate a single page 90° counter-clockwise.  `page_index` is 0-based.
    pub fn rotate_page_left(&mut self, page_index: u32) -> Result<(), String> {
        self.rotate_pages(&[page_index], -90)
    }

    /// Rotate a single page 90° clockwise.  `page_index` is 0-based.
    pub fn rotate_page_right(&mut self, page_index: u32) -> Result<(), String> {
        self.rotate_pages(&[page_index], 90)
    }

    /// Return a human-readable label for each page, derived from the /PageLabels
    /// number tree (e.g. "i", "ii", "1", "A-1"). Falls back to "1", "2", … when the
    /// document has no /PageLabels entry.
    #[allow(dead_code)]
    pub fn get_page_labels(&self) -> Vec<String> {
        let page_count = self.pdf_doc.page_count();

        // Locate the /PageLabels entry in the catalog.
        let catalog_id = match self.lopdf_doc.trailer.get(b"Root").ok().cloned() {
            Some(lopdf::Object::Reference(id)) => id,
            _ => return (1..=page_count).map(|i| i.to_string()).collect(),
        };
        let catalog = match self.lopdf_doc.get_object(catalog_id).ok() {
            Some(lopdf::Object::Dictionary(d)) => d.clone(),
            _ => return (1..=page_count).map(|i| i.to_string()).collect(),
        };

        // Resolve /PageLabels to an array of Nums (flat number tree).
        let nums: Vec<lopdf::Object> = match catalog.get(b"PageLabels").ok().cloned() {
            Some(lopdf::Object::Dictionary(d)) => match d.get(b"Nums").ok().cloned() {
                Some(lopdf::Object::Array(a)) => a,
                _ => return (1..=page_count).map(|i| i.to_string()).collect(),
            },
            Some(lopdf::Object::Reference(id)) => match self.lopdf_doc.get_object(id).ok() {
                Some(lopdf::Object::Dictionary(d)) => match d.get(b"Nums").ok().cloned() {
                    Some(lopdf::Object::Array(a)) => a,
                    _ => return (1..=page_count).map(|i| i.to_string()).collect(),
                },
                _ => return (1..=page_count).map(|i| i.to_string()).collect(),
            },
            _ => return (1..=page_count).map(|i| i.to_string()).collect(),
        };

        // Parse pairs: (start_page_index, label_dict).
        struct Range {
            start: usize,
            style: u8,
            val: i64,
            prefix: String,
        }
        let mut ranges: Vec<Range> = Vec::new();
        let mut i = 0;
        while i + 1 < nums.len() {
            let start = match &nums[i] {
                lopdf::Object::Integer(n) => *n as usize,
                _ => {
                    i += 2;
                    continue;
                }
            };
            let dict = match &nums[i + 1] {
                lopdf::Object::Dictionary(d) => d.clone(),
                lopdf::Object::Reference(id) => match self.lopdf_doc.get_object(*id).ok() {
                    Some(lopdf::Object::Dictionary(d)) => d.clone(),
                    _ => {
                        i += 2;
                        continue;
                    }
                },
                _ => {
                    i += 2;
                    continue;
                }
            };
            let style = match dict.get(b"S").ok() {
                Some(lopdf::Object::Name(n)) => n.first().copied().unwrap_or(b'D'),
                _ => 0,
            };
            let val = match dict.get(b"St").ok() {
                Some(lopdf::Object::Integer(n)) => *n,
                _ => 1,
            };
            let prefix = match dict.get(b"P").ok() {
                Some(lopdf::Object::String(s, _)) => String::from_utf8_lossy(s).into_owned(),
                _ => String::new(),
            };
            ranges.push(Range {
                start,
                style,
                val,
                prefix,
            });
            i += 2;
        }

        // Build one label per page.
        (0..page_count)
            .map(|page| {
                let range = ranges.iter().rev().find(|r| r.start <= page);
                match range {
                    None => (page + 1).to_string(),
                    Some(r) => {
                        let n = (r.val + (page as i64 - r.start as i64)) as u32;
                        match r.style {
                            b'D' => format!("{}{}", r.prefix, n),
                            b'R' => format!("{}{}", r.prefix, Self::to_roman(n, true)),
                            b'r' => format!("{}{}", r.prefix, Self::to_roman(n, false)),
                            b'A' => format!("{}{}", r.prefix, Self::to_alpha(n, true)),
                            b'a' => format!("{}{}", r.prefix, Self::to_alpha(n, false)),
                            0 => r.prefix.clone(),
                            _ => format!("{}{}", r.prefix, n),
                        }
                    }
                }
            })
            .collect()
    }

    #[allow(dead_code)]
    fn to_roman(mut n: u32, upper: bool) -> String {
        const VALS: &[(u32, &str, &str)] = &[
            (1000, "M", "m"),
            (900, "CM", "cm"),
            (500, "D", "d"),
            (400, "CD", "cd"),
            (100, "C", "c"),
            (90, "XC", "xc"),
            (50, "L", "l"),
            (40, "XL", "xl"),
            (10, "X", "x"),
            (9, "IX", "ix"),
            (5, "V", "v"),
            (4, "IV", "iv"),
            (1, "I", "i"),
        ];
        if n == 0 {
            return String::new();
        }
        let mut s = String::new();
        for &(v, up, lo) in VALS {
            while n >= v {
                s.push_str(if upper { up } else { lo });
                n -= v;
            }
        }
        s
    }

    #[allow(dead_code)]
    fn to_alpha(n: u32, upper: bool) -> String {
        if n == 0 {
            return String::new();
        }
        let idx = ((n - 1) % 26) as u8;
        let rep = ((n - 1) / 26 + 1) as usize;
        let ch = if upper { b'A' + idx } else { b'a' + idx } as char;
        ch.to_string().repeat(rep)
    }

    /// Delete specific pages from the document.
    /// `page_indices` are 0-based.
    pub fn delete_pages(&mut self, page_indices: &[u32]) -> Result<(), String> {
        let one_based: Vec<u32> = page_indices.iter().map(|&i| i + 1).collect();
        pages::delete_pages(&mut self.lopdf_doc, &one_based)
            .map_err(|e| format!("Failed to delete pages: {e}"))?;
        self.sync_after_mutation()
    }

    /// Reorder pages. `new_order` contains 0-based page indices in the desired order.
    ///
    /// `pdf_manip::pages::rearrange_pages` (#703) keeps the pages it is given in the
    /// document's own order (it is `extract_pages`), so every reorder the
    /// editor sent came back unchanged and the Organise view reverted on the
    /// next render. The page tree is rewritten here instead: one root `/Pages`
    /// node whose `/Kids` are the pages in the new order, each page carrying the
    /// attributes it used to inherit from the intermediate nodes.
    pub fn reorder_pages(&mut self, new_order: &[u32]) -> Result<(), String> {
        reorder_page_tree(&mut self.lopdf_doc, new_order)?;
        self.sync_after_mutation()
    }

    /// Compress/optimize the document and save to output_path.
    ///
    /// The optimiser runs on a copy and the bytes are put in place through
    /// [`crate::atomic_file::replace`], as [`Self::save_to`] does. It used to
    /// optimise the open document in place and then `lopdf::Document::save`
    /// straight onto the target: a failed write left a half-written file
    /// there, and an open document that had changed without the state that
    /// tracks changes knowing it. The open document takes the compressed
    /// version only once the file is written.
    pub fn compress(&mut self, output_path: &str) -> Result<CompressResult, String> {
        let (optimized, result) = self.compress_to(output_path)?;
        self.lopdf_doc = optimized;
        self.sync_after_mutation()?;
        Ok(result)
    }

    /// Write a compressed copy and leave the open document and the file it
    /// came from exactly as they were (#724). This is the default in the UI:
    /// "make a smaller file" must not silently turn the session into the
    /// compressed version.
    pub fn compress_copy(&self, output_path: &str) -> Result<CompressResult, String> {
        self.compress_to(output_path).map(|(_, result)| result)
    }

    fn compress_to(&self, output_path: &str) -> Result<(lopdf::Document, CompressResult), String> {
        let config = OptimizeConfig::default();
        let mut optimized = self.lopdf_doc.clone();
        let result = pdf_manip::optimize::optimize(&mut optimized, &config)
            .map_err(|e| format!("Failed to compress PDF: {e}"))?;

        let mut bytes = Vec::new();
        // As in serialize_full: lopdf writes plaintext, and a compressed copy
        // of a protected document must keep its passwords.
        if let Some(state) = optimized.encryption_state.clone() {
            let mut copy = optimized.clone();
            copy.encryption_state = None;
            copy.encrypt(&state)
                .map_err(|e| format!("Failed to save compressed PDF: could not keep its encryption: {e}"))?;
            copy.save_to(&mut bytes)
        } else {
            optimized.save_to(&mut bytes)
        }
        .map_err(|e| format!("Failed to save compressed PDF: {e}"))?;
        crate::atomic_file::replace(Path::new(output_path), &bytes)
            .map_err(|e| format!("Failed to save compressed PDF: {e}"))?;

        Ok((
            optimized,
            CompressResult {
                objects_before: result.objects_before,
                objects_after: result.objects_after,
                streams_compressed: result.streams_compressed,
                duplicates_merged: result.duplicates_merged,
                unused_removed: result.unused_removed,
                bytes_before: self.raw_bytes.len(),
                bytes_after: bytes.len(),
            },
        ))
    }

    /// Add a text watermark to all pages.
    pub fn add_watermark(&mut self, text: &str, opacity: f32) -> Result<(), String> {
        // The engine's `Position::Center` puts the start of the text at the
        // page centre, so the text ran off the top-right corner. Each page gets
        // the text centred on it, at a size that fits (at most 72 pt).
        let page_numbers: Vec<u32> = self.lopdf_doc.get_pages().keys().copied().collect();
        for (index, number) in page_numbers.into_iter().enumerate() {
            let geom = self
                .pdf_doc
                .page_geometry(index)
                .map_err(|e| format!("Failed to add watermark: page {number}: {e}"))?;
            let wm = TextWatermark {
                opacity: opacity.clamp(0.0, 1.0),
                ..centred_watermark(text, geom.media_box.width() as f32, geom.media_box.height() as f32)
            };
            watermark::apply_text_watermark(&mut self.lopdf_doc, &wm, &PageSelection::Pages(vec![number]))
                .map_err(|e| format!("Failed to add watermark: {e}"))?;
        }
        self.sync_after_mutation()
    }

    // ── Annotation operations ────────────────────────────────────────

    /// Add a highlight annotation to the given page.
    /// `rects` contains one `[x0, y0, x1, y1]` per highlighted text region.
    /// `color` is RGB in 0.0-1.0 range.
    pub fn add_highlight_annotation(
        &mut self,
        page_index: u32,
        rects: &[[f32; 4]],
        color: [f32; 3],
    ) -> Result<(), String> {
        if rects.is_empty() {
            return Err("At least one rectangle is required".to_string());
        }

        // Compute bounding rect across all quads.
        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;
        let mut quad_points = Vec::with_capacity(rects.len() * 8);

        for r in rects {
            let x0 = r[0] as f64;
            let y0 = r[1] as f64;
            let x1 = r[2] as f64;
            let y1 = r[3] as f64;
            min_x = min_x.min(x0).min(x1);
            min_y = min_y.min(y0).min(y1);
            max_x = max_x.max(x0).max(x1);
            max_y = max_y.max(y0).max(y1);
            // QuadPoints order: top-left, top-right, bottom-left, bottom-right.
            let lo_y = y0.min(y1);
            let hi_y = y0.max(y1);
            let lo_x = x0.min(x1);
            let hi_x = x0.max(x1);
            quad_points.extend_from_slice(&[lo_x, hi_y, hi_x, hi_y, lo_x, lo_y, hi_x, lo_y]);
        }

        let bounding = AnnotRect::new(min_x, min_y, max_x, max_y);
        let annot_id = AnnotationBuilder::highlight(bounding)
            .color(color[0] as f64, color[1] as f64, color[2] as f64)
            .quad_points(quad_points)
            .build(&mut self.lopdf_doc)
            .map_err(|e| format!("Failed to build highlight annotation: {e}"))?;

        // add_annotation_to_page uses 1-based page numbers.
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    /// Add an underline annotation to the given page.
    pub fn add_underline_annotation(
        &mut self,
        page_index: u32,
        rects: &[[f32; 4]],
        color: [f32; 3],
    ) -> Result<(), String> {
        if rects.is_empty() {
            return Err("At least one rectangle is required".to_string());
        }

        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;
        let mut quad_points = Vec::with_capacity(rects.len() * 8);

        for r in rects {
            let x0 = r[0] as f64;
            let y0 = r[1] as f64;
            let x1 = r[2] as f64;
            let y1 = r[3] as f64;
            min_x = min_x.min(x0).min(x1);
            min_y = min_y.min(y0).min(y1);
            max_x = max_x.max(x0).max(x1);
            max_y = max_y.max(y0).max(y1);
            let lo_y = y0.min(y1);
            let hi_y = y0.max(y1);
            let lo_x = x0.min(x1);
            let hi_x = x0.max(x1);
            quad_points.extend_from_slice(&[lo_x, hi_y, hi_x, hi_y, lo_x, lo_y, hi_x, lo_y]);
        }

        let bounding = AnnotRect::new(min_x, min_y, max_x, max_y);
        let annot_id = AnnotationBuilder::underline(bounding)
            .color(color[0] as f64, color[1] as f64, color[2] as f64)
            .quad_points(quad_points)
            .build(&mut self.lopdf_doc)
            .map_err(|e| format!("Failed to build underline annotation: {e}"))?;

        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    /// Add a strikeout annotation to the given page.
    pub fn add_strikeout_annotation(
        &mut self,
        page_index: u32,
        rects: &[[f32; 4]],
        color: [f32; 3],
    ) -> Result<(), String> {
        if rects.is_empty() {
            return Err("At least one rectangle is required".to_string());
        }

        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;
        let mut quad_points = Vec::with_capacity(rects.len() * 8);

        for r in rects {
            let x0 = r[0] as f64;
            let y0 = r[1] as f64;
            let x1 = r[2] as f64;
            let y1 = r[3] as f64;
            min_x = min_x.min(x0).min(x1);
            min_y = min_y.min(y0).min(y1);
            max_x = max_x.max(x0).max(x1);
            max_y = max_y.max(y0).max(y1);
            let lo_y = y0.min(y1);
            let hi_y = y0.max(y1);
            let lo_x = x0.min(x1);
            let hi_x = x0.max(x1);
            quad_points.extend_from_slice(&[lo_x, hi_y, hi_x, hi_y, lo_x, lo_y, hi_x, lo_y]);
        }

        let bounding = AnnotRect::new(min_x, min_y, max_x, max_y);
        let annot_id = AnnotationBuilder::strikeout(bounding)
            .color(color[0] as f64, color[1] as f64, color[2] as f64)
            .quad_points(quad_points)
            .build(&mut self.lopdf_doc)
            .map_err(|e| format!("Failed to build strikeout annotation: {e}"))?;

        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    /// Add a sticky note (Text) annotation at the given position.
    pub fn add_comment_annotation(
        &mut self,
        page_index: u32,
        x: f32,
        y: f32,
        text: &str,
    ) -> Result<(), String> {
        // Standard sticky note size: 24x24 pt.
        let rect = AnnotRect::new(x as f64, y as f64, (x + 24.0) as f64, (y + 24.0) as f64);
        let annot_id = AnnotationBuilder::sticky_note(rect, pdf_annot::builder::TextIcon::Comment)
            .contents(text)
            .build(&mut self.lopdf_doc)
            .map_err(|e| format!("Failed to build comment annotation: {e}"))?;
        // The builder writes UTF-8 bytes, which a reader takes for PDFDocEncoding.
        if let Ok(Object::Dictionary(dict)) = self.lopdf_doc.get_object_mut(annot_id) {
            dict.set("Contents", crate::annot_write::text_string(text));
        }

        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    /// Parse an annotation id of the form `"annot-p{page_index}-{idx}"`.
    /// Returns `(page_index, annot_idx)` on success.
    fn parse_annotation_id(id: &str) -> Result<(u32, usize), String> {
        let stripped = id
            .strip_prefix("annot-p")
            .ok_or_else(|| format!("Invalid annotation id: {id}"))?;
        let (page_str, idx_str) = stripped
            .rsplit_once('-')
            .ok_or_else(|| format!("Invalid annotation id: {id}"))?;
        let page: u32 = page_str
            .parse()
            .map_err(|_| format!("Invalid page in annotation id: {id}"))?;
        let idx: usize = idx_str
            .parse()
            .map_err(|_| format!("Invalid index in annotation id: {id}"))?;
        Ok((page, idx))
    }

    /// Delete the annotation identified by `annotation_id` from the PDF.
    ///
    /// The id encodes the page and the 0-based position in the page's /Annots
    /// array at the time of the last `get_annotations` call.  After deletion
    /// callers **must** re-fetch annotations — positional indices will shift.
    ///
    /// Fixes: annotation delete (Phase 2 write support).
    pub fn delete_annotation(&mut self, annotation_id: &str) -> Result<(), String> {
        let (page_index, annot_idx) = Self::parse_annotation_id(annotation_id)?;

        // lopdf uses 1-based page numbers
        let page_id = *self
            .lopdf_doc
            .get_pages()
            .get(&(page_index + 1))
            .ok_or_else(|| format!("Page {page_index} not found"))?;

        // Clone the /Annots value to work around the borrow checker
        let annots_value = self
            .lopdf_doc
            .get_object(page_id)
            .map_err(|e| format!("Failed to get page object: {e}"))?
            .as_dict()
            .map_err(|_| "Page is not a dictionary".to_string())?
            .get(b"Annots")
            .map_err(|_| format!("Page {page_index} has no /Annots array"))?
            .clone();

        match annots_value {
            lopdf::Object::Reference(arr_id) => {
                // /Annots is an indirect reference to an array object
                if let Ok(lopdf::Object::Array(ref mut arr)) = self.lopdf_doc.get_object_mut(arr_id)
                {
                    if annot_idx < arr.len() {
                        arr.remove(annot_idx);
                    } else {
                        return Err(format!(
                            "Annotation index {annot_idx} out of bounds (len {})",
                            arr.len()
                        ));
                    }
                }
            }
            lopdf::Object::Array(_) => {
                // /Annots is an inline array in the page dictionary
                if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
                    self.lopdf_doc.get_object_mut(page_id)
                {
                    if let Ok(lopdf::Object::Array(ref mut arr)) = dict.get_mut(b"Annots") {
                        if annot_idx < arr.len() {
                            arr.remove(annot_idx);
                        }
                    }
                }
            }
            _ => return Err("Unexpected /Annots value type".to_string()),
        }

        // A deleted picture must not stay in an unsigned file (J-45).
        self.prune_unreferenced_if_unsigned();
        self.sync_after_mutation()
    }

    /// Update the `/Contents` field of the annotation identified by
    /// `annotation_id`.
    ///
    /// Only handles annotations that are stored as indirect objects in the page
    /// /Annots array (the common case for annotations created through PDFluent).
    /// After the update callers should re-fetch annotations for consistency.
    ///
    /// Fixes: annotation edit (Phase 2 write support).
    pub fn update_annotation_contents(
        &mut self,
        annotation_id: &str,
        contents: &str,
    ) -> Result<(), String> {
        let (page_index, annot_idx) = Self::parse_annotation_id(annotation_id)?;

        let page_id = *self
            .lopdf_doc
            .get_pages()
            .get(&(page_index + 1))
            .ok_or_else(|| format!("Page {page_index} not found"))?;

        // Clone the /Annots value to avoid multi-borrow issues
        let annots_value = self
            .lopdf_doc
            .get_object(page_id)
            .map_err(|e| format!("Failed to get page object: {e}"))?
            .as_dict()
            .map_err(|_| "Page is not a dictionary".to_string())?
            .get(b"Annots")
            .map_err(|_| format!("Page {page_index} has no /Annots array"))?
            .clone();

        // Resolve the annotation object ID from the /Annots entry at annot_idx
        let annot_obj_id: lopdf::ObjectId = match annots_value {
            lopdf::Object::Reference(arr_id) => {
                let arr = self
                    .lopdf_doc
                    .get_object(arr_id)
                    .map_err(|e| format!("Failed to get /Annots array: {e}"))?
                    .as_array()
                    .map_err(|_| "/Annots reference is not an array".to_string())?;
                arr.get(annot_idx)
                    .ok_or_else(|| {
                        format!(
                            "Annotation index {annot_idx} out of bounds (len {})",
                            arr.len()
                        )
                    })?
                    .as_reference()
                    .map_err(|_| "Annotation entry is not an indirect reference".to_string())?
            }
            lopdf::Object::Array(arr) => arr
                .get(annot_idx)
                .ok_or_else(|| {
                    format!(
                        "Annotation index {annot_idx} out of bounds (len {})",
                        arr.len()
                    )
                })?
                .as_reference()
                .map_err(|_| "Annotation entry is not an indirect reference".to_string())?,
            _ => return Err("Unexpected /Annots value type".to_string()),
        };

        // Modify the /Contents field in the annotation dictionary
        if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
            self.lopdf_doc.get_object_mut(annot_obj_id)
        {
            dict.set(b"Contents", crate::annot_write::text_string(contents));
        }
        // A text box draws its contents: the appearance follows the new text.
        crate::annot_write::refresh_after_edit(&mut self.lopdf_doc, annot_obj_id, None)?;

        self.sync_after_mutation()
    }

    /// Update the color of an existing annotation.
    /// `color` is `[r, g, b]` with components in the range 0.0–1.0.
    pub fn update_annotation_color(
        &mut self,
        annotation_id: &str,
        color: [f32; 3],
    ) -> Result<(), String> {
        let annot_obj_id = self.resolve_annotation_obj_id(annotation_id)?;
        if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
            self.lopdf_doc.get_object_mut(annot_obj_id)
        {
            dict.set(
                b"C",
                lopdf::Object::Array(vec![
                    lopdf::Object::Real(color[0]),
                    lopdf::Object::Real(color[1]),
                    lopdf::Object::Real(color[2]),
                ]),
            );
        }
        // /C alone changes nothing a viewer draws: the appearance is redrawn.
        crate::annot_write::refresh_after_edit(&mut self.lopdf_doc, annot_obj_id, None)?;
        self.sync_after_mutation()
    }

    /// Update the bounding rectangle of an existing annotation.
    /// `rect` is `[x1, y1, x2, y2]` in PDF coordinate space (lower-left origin).
    pub fn update_annotation_rect(
        &mut self,
        annotation_id: &str,
        rect: [f32; 4],
    ) -> Result<(), String> {
        let annot_obj_id = self.resolve_annotation_obj_id(annotation_id)?;
        if !rect.iter().all(|v| v.is_finite()) || (rect[2] - rect[0]).abs() < 1.0 || (rect[3] - rect[1]).abs() < 1.0 {
            return Err("The annotation rectangle is too small".to_string());
        }
        let old_rect = self
            .lopdf_doc
            .get_object(annot_obj_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .and_then(parse_rect_f32)
            .map(|r| [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]);
        let rect = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
        if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
            self.lopdf_doc.get_object_mut(annot_obj_id)
        {
            dict.set(
                b"Rect",
                lopdf::Object::Array(vec![
                    lopdf::Object::Real(rect[0]),
                    lopdf::Object::Real(rect[1]),
                    lopdf::Object::Real(rect[2]),
                    lopdf::Object::Real(rect[3]),
                ]),
            );
        }
        // Moving or resizing carries /L, /InkList, /QuadPoints along and redraws.
        crate::annot_write::refresh_after_edit(&mut self.lopdf_doc, annot_obj_id, old_rect)?;
        self.sync_after_mutation()
    }

    /// Add a text box (`/FreeText`) with its own appearance stream (J-44).
    /// `rect` is `[x1, y1, x2, y2]` in PDF space; `color` is the text colour.
    pub fn add_free_text_annotation(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
        text: &str,
        font_size: f32,
        color: [f32; 3],
    ) -> Result<(), String> {
        let id = crate::annot_write::free_text(&mut self.lopdf_doc, rect, text, font_size, color)?;
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, id)
            .map_err(|e| format!("Failed to add text box to page: {e}"))?;
        self.sync_after_mutation()
    }

    /// Add a standard rubber stamp (`Approved`, `Draft`, `Confidential`, ...)
    /// with a visible appearance (J-53).
    pub fn add_stamp_annotation(&mut self, page_index: u32, rect: [f32; 4], name: &str) -> Result<(), String> {
        let id = crate::annot_write::stamp(&mut self.lopdf_doc, rect, name)?;
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, id)
            .map_err(|e| format!("Failed to add stamp to page: {e}"))?;
        self.sync_after_mutation()
    }

    /// Place a PNG or JPEG image on a page, fitted inside `rect` (J-45). It is
    /// a stamp annotation with the image as its appearance, so it moves and
    /// resizes with [`Self::update_annotation_rect`] and can be swapped with
    /// [`Self::replace_annotation_image`].
    pub fn add_image_annotation(&mut self, page_index: u32, rect: [f32; 4], image: &[u8]) -> Result<(), String> {
        let id = crate::annot_write::image_stamp(&mut self.lopdf_doc, rect, image)?;
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, id)
            .map_err(|e| format!("Failed to add image to page: {e}"))?;
        self.sync_after_mutation()
    }

    /// Place a visible signature (J-62): a framed stamp holding the drawn
    /// strokes (page coordinates inside `rect`) or the typed name, captioned
    /// "Signed by <signer> · <date>". `date` is `YYYY-MM-DD`.
    pub fn add_signature_annotation(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
        signer: &str,
        date: &str,
        paths: Option<&[Vec<[f32; 2]>]>,
        text: Option<&str>,
    ) -> Result<(), String> {
        self.add_signature_annotation_with_font(page_index, rect, signer, date, paths, text, None)
    }

    /// [`Self::add_signature_annotation`] with the typed name set in the
    /// bundled signature font `font_id` (#725). An unknown id, a font without
    /// a glyph for a letter or one whose licence forbids embedding is a
    /// refusal; nothing is drawn in another font instead.
    #[allow(clippy::too_many_arguments)]
    pub fn add_signature_annotation_with_font(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
        signer: &str,
        date: &str,
        paths: Option<&[Vec<[f32; 2]>]>,
        text: Option<&str>,
        font_id: Option<&str>,
    ) -> Result<(), String> {
        let face = match font_id {
            Some(id) => Some(crate::signature_fonts::load(id).map_err(|e| e.to_string())?),
            None => None,
        };
        self.add_signature_annotation_with_face(page_index, rect, signer, date, paths, text, face.as_ref())
    }

    /// The typed name set in `face`, subset and embedded in the signature's
    /// appearance so the file shows it without the font being installed. The
    /// writer is the one the system font picker uses.
    #[allow(clippy::too_many_arguments)]
    pub fn add_signature_annotation_with_face(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
        signer: &str,
        date: &str,
        paths: Option<&[Vec<[f32; 2]>]>,
        text: Option<&str>,
        face: Option<&crate::system_fonts::LoadedFace>,
    ) -> Result<(), String> {
        let drawn = paths.filter(|p| p.iter().any(|s| !s.is_empty()));
        let embedded = match (drawn, text, face) {
            (None, Some(t), Some(face)) if !t.trim().is_empty() => Some(
                crate::text_font::embed_text_for_appearance(&mut self.lopdf_doc, page_index + 1, t.trim(), face)
                    .map_err(|e| e.to_string())?,
            ),
            _ => None,
        };
        let mark = match (drawn, text) {
            (Some(p), _) => crate::annot_write::SignatureMark::Drawn(p),
            (_, Some(t)) => match &embedded {
                Some(e) => crate::annot_write::SignatureMark::TypedEmbedded {
                    text: t,
                    font: e.font,
                    codes: &e.codes,
                    width_em: e.width_em,
                },
                None => crate::annot_write::SignatureMark::Typed(t),
            },
            _ => return Err("Draw or type the signature first".to_string()),
        };
        let id = crate::annot_write::signature(&mut self.lopdf_doc, rect, signer, date, mark)?;
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, id)
            .map_err(|e| format!("Failed to add signature to page: {e}"))?;
        self.sync_after_mutation()
    }

    /// Swap the image of a placed image for another one.
    pub fn replace_annotation_image(&mut self, annotation_id: &str, image: &[u8]) -> Result<(), String> {
        let id = self.resolve_annotation_obj_id(annotation_id)?;
        crate::annot_write::replace_image(&mut self.lopdf_doc, id, image)?;
        // The old picture's streams are unreferenced now; an unsigned file must
        // not keep the picture that was replaced (J-45). A signed one is saved
        // as an incremental update, which keeps earlier revisions by design.
        self.prune_unreferenced_if_unsigned();
        self.sync_after_mutation()
    }

    /// Shared helper: resolve an annotation ID to its lopdf ObjectId.
    /// Used by annotation-update operations to avoid duplicating the /Annots lookup.
    fn resolve_annotation_obj_id(&self, annotation_id: &str) -> Result<lopdf::ObjectId, String> {
        let (page_index, annot_idx) = Self::parse_annotation_id(annotation_id)?;

        let page_id = *self
            .lopdf_doc
            .get_pages()
            .get(&(page_index + 1))
            .ok_or_else(|| format!("Page {page_index} not found"))?;

        let annots_value = self
            .lopdf_doc
            .get_object(page_id)
            .map_err(|e| format!("Failed to get page object: {e}"))?
            .as_dict()
            .map_err(|_| "Page is not a dictionary".to_string())?
            .get(b"Annots")
            .map_err(|_| format!("Page {page_index} has no /Annots array"))?
            .clone();

        let annot_obj_id: lopdf::ObjectId = match annots_value {
            lopdf::Object::Reference(arr_id) => {
                let arr = self
                    .lopdf_doc
                    .get_object(arr_id)
                    .map_err(|e| format!("Failed to get /Annots array: {e}"))?
                    .as_array()
                    .map_err(|_| "/Annots reference is not an array".to_string())?;
                arr.get(annot_idx)
                    .ok_or_else(|| {
                        format!(
                            "Annotation index {annot_idx} out of bounds (len {})",
                            arr.len()
                        )
                    })?
                    .as_reference()
                    .map_err(|_| "Annotation entry is not an indirect reference".to_string())?
            }
            lopdf::Object::Array(arr) => arr
                .get(annot_idx)
                .ok_or_else(|| {
                    format!(
                        "Annotation index {annot_idx} out of bounds (len {})",
                        arr.len()
                    )
                })?
                .as_reference()
                .map_err(|_| "Annotation entry is not an indirect reference".to_string())?,
            _ => return Err("Unexpected /Annots value type".to_string()),
        };

        Ok(annot_obj_id)
    }

    /// Add a shape annotation (rectangle, circle, or line).
    pub fn add_shape_annotation(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
        shape_type: &str,
        color: [f32; 3],
        border_width: f32,
    ) -> Result<(), String> {
        let r = color[0] as f64;
        let g = color[1] as f64;
        let b = color[2] as f64;
        let border_width = border_width.clamp(0.5, 12.0) as f64;

        let annot_id = match shape_type {
            "rect" | "rectangle" => {
                let ar = AnnotRect::new(
                    rect[0] as f64,
                    rect[1] as f64,
                    rect[2] as f64,
                    rect[3] as f64,
                );
                AnnotationBuilder::square(ar)
                    .color(r, g, b)
                    .border_width(border_width)
                    .build(&mut self.lopdf_doc)
                    .map_err(|e| format!("Failed to build rect annotation: {e}"))?
            }
            "circle" => {
                let ar = AnnotRect::new(
                    rect[0] as f64,
                    rect[1] as f64,
                    rect[2] as f64,
                    rect[3] as f64,
                );
                AnnotationBuilder::circle(ar)
                    .color(r, g, b)
                    .border_width(border_width)
                    .build(&mut self.lopdf_doc)
                    .map_err(|e| format!("Failed to build circle annotation: {e}"))?
            }
            "line" => {
                // rect = [x1, y1, x2, y2] treated as line endpoints.
                AnnotationBuilder::line(
                    rect[0] as f64,
                    rect[1] as f64,
                    rect[2] as f64,
                    rect[3] as f64,
                )
                .color(r, g, b)
                .border_width(border_width)
                .build(&mut self.lopdf_doc)
                .map_err(|e| format!("Failed to build line annotation: {e}"))?
            }
            _ => {
                return Err(format!(
                    "Unknown shape type: {shape_type}. Expected rect, circle, or line."
                ))
            }
        };

        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    /// Add a redaction annotation to the given page.
    ///
    /// Creates a PDF `/Subtype /Redact` annotation that marks a region for
    /// permanent removal. The annotation is stored in the PDF and renders as
    /// a semi-transparent black overlay until `apply_redactions` is called.
    ///
    /// `rect` is `[x1, y1, x2, y2]` in PDF page coordinates.
    pub fn add_redaction_annotation(
        &mut self,
        page_index: u32,
        rect: [f32; 4],
    ) -> Result<(), String> {
        // Build the Redact annotation dictionary manually — AnnotationBuilder
        // does not yet have a Redact subtype, so we use lopdf directly.
        let annot_dict = lopdf::dictionary! {
            "Type" => lopdf::Object::Name(b"Annot".to_vec()),
            "Subtype" => lopdf::Object::Name(b"Redact".to_vec()),
            "Rect" => lopdf::Object::Array(vec![
                lopdf::Object::Real(rect[0]),
                lopdf::Object::Real(rect[1]),
                lopdf::Object::Real(rect[2]),
                lopdf::Object::Real(rect[3]),
            ]),
            // Interior color (black) — applied fill when redaction is executed
            "IC" => lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0f32),
                lopdf::Object::Real(0.0f32),
                lopdf::Object::Real(0.0f32),
            ]),
            // Preview opacity — semi-transparent so the user can see what is marked
            "CA" => lopdf::Object::Real(0.7f32),
        };
        let annot_id = self
            .lopdf_doc
            .add_object(lopdf::Object::Dictionary(annot_dict));
        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add redaction annotation to page: {e}"))?;
        self.sync_after_mutation()
    }

    /// Add an ink (freehand drawing) annotation.
    /// `paths` contains stroke paths, each path is a list of `[x, y]` points.
    pub fn add_ink_annotation(
        &mut self,
        page_index: u32,
        paths: &[Vec<[f32; 2]>],
        color: [f32; 3],
        width: f32,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Err("At least one stroke path is required".to_string());
        }

        // Compute bounding rect and convert paths to flat f64 arrays for InkList.
        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;
        let mut strokes: Vec<Vec<f64>> = Vec::with_capacity(paths.len());

        for path in paths {
            let mut stroke = Vec::with_capacity(path.len() * 2);
            for pt in path {
                let x = pt[0] as f64;
                let y = pt[1] as f64;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                stroke.push(x);
                stroke.push(y);
            }
            strokes.push(stroke);
        }

        // Pad the bounding rect by the stroke width to prevent clipping.
        let pad = width as f64;
        let bounding = AnnotRect::new(min_x - pad, min_y - pad, max_x + pad, max_y + pad);

        let annot_id = AnnotationBuilder::ink(bounding, strokes)
            .color(color[0] as f64, color[1] as f64, color[2] as f64)
            .border_width(width as f64)
            .build(&mut self.lopdf_doc)
            .map_err(|e| format!("Failed to build ink annotation: {e}"))?;

        add_annotation_to_page(&mut self.lopdf_doc, page_index + 1, annot_id)
            .map_err(|e| format!("Failed to add annotation to page: {e}"))?;

        self.sync_after_mutation()
    }

    // ── Digital signature operations ─────────────────────────────────

    /// Sign the PDF with a PKCS#12 certificate.
    ///
    /// This produces PAdES B-B: the certificate over the whole file, with no
    /// timestamp token. The Sign panel names that level rather than the word
    /// "compliant", which is what it used to say over nothing at all.
    ///
    /// B-T and the profiles above it need `SignOptions::timestamp_token` (a
    /// DER-encoded RFC 3161 token) and a TSA the engine does not fetch itself:
    /// there is no HTTP client in the signing path, by design (CLAIMS B09).
    /// Until those profiles are reachable from the pinned engine revision the
    /// options stay at their defaults on purpose -- the SDK refuses a profile
    /// it cannot produce instead of quietly downgrading to B-B, and the UI
    /// must not offer one either. See pdfluent-internal#362, #405.
    pub fn sign(
        &mut self,
        cert_path: &str,
        password: &str,
        reason: &str,
        output_path: &str,
    ) -> Result<(), String> {
        let cert_bytes = std::fs::read(cert_path)
            .map_err(|e| format!("Failed to read certificate file: {e}"))?;

        let signer =
            Pkcs12Signer::from_pkcs12(&cert_bytes, password).map_err(pkcs12_failure_message)?;

        let options = SignOptions {
            reason: if reason.is_empty() {
                None
            } else {
                Some(reason.to_string())
            },
            ..Default::default()
        };

        let signed_bytes = sign_pdf(&self.raw_bytes, &signer, &options)
            .map_err(|e| format!("Failed to sign PDF: {e}"))?;

        crate::atomic_file::replace(Path::new(output_path), &signed_bytes)
            .map_err(|e| format!("Failed to write signed PDF: {e}"))?;

        // Reload the signed document as the new active document.
        self.lopdf_doc = lopdf::Document::load_mem(&signed_bytes)
            .map_err(|e| format!("Failed to reload signed PDF: {e}"))?;
        self.pdf_doc = Arc::new(
            PdfDocument::open(signed_bytes.clone())
                .map_err(|e| format!("Failed to re-parse signed PDF: {e}"))?,
        );
        self.render_doc = Self::make_render_doc(&self.pdf_doc);
        self.signed_revision = Some(signed_bytes.clone());
        self.requires_full_rewrite = false;
        self.raw_bytes = signed_bytes;
        self.modified = false;
        // Replaces both documents without going through sync_after_mutation.
        self.invalidate_page_caches();
        // Signing wrote a new file and made it the open document; the steps
        // before it belong to the unsigned one. Undo starts again here.
        self.history.clear();
        self.mark_saved_fresh();

        Ok(())
    }

    /// The catalog dictionary, for the few reads that need the raw structure
    /// rather than the parsed document.
    fn catalog(&self) -> Option<&Dictionary> {
        let root = self
            .lopdf_doc
            .trailer
            .get(b"Root")
            .ok()?
            .as_reference()
            .ok()?;
        self.lopdf_doc.get_object(root).ok()?.as_dict().ok()
    }

    /// The AcroForm `/Fields` array, resolved through a reference if that is
    /// how the document stores it.
    fn acroform_fields(&self) -> Option<&Vec<Object>> {
        let acro_form = match self.catalog()?.get(b"AcroForm").ok()? {
            Object::Dictionary(dict) => dict,
            Object::Reference(id) => self.lopdf_doc.get_object(*id).ok()?.as_dict().ok()?,
            _ => return None,
        };
        match acro_form.get(b"Fields").ok()? {
            Object::Array(fields) => Some(fields),
            Object::Reference(id) => self.lopdf_doc.get_object(*id).ok()?.as_array().ok(),
            _ => None,
        }
    }

    /// Object ids of the signature dictionaries the catalog's `/Perms` names as
    /// usage rights: `/UR3`, and the `/UR` it replaced in PDF 1.6.
    fn usage_rights_signature_ids(&self) -> HashSet<ObjectId> {
        let mut ids = HashSet::new();
        let Some(catalog) = self.catalog() else {
            return ids;
        };
        let perms = match catalog.get(b"Perms") {
            Ok(Object::Dictionary(dict)) => Some(dict),
            Ok(Object::Reference(id)) => self
                .lopdf_doc
                .get_object(*id)
                .ok()
                .and_then(|o| o.as_dict().ok()),
            _ => None,
        };
        let Some(perms) = perms else {
            return ids;
        };
        for key in [b"UR3".as_ref(), b"UR".as_ref()] {
            if let Ok(Object::Reference(id)) = perms.get(key) {
                ids.insert(*id);
            }
        }
        ids
    }

    /// Whether this document is Reader-enabled: it carries a usage-rights
    /// signature, which any content edit destroys.
    ///
    /// Read before an edit, not after — the point of asking is to be able to
    /// say what the edit is about to cost.
    pub fn has_usage_rights_signature(&self) -> bool {
        !self.usage_rights_signature_ids().is_empty()
    }

    /// Verify all digital signatures in the document.
    ///
    /// Each result says which of the two promises it carries. `pdf-sign`
    /// reports them identically, and the difference is most of what the Sign
    /// panel can honestly say: an author signature attests to the content and
    /// stops an edit (#400); a usage-rights signature grants Reader features and
    /// is destroyed by one (#466). Showing the second as a green signature is
    /// how the app came to report something it had just broken.
    pub fn verify_signatures(&self) -> Vec<SignatureVerifyResult> {
        let results = validate_signatures(self.pdf_doc.pdf());

        let usage_rights_ids = self.usage_rights_signature_ids();
        let mut signature_fields = Vec::new();
        if let Some(fields) = self.acroform_fields() {
            collect_signature_fields(&self.lopdf_doc, fields, None, &mut signature_fields);
        }
        let usage_rights_names: HashSet<&str> = signature_fields
            .iter()
            .filter(|(_, id)| usage_rights_ids.contains(id))
            .map(|(name, _)| name.as_str())
            .collect();
        let author_names: HashSet<&str> = signature_fields
            .iter()
            .filter(|(_, id)| !usage_rights_ids.contains(id))
            .map(|(name, _)| name.as_str())
            .collect();
        // A name the AcroForm never offered. `pdf-sign` falls back to scanning
        // the objects when `/Fields` yields nothing — which is precisely the
        // Reader-enabled shape, an empty `/Fields` beside a `/Perms /UR3` — and
        // calls everything it finds that way `Signature1`. With no author field
        // anywhere in the form, those are the usage rights.
        let unnamed_are_usage_rights = !usage_rights_ids.is_empty() && author_names.is_empty();

        results
            .into_iter()
            .map(|r| {
                let (status_str, valid) = match &r.status {
                    ValidationStatus::Valid => ("valid".to_string(), true),
                    ValidationStatus::Invalid(reason) => (format!("invalid: {reason}"), false),
                    ValidationStatus::Unknown(reason) => (format!("unknown: {reason}"), false),
                };
                let usage_rights = if usage_rights_names.contains(r.field_name.as_str()) {
                    true
                } else if author_names.contains(r.field_name.as_str()) {
                    false
                } else {
                    unnamed_are_usage_rights
                };

                SignatureVerifyResult {
                    field_name: r.field_name,
                    signer: r.signer,
                    timestamp: r.timestamp,
                    status: status_str,
                    valid,
                    usage_rights,
                }
            })
            .collect()
    }

    // ── PDF/A compliance operations ──────────────────────────────────

    /// Validate the document against all PDF/A conformance levels.
    /// Detects the declared level from XMP metadata, or defaults to PDF/A-2b.
    pub fn validate_pdfa(&self) -> PdfAValidationResult {
        let pdf = self.pdf_doc.pdf();
        let level = pdf_compliance::detect_pdfa_level(pdf).unwrap_or(PdfALevel::A2b);
        pdfa_validation_result(&self.pdf_doc, level)
    }

    /// Convert the document to PDF/A and write it to `output_path`.
    ///
    /// A copy goes through the SDK's conversion pipeline; the open document is
    /// not touched. It used to be: the five passes this replaced ran against
    /// `self.lopdf_doc` in place and then called `sync_after_mutation`, so
    /// "Save as PDF/A…" silently replaced what the user had open with the
    /// archival rewrite, and a pass that failed half-way left them holding a
    /// half-converted document with no way back.
    ///
    /// `&self` rather than `&mut self` is what makes that promise checkable by
    /// the compiler instead of by a comment.
    pub fn convert_to_pdfa(
        &self,
        level: &str,
        output_path: &str,
    ) -> Result<PdfAConvertResult, String> {
        convert_doc_to_pdfa(self.clone_lopdf(), level, output_path)
    }

    // ── Encryption operations ────────────────────────────────────────

    /// Encrypt the document with user and owner passwords.
    pub fn encrypt(
        &mut self,
        user_password: &str,
        owner_password: &str,
        output_path: &str,
    ) -> Result<(), String> {
        let config = EncryptConfig {
            user_password: user_password.as_bytes().to_vec(),
            owner_password: owner_password.as_bytes().to_vec(),
            algorithm: EncryptionAlgorithm::Aes256,
            permissions: Permissions::allow_all(),
        };

        let mut output_bytes: Vec<u8> = Vec::new();
        // encrypt_and_save encrypts the document it is given in place; doing
        // that to the open document left every later edit and save working on
        // ciphertext. The copy is what gets encrypted.
        let mut copy = self.lopdf_doc.clone();
        copy.encryption_state = None;
        encrypt::encrypt_and_save(&mut copy, &config, &mut output_bytes)
            .map_err(|e| format!("Failed to encrypt PDF: {e}"))?;

        crate::atomic_file::replace(Path::new(output_path), &output_bytes)
            .map_err(|e| format!("Failed to write encrypted PDF: {e}"))?;

        Ok(())
    }

    /// What removing the password needs from the user (#726).
    ///
    /// Removing protection is an owner operation. A document that was opened
    /// with the owner password has already proved it, so asking again is noise;
    /// one opened with only the user password (or none) must be given the owner
    /// password, which is a different secret from the one that opened it.
    pub fn password_removal(&self) -> PasswordRemoval {
        if self.lopdf_doc.encryption_state.is_none() {
            PasswordRemoval::NotProtected
        } else if self.access.encrypted && self.access.owner {
            PasswordRemoval::Ready
        } else {
            PasswordRemoval::NeedsOwnerPassword
        }
    }

    /// Remove the document's password protection.
    ///
    /// The document arrives decrypted (lopdf decrypts on load and keeps the
    /// state to re-encrypt with on save), so removing the protection means
    /// proving the owner password and dropping that state, unless the document
    /// was already opened as owner (see `password_removal`). The check on
    /// `/Encrypt` this replaced never held after a load, so the command
    /// always answered "not encrypted".
    pub fn decrypt(&mut self, password: &str) -> Result<(), String> {
        let Some(state) = self.lopdf_doc.encryption_state.clone() else {
            return Err("Document is not encrypted".to_string());
        };
        let already_owner = self.password_removal() == PasswordRemoval::Ready;
        if !already_owner && !opened_as_owner(&self.lopdf_doc, &state, password) {
            return Err(PASSWORD_INCORRECT.to_string());
        }
        self.lopdf_doc.encryption_state = None;
        self.access = DocumentAccess::unrestricted();
        self.sync_after_mutation()
    }

    // ── Redaction operations ─────────────────────────────────────────

    /// Permanently redact rectangular areas on a page.
    /// `page_index` is 0-based; internally converted to 1-based for pdf-redact.
    /// `rects` contains `[x0, y0, x1, y1]` rectangles in PDF coordinates.
    pub fn redact_text(
        &mut self,
        page_index: u32,
        rects: &[[f32; 4]],
    ) -> Result<RedactReport, String> {
        if rects.is_empty() {
            return Err("At least one rectangle is required".to_string());
        }
        self.refuse_redaction_of_xfa()?;
        // The text the user can see under the boxes, located by the renderer,
        // which positions text through the full CTM. Taken before, to judge
        // the result after: see REDACTION_INCOMPLETE.
        let under_boxes = self.span_texts_under(page_index, rects)?;
        let backup = self.lopdf_doc.clone();
        let was_modified = self.modified;
        let was_full_rewrite = self.requires_full_rewrite;
        let was_state_id = self.state_id;

        let page_num = page_index + 1; // pdf-redact uses 1-based pages
        let mut redactor = Redactor::new();

        for r in rects {
            let area = RedactionArea::new(
                page_num,
                [r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64],
            );
            redactor.mark(area);
        }

        let report = redactor
            .apply(&mut self.lopdf_doc)
            .map_err(|e| format!("Redaction failed: {e}"))?;

        self.requires_full_rewrite = true;
        self.sync_after_mutation()?;

        // Fail closed. The engine's area filter places text by its text
        // matrix without the page's `cm`, so on most real pages (any content
        // drawn under a translated CTM) it removes nothing while drawing the
        // black box: the text stays in the file, extractable, under a box
        // that says it is gone. A redaction that removed no operation while
        // there was text under the box, or after which that text is still
        // extracted there, is undone and refused.
        let survivors = self.span_texts_under(page_index, rects)?;
        let incomplete = !under_boxes.is_empty()
            && (report.operations_removed == 0
                || survivors.iter().any(|t| under_boxes.contains(t)));
        if incomplete {
            self.lopdf_doc = backup;
            self.sync_after_mutation()?;
            self.modified = was_modified;
            self.requires_full_rewrite = was_full_rewrite;
            // A refused redaction changed nothing: no undo step for it.
            self.state_id = was_state_id;
            return Err(REDACTION_INCOMPLETE.to_string());
        }

        Ok(RedactReport {
            areas_redacted: report.areas_redacted,
            operations_removed: report.operations_removed,
            pages_affected: report.pages_affected,
            metadata_cleaned: report.metadata_cleaned,
        })
    }

    /// The trimmed text of every span on `page_index` whose box intersects one
    /// of `rects` (PDF user space, `[x0, y0, x1, y1]` in any corner order).
    fn span_texts_under(&mut self, page_index: u32, rects: &[[f32; 4]]) -> Result<Vec<String>, String> {
        let spans = self.extract_page_text_spans(page_index)?;
        Ok(spans
            .iter()
            .filter(|span| {
                let (sx0, sx1) = (span.x, span.x + span.width);
                let (sy0, sy1) = (span.y - span.height * 0.25, span.y + span.height * 0.85);
                rects.iter().any(|r| {
                    let (rx0, rx1) = (r[0].min(r[2]) as f64, r[0].max(r[2]) as f64);
                    let (ry0, ry1) = (r[1].min(r[3]) as f64, r[1].max(r[3]) as f64);
                    sx0 < rx1 && rx0 < sx1 && sy0 < ry1 && ry0 < sy1
                })
            })
            .map(|span| span.text.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect())
    }

    /// See [`XFA_REDACTION_NEEDS_FLATTEN`].
    fn refuse_redaction_of_xfa(&self) -> Result<(), String> {
        if pdf_engine::xfa::has_xfa(&self.pdf_doc) {
            return Err(XFA_REDACTION_NEEDS_FLATTEN.to_string());
        }
        Ok(())
    }

    /// Search for text matching `query` and redact all occurrences.
    pub fn redact_search(&mut self, query: &str) -> Result<SearchRedactReport, String> {
        self.refuse_redaction_of_xfa()?;
        let backup = self.lopdf_doc.clone();
        let was_modified = self.modified;
        let was_full_rewrite = self.requires_full_rewrite;
        let was_state_id = self.state_id;
        let options = pdf_redact::RedactSearchOptions::default();
        let report = pdf_redact::search_and_redact(&mut self.lopdf_doc, query, &options)
            .map_err(|e| format!("Search redaction failed: {e}"))?;
        // A note written on the redacted words quotes them; it goes too.
        crate::redact_notes::drop_notes_quoting(&mut self.lopdf_doc, query);

        self.requires_full_rewrite = true;
        self.sync_after_mutation()?;

        // Fail closed. The engine matches inside one text operator; a term
        // split across operators (kerning arrays, one show-text per word) is
        // not found, or found only in part, and the box drawn over the rest
        // would say the text is gone while it stays extractable. Whatever the
        // report says, the term must not be in the page text any more.
        let mut survives = false;
        for page in 0..self.page_count() as u32 {
            if self.extract_page_text(page)?.contains(query) {
                survives = true;
                break;
            }
        }
        if survives {
            self.lopdf_doc = backup;
            self.sync_after_mutation()?;
            self.modified = was_modified;
            self.requires_full_rewrite = was_full_rewrite;
            // A refused redaction changed nothing: no undo step for it.
            self.state_id = was_state_id;
            return Err(REDACTION_INCOMPLETE.to_string());
        }

        Ok(SearchRedactReport {
            matches_found: report.matches_found,
            areas_redacted: report.areas_redacted,
            operations_removed: report.operations_removed,
            pages_affected: report.pages_affected,
            metadata_cleaned: report.metadata_cleaned,
        })
    }

    /// The extracted text of every page, in order. The model runs on this
    /// outside the document lock, so a slow scan never blocks editing.
    pub fn page_texts(&self) -> Result<Vec<String>, String> {
        (0..self.page_count() as u32).map(|p| self.extract_page_text(p)).collect()
    }

    /// Personal data the validator layer can prove in the document's text
    /// (IBANs, cards, national IDs, birth dates, e-mail addresses, phone
    /// numbers), each distinct text once, in reading order. Read-only; nothing
    /// is marked or removed until [`Self::redact_pii`]. The model-assisted
    /// scan is `pii_candidates_from_pages` with the model passed in.
    pub fn detect_pii(&self) -> Result<Vec<PiiCandidate>, String> {
        pii_candidates_from_pages(&self.page_texts()?, None)
    }

    /// Redact reviewed candidates that the validator layer itself reports.
    pub fn redact_pii(&mut self, texts: &[String]) -> Result<PiiRedactReport, String> {
        self.redact_pii_reviewed(texts, &|t| {
            let ms = crate::pii::detect(t);
            ms.len() == 1 && ms[0].start == 0 && ms[0].end == t.len()
        })
    }

    /// Redact the reviewed candidates through the search redaction, which
    /// removes the text from the page content, and check the result: all or
    /// nothing. Every text must be one the detector itself proposed
    /// (`is_proposed`; this is not a free-form search), and after the
    /// redaction none of them may still be extractable, or the document is put
    /// back as it was.
    pub fn redact_pii_reviewed(
        &mut self,
        texts: &[String],
        is_proposed: &dyn Fn(&str) -> bool,
    ) -> Result<PiiRedactReport, String> {
        if texts.is_empty() {
            return Err("Select at least one item to redact".to_string());
        }
        for t in texts {
            if t.trim().is_empty() || !is_proposed(t) {
                return Err(format!("Not a detected item: {t:?}"));
            }
        }
        self.refuse_redaction_of_xfa()?;
        let backup = self.lopdf_doc.clone();
        let was_modified = self.modified;
        let was_full_rewrite = self.requires_full_rewrite;
        let was_state_id = self.state_id;

        let mut report = PiiRedactReport { texts_redacted: 0, matches_found: 0, operations_removed: 0, pages_affected: 0 };
        let outcome = (|| -> Result<(), String> {
            for t in texts {
                let r = self.redact_search(t)?;
                if r.matches_found == 0 {
                    return Err(format!("redaction-incomplete: {t:?} was not found in the page content"));
                }
                report.texts_redacted += 1;
                report.matches_found += r.matches_found;
                report.operations_removed += r.operations_removed;
                report.pages_affected = report.pages_affected.max(r.pages_affected);
            }
            for page in 0..self.page_count() as u32 {
                let text = self.extract_page_text(page)?;
                if texts.iter().any(|t| text.contains(t.as_str())) {
                    return Err(REDACTION_INCOMPLETE.to_string());
                }
            }
            Ok(())
        })();
        if let Err(e) = outcome {
            self.lopdf_doc = backup;
            self.sync_after_mutation()?;
            self.modified = was_modified;
            self.requires_full_rewrite = was_full_rewrite;
            self.state_id = was_state_id;
            return Err(e);
        }
        Ok(report)
    }

    /// Permanently apply all pending `/Subtype /Redact` annotations.
    ///
    /// Iterates every page, collects all Redact annotation rectangles, feeds
    /// them to `pdf_redact::Redactor`, then removes the annotation objects
    /// from each page's `/Annots` array.  After a successful call all marked
    /// content is permanently destroyed and no Redact annotations remain.
    pub fn apply_redactions(&mut self) -> Result<RedactReport, String> {
        // Step 1 — collect (page_1based, rect, annot_obj_id) for every
        // /Subtype /Redact annotation across all pages.
        let pages: std::collections::BTreeMap<u32, lopdf::ObjectId> = self.lopdf_doc.get_pages();

        struct Entry {
            page_num: u32,
            rect: [f64; 4],
            annot_obj_id: lopdf::ObjectId,
        }
        let mut entries: Vec<Entry> = Vec::new();

        for (&page_num, &page_id) in &pages {
            // Clone the /Annots array so we don't hold a borrow while iterating.
            let annots_arr: Vec<lopdf::Object> = {
                let page_obj = match self.lopdf_doc.get_object(page_id) {
                    Ok(o) => o,
                    Err(_) => continue,
                };
                let dict = match page_obj.as_dict() {
                    Ok(d) => d,
                    Err(_) => continue,
                };
                match dict.get(b"Annots") {
                    Ok(lopdf::Object::Reference(arr_id)) => {
                        let arr_id = *arr_id;
                        match self.lopdf_doc.get_object(arr_id) {
                            Ok(lopdf::Object::Array(arr)) => arr.clone(),
                            _ => continue,
                        }
                    }
                    Ok(lopdf::Object::Array(arr)) => arr.clone(),
                    _ => continue,
                }
            };

            for ann_obj in &annots_arr {
                let ann_id = match ann_obj {
                    lopdf::Object::Reference(id) => *id,
                    _ => continue,
                };
                let ann_dict = match self.lopdf_doc.get_object(ann_id) {
                    Ok(o) => match o.as_dict() {
                        Ok(d) => d.clone(),
                        Err(_) => continue,
                    },
                    Err(_) => continue,
                };
                let is_redact = ann_dict
                    .get(b"Subtype")
                    .ok()
                    .and_then(|v| v.as_name().ok())
                    .map(|n| n == b"Redact")
                    .unwrap_or(false);
                if !is_redact {
                    continue;
                }
                // Extract /Rect [x0 y0 x1 y1]
                let rect_arr = match ann_dict.get(b"Rect").ok().and_then(|v| v.as_array().ok()) {
                    Some(a) if a.len() == 4 => a.clone(),
                    _ => continue,
                };
                let mut r = [0.0f64; 4];
                for (i, v) in rect_arr.iter().enumerate() {
                    r[i] = match v {
                        lopdf::Object::Real(f) => *f as f64,
                        lopdf::Object::Integer(n) => *n as f64,
                        _ => 0.0,
                    };
                }
                entries.push(Entry {
                    page_num,
                    rect: r,
                    annot_obj_id: ann_id,
                });
            }
        }

        if entries.is_empty() {
            return Ok(RedactReport {
                areas_redacted: 0,
                operations_removed: 0,
                pages_affected: 0,
                metadata_cleaned: false,
            });
        }
        self.refuse_redaction_of_xfa()?;

        // Same fail-closed check as redact_text: what text is under the boxes
        // now, per page, to judge the result against.
        let mut boxes_per_page: std::collections::BTreeMap<u32, Vec<[f32; 4]>> =
            std::collections::BTreeMap::new();
        for e in &entries {
            boxes_per_page
                .entry(e.page_num - 1)
                .or_default()
                .push([e.rect[0] as f32, e.rect[1] as f32, e.rect[2] as f32, e.rect[3] as f32]);
        }
        let mut under_boxes: Vec<(u32, Vec<String>)> = Vec::new();
        for (page_index, rects) in &boxes_per_page {
            under_boxes.push((*page_index, self.span_texts_under(*page_index, rects)?));
        }
        let backup = self.lopdf_doc.clone();
        let was_modified = self.modified;
        let was_full_rewrite = self.requires_full_rewrite;
        let was_state_id = self.state_id;

        // Step 2 — permanently burn all rectangles into the PDF content.
        let mut redactor = Redactor::new();
        for e in &entries {
            redactor.mark(RedactionArea::new(e.page_num, e.rect));
        }
        let report = redactor
            .apply(&mut self.lopdf_doc)
            .map_err(|e| format!("apply_redactions: {e}"))?;
        self.requires_full_rewrite = true;

        // Step 3 — remove Redact annotation objects from all /Annots arrays.
        let redact_ids: std::collections::HashSet<lopdf::ObjectId> =
            entries.iter().map(|e| e.annot_obj_id).collect();

        let pages_cleanup: std::collections::BTreeMap<u32, lopdf::ObjectId> =
            self.lopdf_doc.get_pages();

        for &page_id in pages_cleanup.values() {
            let annots_entry = match self.lopdf_doc.get_object(page_id) {
                Ok(o) => match o.as_dict() {
                    Ok(d) => d.get(b"Annots").ok().cloned(),
                    Err(_) => None,
                },
                Err(_) => None,
            };
            match annots_entry {
                Some(lopdf::Object::Reference(arr_id)) => {
                    if let Ok(lopdf::Object::Array(ref mut arr)) =
                        self.lopdf_doc.get_object_mut(arr_id)
                    {
                        arr.retain(|item| {
                            if let lopdf::Object::Reference(id) = item {
                                !redact_ids.contains(id)
                            } else {
                                true
                            }
                        });
                    }
                }
                Some(lopdf::Object::Array(_)) => {
                    if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
                        self.lopdf_doc.get_object_mut(page_id)
                    {
                        if let Ok(lopdf::Object::Array(ref mut arr)) = dict.get_mut(b"Annots") {
                            arr.retain(|item| {
                                if let lopdf::Object::Reference(id) = item {
                                    !redact_ids.contains(id)
                                } else {
                                    true
                                }
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        self.sync_after_mutation()?;

        let had_text = under_boxes.iter().any(|(_, texts)| !texts.is_empty());
        let mut survived = false;
        for (page_index, texts) in &under_boxes {
            let now = self.span_texts_under(*page_index, &boxes_per_page[page_index])?;
            survived |= now.iter().any(|t| texts.contains(t));
        }
        if had_text && (report.operations_removed == 0 || survived) {
            self.lopdf_doc = backup;
            self.sync_after_mutation()?;
            self.modified = was_modified;
            self.requires_full_rewrite = was_full_rewrite;
            // A refused redaction changed nothing: no undo step for it.
            self.state_id = was_state_id;
            return Err(REDACTION_INCOMPLETE.to_string());
        }

        Ok(RedactReport {
            areas_redacted: report.areas_redacted,
            operations_removed: report.operations_removed,
            pages_affected: report.pages_affected,
            metadata_cleaned: report.metadata_cleaned,
        })
    }

    // ── Extraction operations ─────────────────────────────────────────

    /// Extract all images from the document and save them to `output_dir`.
    /// Returns metadata about each extracted image including its file path.
    pub fn extract_images(&self, output_dir: &str) -> Result<Vec<ExtractedImageInfo>, String> {
        let output_path = Path::new(output_dir);
        if !output_path.exists() {
            std::fs::create_dir_all(output_path)
                .map_err(|e| format!("Failed to create output directory: {e}"))?;
        }

        let images = pdf_extract::extract_all_images(&self.lopdf_doc)
            .map_err(|e| format!("Failed to extract images: {e}"))?;

        let mut results = Vec::new();
        for (i, img) in images.iter().enumerate() {
            let ext = match img.filter {
                ImageFilter::Jpeg => "jpg",
                ImageFilter::Jpx => "jp2",
                _ => "png",
            };
            let filename = format!("image_p{}_{}.{}", img.page, i, ext);
            let file_path = output_path.join(&filename);

            match img.filter {
                ImageFilter::Jpeg | ImageFilter::Jpx => {
                    // Write raw compressed bytes directly.
                    std::fs::write(&file_path, &img.data)
                        .map_err(|e| format!("Failed to write image {filename}: {e}"))?;
                }
                _ => {
                    // Convert raw pixel data to PNG.
                    let channels: u32 = match img.color_space.as_str() {
                        "DeviceGray" => 1,
                        "DeviceRGB" => 3,
                        "DeviceCMYK" => 4,
                        _ => 3,
                    };
                    let expected_len = (img.width * img.height * channels) as usize;
                    if img.data.len() >= expected_len && img.width > 0 && img.height > 0 {
                        if channels == 3 {
                            if let Some(rgb_img) =
                                image::RgbImage::from_raw(img.width, img.height, img.data.clone())
                            {
                                rgb_img
                                    .save_with_format(&file_path, ImageFormat::Png)
                                    .map_err(|e| format!("Failed to save image {filename}: {e}"))?;
                            } else {
                                std::fs::write(&file_path, &img.data).map_err(|e| {
                                    format!("Failed to write raw image {filename}: {e}")
                                })?;
                            }
                        } else if channels == 1 {
                            if let Some(gray_img) =
                                image::GrayImage::from_raw(img.width, img.height, img.data.clone())
                            {
                                gray_img
                                    .save_with_format(&file_path, ImageFormat::Png)
                                    .map_err(|e| format!("Failed to save image {filename}: {e}"))?;
                            } else {
                                std::fs::write(&file_path, &img.data).map_err(|e| {
                                    format!("Failed to write raw image {filename}: {e}")
                                })?;
                            }
                        } else {
                            // CMYK or other: write raw bytes.
                            std::fs::write(&file_path, &img.data).map_err(|e| {
                                format!("Failed to write raw image {filename}: {e}")
                            })?;
                        }
                    } else {
                        // Data length mismatch — write raw bytes.
                        std::fs::write(&file_path, &img.data)
                            .map_err(|e| format!("Failed to write raw image {filename}: {e}"))?;
                    }
                }
            }

            results.push(ExtractedImageInfo {
                page: img.page,
                width: img.width,
                height: img.height,
                color_space: img.color_space.clone(),
                path: file_path.to_string_lossy().to_string(),
            });
        }

        Ok(results)
    }

    /// Export a single page as an image (PNG or JPEG) to the given path.
    pub fn export_page_as_image(
        &self,
        page_index: u32,
        format: &str,
        output_path: &str,
    ) -> Result<(), String> {
        let dpi = 150.0; // Good quality default for export
        let options = RenderOptions {
            dpi,
            render_annotations: true,
            ..Default::default()
        };

        let rendered = self
            .pdf_doc
            .render_page(page_index as usize, &options)
            .map_err(|e| format!("Failed to render page {page_index}: {e}"))?;

        let img =
            image::RgbaImage::from_raw(rendered.width, rendered.height, rendered.pixels.clone())
                .ok_or("Failed to create image from rendered pixels")?;

        let image_format = match format.to_lowercase().as_str() {
            "jpeg" | "jpg" => ImageFormat::Jpeg,
            "png" => ImageFormat::Png,
            _ => {
                return Err(format!(
                    "Unsupported image format: {format}. Use png or jpeg."
                ))
            }
        };

        // JPEG has no alpha channel, and the encoder refuses an RGBA buffer
        // outright: every "Export as JPG" failed with "does not support the
        // color type Rgba8" until this flattened the page onto white first.
        // tests/exports_keep_their_content.rs exports a JPEG and decodes it.
        let saved = if image_format == ImageFormat::Jpeg {
            let mut rgb = image::RgbImage::new(img.width(), img.height());
            for (dst, src) in rgb.pixels_mut().zip(img.pixels()) {
                let [r, g, b, a] = src.0;
                let a = u16::from(a);
                let over_white = |c: u8| ((u16::from(c) * a + 255 * (255 - a)) / 255) as u8;
                *dst = image::Rgb([over_white(r), over_white(g), over_white(b)]);
            }
            rgb.save_with_format(output_path, image_format)
        } else {
            img.save_with_format(output_path, image_format)
        };
        saved.map_err(|e| format!("Failed to save image: {e}"))?;

        Ok(())
    }

    // ── Conversion operations ─────────────────────────────────────────

    /// Clone the underlying lopdf document so a heavy export (DOCX/XLSX/PPTX)
    /// can run on a worker thread without holding the document mutex or blocking
    /// the UI. The clone is a one-time in-memory copy; the conversion itself
    /// (image extraction + zip) is what must stay off the main thread.
    pub fn clone_lopdf(&self) -> lopdf::Document {
        self.lopdf_doc.clone()
    }

    // ── E-invoicing operations ────────────────────────────────────────

    /// Extract ZUGFeRD/Factur-X invoice data from the document, if present.
    ///
    /// Checks for embedded XML attachments with standard filenames
    /// (`factur-x.xml`, `ZUGFeRD-invoice.xml`, `xrechnung.xml`) and parses
    /// the CII XML into structured invoice data.
    pub fn extract_invoice_data(&self) -> Result<Option<InvoiceData>, String> {
        let filenames = ["factur-x.xml", "ZUGFeRD-invoice.xml", "xrechnung.xml"];

        let mut xml_data: Option<Vec<u8>> = None;
        for filename in &filenames {
            match pdf_invoice::embed::extract_xml_attachment(&self.lopdf_doc, filename) {
                Ok(Some(data)) => {
                    xml_data = Some(data);
                    break;
                }
                Ok(None) => continue,
                Err(_) => continue,
            }
        }

        let data = match xml_data {
            Some(d) => d,
            None => return Ok(None),
        };

        let xml_str =
            String::from_utf8(data).map_err(|e| format!("Invoice XML is not valid UTF-8: {e}"))?;

        let invoice = pdf_invoice::zugferd::ZugferdInvoice::from_xml(&xml_str)
            .map_err(|e| format!("Failed to parse invoice XML: {e}"))?;

        let profile_str = match invoice.profile {
            pdf_invoice::zugferd::ZugferdProfile::Minimum => "Minimum",
            pdf_invoice::zugferd::ZugferdProfile::BasicWL => "BasicWL",
            pdf_invoice::zugferd::ZugferdProfile::Basic => "Basic",
            pdf_invoice::zugferd::ZugferdProfile::EN16931 => "EN16931",
            pdf_invoice::zugferd::ZugferdProfile::Extended => "Extended",
        };

        let line_items: Vec<InvoiceLineItem> = invoice
            .line_items
            .iter()
            .map(|li| InvoiceLineItem {
                id: li.id.clone(),
                description: li.description.clone(),
                quantity: li.quantity,
                unit_code: li.unit_code.clone(),
                unit_price: li.unit_price,
                line_total: li.line_total,
                tax_rate: li.tax_rate,
                tax_category: li.tax_category.code().to_string(),
            })
            .collect();

        let seller = InvoiceParty {
            name: invoice.seller.name.clone(),
            street: invoice.seller.address.street.clone(),
            city: invoice.seller.address.city.clone(),
            postal_code: invoice.seller.address.postal_code.clone(),
            country_code: invoice.seller.address.country_code.clone(),
            tax_id: invoice.seller.tax_id.clone(),
            registration_id: invoice.seller.registration_id.clone(),
            email: invoice.seller.email.clone(),
        };

        let buyer = InvoiceParty {
            name: invoice.buyer.name.clone(),
            street: invoice.buyer.address.street.clone(),
            city: invoice.buyer.address.city.clone(),
            postal_code: invoice.buyer.address.postal_code.clone(),
            country_code: invoice.buyer.address.country_code.clone(),
            tax_id: invoice.buyer.tax_id.clone(),
            registration_id: invoice.buyer.registration_id.clone(),
            email: invoice.buyer.email.clone(),
        };

        let payment_terms = invoice
            .payment_terms
            .as_ref()
            .and_then(|pt| pt.description.clone());

        Ok(Some(InvoiceData {
            profile: profile_str.to_string(),
            invoice_number: invoice.invoice_number,
            type_code: invoice.type_code,
            issue_date: invoice.issue_date.format("%Y-%m-%d").to_string(),
            seller_name: seller.name.clone(),
            buyer_name: buyer.name.clone(),
            currency: invoice.currency,
            tax_basis_total: invoice.tax_basis_total,
            tax_total: invoice.tax_total,
            grand_total: invoice.grand_total,
            due_payable: invoice.due_payable,
            line_items,
            seller,
            buyer,
            payment_terms,
            buyer_reference: invoice.buyer_reference,
        }))
    }

    /// Validate the embedded ZUGFeRD/Factur-X invoice XML against EN 16931 rules.
    ///
    /// Returns `None` if no invoice XML is embedded.
    pub fn validate_invoice_data(&self) -> Result<Option<InvoiceValidationResult>, String> {
        let filenames = ["factur-x.xml", "ZUGFeRD-invoice.xml", "xrechnung.xml"];

        let mut xml_data: Option<Vec<u8>> = None;
        for filename in &filenames {
            match pdf_invoice::embed::extract_xml_attachment(&self.lopdf_doc, filename) {
                Ok(Some(data)) => {
                    xml_data = Some(data);
                    break;
                }
                Ok(None) => continue,
                Err(_) => continue,
            }
        }

        let data = match xml_data {
            Some(d) => d,
            None => return Ok(None),
        };

        let xml_str =
            String::from_utf8(data).map_err(|e| format!("Invoice XML is not valid UTF-8: {e}"))?;

        let invoice = pdf_invoice::zugferd::ZugferdInvoice::from_xml(&xml_str)
            .map_err(|e| format!("Failed to parse invoice XML: {e}"))?;

        let report = invoice.validate_full();

        let profile_str = match invoice.profile {
            pdf_invoice::zugferd::ZugferdProfile::Minimum => "Minimum",
            pdf_invoice::zugferd::ZugferdProfile::BasicWL => "BasicWL",
            pdf_invoice::zugferd::ZugferdProfile::Basic => "Basic",
            pdf_invoice::zugferd::ZugferdProfile::EN16931 => "EN16931",
            pdf_invoice::zugferd::ZugferdProfile::Extended => "Extended",
        };

        let issues: Vec<InvoiceValidationIssue> = report
            .issues
            .iter()
            .map(|issue| InvoiceValidationIssue {
                rule: issue.rule.clone(),
                severity: match issue.severity {
                    pdf_invoice::validation::Severity::Error => "error".to_string(),
                    pdf_invoice::validation::Severity::Warning => "warning".to_string(),
                },
                message: issue.message.clone(),
            })
            .collect();

        Ok(Some(InvoiceValidationResult {
            valid: report.is_valid(),
            profile: profile_str.to_string(),
            error_count: report.error_count(),
            warning_count: report.warning_count(),
            issues,
        }))
    }

    // ── Metadata operations ────────────────────────────────────────────

    /// Write title and/or author into the PDF Info dictionary (lopdf side).
    /// Passing `None` for a field leaves it unchanged.
    pub fn set_document_info(
        &mut self,
        title: Option<String>,
        author: Option<String>,
    ) -> Result<(), String> {
        // Resolve or create the Info dictionary object.
        // Clone to drop the immutable borrow before we call get_object_mut.
        let info_id = match self.lopdf_doc.trailer.get(b"Info").ok().cloned() {
            Some(lopdf::Object::Reference(id)) => id,
            _ => {
                // No Info dict yet — create one and link it from the trailer.
                let dict = lopdf::Dictionary::new();
                let id = self.lopdf_doc.add_object(lopdf::Object::Dictionary(dict));
                self.lopdf_doc
                    .trailer
                    .set(b"Info", lopdf::Object::Reference(id));
                id
            }
        };

        if let Ok(lopdf::Object::Dictionary(ref mut dict)) = self.lopdf_doc.get_object_mut(info_id)
        {
            if let Some(t) = title {
                dict.set(
                    b"Title",
                    lopdf::Object::String(t.into_bytes(), lopdf::StringFormat::Literal),
                );
            }
            if let Some(a) = author {
                dict.set(
                    b"Author",
                    lopdf::Object::String(a.into_bytes(), lopdf::StringFormat::Literal),
                );
            }
        }

        // Through the sync, so the metadata and attachment readers (which
        // read the re-parsed view) see the change at once.
        self.sync_after_mutation()
    }

    /// Remove sensitive metadata from the document.
    ///
    /// Strips `/Author`, `/Creator`, `/Subject`, and `/Keywords` from the
    /// `/Info` dictionary and removes the document-level XMP metadata stream
    /// from the document catalog.  Useful before sharing a redacted document.
    pub fn redact_metadata(&mut self) -> Result<(), String> {
        const FIELDS: &[&[u8]] = &[
            b"Author", b"Title", b"Subject", b"Keywords", b"Creator", b"Producer",
        ];
        // The old /Info and XMP must not survive in an earlier revision.
        self.requires_full_rewrite = true;

        // Strip the personal fields from the /Info dictionary. The title goes
        // too: "Salary review J. Jansen" is as personal as the author (J-66).
        if let Some(lopdf::Object::Reference(info_id)) =
            self.lopdf_doc.trailer.get(b"Info").ok().cloned()
        {
            if let Ok(lopdf::Object::Dictionary(ref mut dict)) =
                self.lopdf_doc.get_object_mut(info_id)
            {
                for field in FIELDS {
                    dict.remove(field);
                }
            }
        }

        // Remove the XMP metadata stream from the document catalog so that
        // no author/creator information leaks via embedded XML.
        let catalog_id = match self.lopdf_doc.trailer.get(b"Root").ok().cloned() {
            Some(lopdf::Object::Reference(id)) => id,
            _ => return self.sync_after_mutation(),
        };
        if let Ok(lopdf::Object::Dictionary(ref mut catalog)) =
            self.lopdf_doc.get_object_mut(catalog_id)
        {
            catalog.remove(b"Metadata");
        }

        self.sync_after_mutation()
    }

    // ── Text mutation ─────────────────────────────────────────────────

    /// Replace one occurrence of `original_text` on a page through the SDK's
    /// `text_edit` session (find → stage → commit).
    ///
    /// The session is what makes the edit addressable: the page's occurrences
    /// are enumerated, `anchor` picks the one the user was pointing at, and the
    /// commit either applies that single edit or leaves the document untouched
    /// and says why. The previous route counted replacements and could not tell
    /// two occurrences of a word apart, so editing the second line rewrote the
    /// first as well.
    ///
    /// Policy for the editor (see the ticket): `InjectStandard` font fallback,
    /// which keeps today's hit rate but reports the substitution instead of
    /// hiding it; `AllOrNothing`, because there is only ever one staged edit;
    /// `RejectSignedDocuments`, because silently invalidating a signature is
    /// not a service; `Reject` for `/ActualText`, the only policy there is.
    pub fn replace_text_span(
        &mut self,
        page_index: u32,
        original_text: &str,
        replacement_text: &str,
        anchor: Option<SpanAnchor>,
    ) -> Result<TextReplaceResult, String> {
        use pdf_manip::text_edit::{
            begin_text_edit, CommitPolicy, DocumentRevision, FitPolicy, FontFallback,
            ReplaceOptions, SignaturePolicy, TaggedTextPolicy, TextQuery,
        };

        if original_text.is_empty() {
            return Ok(TextReplaceResult::reason("empty-original-text"));
        }

        // pdf-manip pages are 1-based while TypeScript page indexes are 0-based.
        let page_num = page_index + 1;
        let pages = self.lopdf_doc.get_pages();
        let Some(&page_id) = pages.get(&page_num) else {
            return Ok(TextReplaceResult::reason("page-not-found"));
        };
        if self.lopdf_doc.get_page_contents(page_id).is_empty() {
            return Ok(TextReplaceResult::reason("no-content-stream"));
        }

        // Read before the writer touches anything: after the commit the
        // question "was this document Reader-enabled?" can no longer be asked
        // of the document, only of what we remembered.
        let usage_rights = self.has_usage_rights_signature();

        // Match ids never leave this call, so the revision only has to be
        // internally consistent within it. Hashing the document on every
        // keystroke would cost more than the edit itself; a real revision
        // belongs with the caching work in the performance story.
        let revision = DocumentRevision::from_source_bytes(&[]);
        let mut session = match begin_text_edit(&mut self.lopdf_doc, revision) {
            Ok(session) => session,
            Err(e) => return Ok(TextReplaceResult::refused(&e)),
        };
        let matches =
            match session.find_text(TextQuery::exact(original_text).pages(page_num..=page_num)) {
                Ok(matches) => matches,
                Err(e) => return Ok(TextReplaceResult::refused(&e)),
            };
        if matches.is_empty() {
            return Ok(TextReplaceResult::reason("text-not-found-in-content-stream"));
        }

        let count = matches.len();
        let index = pick_occurrence(&matches, anchor);
        let target = matches[index].id.clone();
        let options = ReplaceOptions {
            fit: FitPolicy::Exact,
            font_fallback: FontFallback::InjectStandard,
            commit_policy: CommitPolicy::AllOrNothing,
            signature_policy: SignaturePolicy::RejectSignedDocuments,
            tagged_text_policy: TaggedTextPolicy::Reject,
        };
        if let Err(e) = session.stage_replace(&target, replacement_text, options) {
            return Ok(TextReplaceResult::refused(&e).with_occurrence(index, count));
        }

        match session.commit() {
            Ok(report) => {
                // The engine promises `matches_found == applied + failed`. If
                // that ever stops holding, the honest answer is an error, not a
                // `replaced: true` covering an edit nobody can account for.
                if report.replacements_applied != 1
                    || report.matches_found
                        != report.replacements_applied + report.replacements_failed
                {
                    return Ok(TextReplaceResult::reason("internal-error")
                        .with_detail(format!(
                            "the writer staged 1 edit and reported {} applied and {} failed out of {}",
                            report.replacements_applied,
                            report.replacements_failed,
                            report.matches_found
                        ))
                        .with_occurrence(index, count));
                }
                self.sync_after_mutation()?;
                Ok(TextReplaceResult::applied(
                    &report,
                    index,
                    count,
                    usage_rights,
                ))
            }
            Err(commit) => Ok(TextReplaceResult::refused(&commit.error)
                .with_detail_from(&commit.results)
                .with_occurrence(index, count)),
        }
    }

    /// The extraction engine's blocks on one page (#640), for the editor's
    /// paragraph grouping. Read-only.
    pub fn page_text_blocks(&self, page_index: u32) -> Result<Vec<TextBlockDto>, String> {
        let blocks = self
            .pdf_doc
            .extract_page_blocks(page_index as usize, 0)
            .map_err(|e| format!("Failed to segment page {page_index}: {e}"))?;
        Ok(blocks
            .into_iter()
            .map(|b| TextBlockDto { kind: block_kind_name(&b.kind).to_string(), bbox: b.bbox })
            .collect())
    }

    /// Replace a whole paragraph of several lines with `replacement` (J-42).
    ///
    /// The SDK edits one text run at a time and can reflow a replacement
    /// inside the width of the block it sits in (`FitPolicy::ReflowInBounds`,
    /// Acrobat's text-box behaviour). A paragraph edit is therefore one
    /// transaction of N staged edits, `AllOrNothing`: if any line cannot be
    /// found or edited, nothing changes.
    ///
    /// The SDK breaks the text into lines; this keeps the lines it breaks in
    /// the paragraph's own lines (same positions, same line spacing) and only
    /// hands lines beyond the original count to the SDK's reflow, which adds
    /// them at the block's measured line spacing. See
    /// [`Self::planned_paragraph_texts`]. If the breaks cannot be read back,
    /// the first line takes the whole text and the SDK places every line.
    ///
    /// Hard line breaks the user typed are kept as spaces: the reflow decides
    /// where lines break, inside the paragraph's width.
    pub fn replace_paragraph(
        &mut self,
        page_index: u32,
        lines: &[ParagraphLine],
        replacement_text: &str,
    ) -> Result<TextReplaceResult, String> {
        let lines: Vec<&ParagraphLine> = lines.iter().filter(|l| !l.text.trim().is_empty()).collect();
        match lines.len() {
            0 => return Ok(TextReplaceResult::reason("empty-original-text")),
            1 => {
                let only = lines[0];
                return self.replace_text_span(page_index, &only.text, replacement_text, only.anchor);
            }
            _ => {}
        }
        let page_num = page_index + 1;
        let pages = self.lopdf_doc.get_pages();
        let Some(&page_id) = pages.get(&page_num) else {
            return Ok(TextReplaceResult::reason("page-not-found"));
        };
        if self.lopdf_doc.get_page_contents(page_id).is_empty() {
            return Ok(TextReplaceResult::reason("no-content-stream"));
        }
        let usage_rights = self.has_usage_rights_signature();
        let flowing: String = replacement_text.split_whitespace().collect::<Vec<_>>().join(" ");

        let texts = self
            .planned_paragraph_texts(page_num, &lines, &flowing)
            .unwrap_or_else(|| reflow_in_first_line(lines.len(), &flowing));
        let report = match stage_paragraph(&mut self.lopdf_doc, page_num, &lines, &texts) {
            Ok(report) => report,
            Err(refused) => return Ok(refused),
        };
        if report.replacements_applied != lines.len() {
            return Ok(TextReplaceResult::reason("internal-error").with_detail(format!(
                "the writer staged {} edits and reported {} applied",
                lines.len(),
                report.replacements_applied
            )));
        }
        self.sync_after_mutation()?;
        Ok(TextReplaceResult::applied(&report, 0, 1, usage_rights))
    }

    /// One text per paragraph line that keeps the paragraph's own line
    /// spacing, or `None` when that cannot be worked out (the caller then
    /// leaves the whole reflow to the SDK).
    ///
    /// A run carries no leading, so the SDK reflow used to add lines at a fixed
    /// 1.2 x font size; it now measures the block's own spacing, but only for
    /// the lines it adds. The lines the paragraph already has are not the
    /// SDK's to place, so the SDK's reflow is run on a scratch copy, only to
    /// learn where it breaks the lines; the real edit then puts each broken line into the original line it replaces, which
    /// keeps position and spacing by construction. Only lines beyond the
    /// original count have no line to go to; those are left to the SDK's
    /// reflow from the last original line, at the block's measured spacing.
    fn planned_paragraph_texts(
        &mut self,
        page_num: u32,
        lines: &[&ParagraphLine],
        flowing: &str,
    ) -> Option<Vec<(String, pdf_manip::text_edit::FitPolicy)>> {
        let before = self.page_runs(page_num).ok()?;
        let first = locate_line_run(&before, lines[0])?;
        let mut scratch = self.lopdf_doc.clone();
        stage_paragraph(&mut scratch, page_num, lines, &reflow_in_first_line(lines.len(), flowing)).ok()?;
        let after = pdf_manip::text_run::extract_page_text_runs(&scratch, page_num).ok()?;
        let wrapped = wrapped_lines_from(&after, (first.x, first.y), first.font_size, flowing)?;
        Some(texts_per_original_line(lines.len(), wrapped))
    }

    // ── Text formatting (G5) ─────────────────────────────────────────

    /// Change the font size and/or fill color of the first content-stream
    /// text run whose text matches `original_text` on `page_index` (0-based).
    ///
    /// Uses `extract_page_text_runs` from `pdf-manip` to locate the text-showing
    /// operator, then delegates to `pdf_text_format::format_text_run` which
    /// injects isolated `Tf`/`rg` operators with full state-isolation.
    ///
    /// Returns `Err` only on I/O or content-stream decode failures.
    /// If the text is not found, returns `Ok(false)`.
    pub fn format_text_span(
        &mut self,
        page_index: u32,
        original_text: &str,
        font_size: Option<f32>,
        color: Option<[f32; 3]>,
    ) -> Result<bool, String> {
        use pdf_text_format::{format_text_run, TextRunLocator};

        // pdf-manip pages are 1-based.
        let page_num = page_index + 1;

        let runs = self.page_runs(page_num)?;
        let run = runs
            .iter()
            .find(|r| r.text == original_text)
            .ok_or_else(|| format!("Text run not found on page {page_index}: '{original_text}'"))?;

        let locator = TextRunLocator::new(run.ops_range.start);

        format_text_run(&mut self.lopdf_doc, page_num, locator, font_size, color)
            .map_err(|e| format!("format_text_run failed: {e}"))?;

        self.sync_after_mutation()?;
        Ok(true)
    }

    // ── Text style (G6) ──────────────────────────────────────────────

    /// Apply bold and/or italic style to the first content-stream text run
    /// matching `original_text` on `page_index` (0-based).
    ///
    /// Swaps the `Tf` font reference to a bold/italic variant of the same
    /// typeface.  The variant must already be embedded in the document xref.
    /// Returns `Err("font-variant-not-embedded: …")` when the variant is
    /// absent — the document is left unmodified in that case.
    ///
    /// Returns `Ok(false)` when the text run is not found.
    pub fn set_text_run_style(
        &mut self,
        page_index: u32,
        original_text: &str,
        bold: Option<bool>,
        italic: Option<bool>,
    ) -> Result<bool, String> {
        use pdf_manip::text_style::set_text_run_style;

        let page_num = page_index + 1;

        let runs = self.page_runs(page_num)?;
        let run = runs
            .iter()
            .find(|r| r.text == original_text)
            .ok_or_else(|| format!("Text run not found on page {page_index}: '{original_text}'"))?
            .clone();

        set_text_run_style(&mut self.lopdf_doc, page_num, &run, bold, italic)
            .map_err(|e| format!("{e}"))?;

        self.sync_after_mutation()?;
        Ok(true)
    }

    // ── Typeface (system fonts) ─────────────────────────────────────

    /// Write the first content-stream run whose text is `original_text` on
    /// `page_index` (0-based) in the installed face `font_id`, embedding a
    /// subset of it. Refusals are typed ([`crate::system_fonts::FontRefusal`]):
    /// a licence that forbids embedding, a face that lacks glyphs, text that is
    /// not on the page. Nothing is substituted.
    pub fn set_text_run_font(
        &mut self,
        page_index: u32,
        original_text: &str,
        font_id: &str,
    ) -> Result<Result<String, crate::system_fonts::FontRefusal>, String> {
        use crate::system_fonts::{find_face, FontRefusal};
        let Some(face) = find_face(font_id) else {
            return Ok(Err(FontRefusal::FontNotFound { font_id: font_id.to_string() }));
        };
        self.set_text_run_font_from_path(page_index, original_text, &face.path, face.index, &face.family)
    }

    /// [`Self::set_text_run_font`] for face `face_index` of the font file at
    /// `path`: the licence check, the glyph check and the write.
    pub fn set_text_run_font_from_path(
        &mut self,
        page_index: u32,
        original_text: &str,
        path: &Path,
        face_index: u32,
        family: &str,
    ) -> Result<Result<String, crate::system_fonts::FontRefusal>, String> {
        use crate::system_fonts::{load_face, FontRefusal};
        if self.access.read_only {
            return Err(DOCUMENT_READ_ONLY.to_string());
        }
        let face = match load_face(path, face_index, family) {
            Ok(face) => face,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let page_num = page_index + 1;
        let runs = self.page_runs(page_num)?;
        let Some(run) = runs.iter().find(|r| r.text == original_text).cloned() else {
            return Ok(Err(FontRefusal::TextNotFound { page_index }));
        };
        match crate::text_font::apply_face_to_run(&mut self.lopdf_doc, page_num, &run, &face) {
            Ok(change) => {
                self.sync_after_mutation()?;
                Ok(Ok(change.resource))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    // ── Images already in the page content (#723) ───────────────────

    /// The image placements in the content of `page_index` (0-based).
    pub fn list_page_images(&self, page_index: u32) -> Result<Vec<crate::page_images::PageImage>, String> {
        crate::page_images::list_page_images(&self.lopdf_doc, page_index + 1).map_err(|e| e.to_string())
    }

    /// Move or resize placement `image_index` so its box becomes `rect`
    /// (`[x0, y0, x1, y1]`, PDF space).
    /// Returns the placement's index afterwards (a wrapped placement moves
    /// two operators down).
    pub fn move_page_image(&mut self, page_index: u32, image_index: usize, rect: [f64; 4]) -> Result<usize, String> {
        self.guard_writable()?;
        let new_index = crate::page_images::set_image_rect(&mut self.lopdf_doc, page_index + 1, image_index, rect)
            .map_err(|e| e.to_string())?;
        self.sync_after_mutation()?;
        Ok(new_index)
    }

    /// Remove placement `image_index`. An unsigned document also drops the
    /// image bytes nothing refers to any more: a deleted picture must not stay
    /// in the file. A signed one is saved as an incremental update, which
    /// keeps the earlier revision by design.
    pub fn delete_page_image(&mut self, page_index: u32, image_index: usize) -> Result<(), String> {
        self.guard_writable()?;
        crate::page_images::delete_image(&mut self.lopdf_doc, page_index + 1, image_index)
            .map_err(|e| e.to_string())?;
        self.prune_unreferenced_if_unsigned();
        self.sync_after_mutation()
    }

    /// Swap the picture of placement `image_index` for PNG or JPEG `data`.
    pub fn replace_page_image(&mut self, page_index: u32, image_index: usize, data: &[u8]) -> Result<usize, String> {
        self.guard_writable()?;
        let new_index = crate::page_images::replace_image(&mut self.lopdf_doc, page_index + 1, image_index, data)
            .map_err(|e| e.to_string())?;
        self.prune_unreferenced_if_unsigned();
        self.sync_after_mutation()?;
        Ok(new_index)
    }

    fn guard_writable(&self) -> Result<(), String> {
        if self.access.read_only {
            return Err(DOCUMENT_READ_ONLY.to_string());
        }
        Ok(())
    }

    fn prune_unreferenced_if_unsigned(&mut self) {
        if self.signed_revision.is_none() {
            self.lopdf_doc.prune_objects();
        }
    }

    // ── File operations ───────────────────────────────────────────────

    /// Write the document to `path`.
    ///
    /// The bytes are produced in memory first and then put in place by
    /// [`crate::atomic_file::replace`]: a failure anywhere — serialising, a
    /// full disk, a share that drops — leaves the file at `path` exactly as it
    /// was, and the document stays marked as modified so nothing pretends the
    /// save happened.
    ///
    /// A signed document is saved as an incremental update appended to the
    /// signed revision, which leaves every signature verifying. A signed
    /// document that needs a full rewrite (after a redaction) is refused with
    /// [`SIGNED_NEEDS_FULL_REWRITE`]; [`Self::save_unsigned_copy`] is the way
    /// out the app offers.
    pub fn save_to(&mut self, path: &str) -> Result<(), String> {
        if self.access.read_only {
            return Err(DOCUMENT_READ_ONLY.to_string());
        }
        let bytes = match (&self.signed_revision, self.requires_full_rewrite) {
            (Some(_), true) => return Err(SIGNED_NEEDS_FULL_REWRITE.to_string()),
            (Some(base), false) => incremental_update(base, &self.lopdf_doc)?,
            (None, _) => self.serialize_full()?,
        };
        crate::atomic_file::replace(Path::new(path), &bytes)
            .map_err(|e| format!("Failed to save PDF: {e}"))?;
        if self.signed_revision.is_some() {
            self.signed_revision = Some(bytes.clone());
        }
        self.requires_full_rewrite = false;
        self.modified = false;
        self.saved_state_id = Some(self.state_id);
        self.raw_bytes = bytes;
        Ok(())
    }

    /// The whole document, written from scratch. After a redaction the
    /// objects nothing refers to any more — the content streams the redactor
    /// replaced — are pruned first: lopdf writes every object it holds, and
    /// the replaced stream still carries the text that was redacted.
    fn serialize_full(&mut self) -> Result<Vec<u8>, String> {
        if self.requires_full_rewrite {
            self.lopdf_doc.prune_objects();
        }
        let mut bytes = Vec::new();
        // lopdf decrypts on load and writes plaintext on save: a protected
        // document came back out unprotected, silently. Encrypt a copy with
        // the state it was opened with, so the same passwords still apply.
        if let Some(state) = self.lopdf_doc.encryption_state.clone() {
            let mut copy = self.lopdf_doc.clone();
            copy.encryption_state = None;
            copy.encrypt(&state)
                .map_err(|e| format!("Failed to save PDF: could not keep its encryption: {e}"))?;
            // Encrypted strings are random bytes. Written as literals, each
            // `(`, `)`, `\` or CR among them costs an escape byte, so the same
            // document came out a few bytes longer or shorter on every save
            // (the size axis flipped on a rounding boundary). Hex is fixed width.
            for object in copy.objects.values_mut() {
                hex_encode_strings(object);
            }
            copy.save_to(&mut bytes)
                .map_err(|e| format!("Failed to save PDF: {e}"))?;
            return Ok(bytes);
        }
        self.lopdf_doc
            .save_to(&mut bytes)
            .map_err(|e| format!("Failed to save PDF: {e}"))?;
        Ok(bytes)
    }

    /// Save a copy without any signature, for a signed document whose changes
    /// cannot be appended (a redaction). The signature values, the usage-rights
    /// entry and the signature flags are removed, so the copy does not carry a
    /// signature that no longer verifies; the copy becomes the open document.
    pub fn save_unsigned_copy(&mut self, path: &str) -> Result<(), String> {
        strip_signatures(&mut self.lopdf_doc);
        self.signed_revision = None;
        self.requires_full_rewrite = true;
        let bytes = self.serialize_full()?;
        crate::atomic_file::replace(Path::new(path), &bytes)
            .map_err(|e| format!("Failed to save PDF: {e}"))?;
        self.requires_full_rewrite = false;
        self.modified = false;
        self.raw_bytes = bytes;
        self.sync_render_from_raw()?;
        // The copy dropped the signatures and is now the open document; an
        // earlier step would bring back a signed state the file no longer has.
        self.history.clear();
        self.mark_saved_fresh();
        Ok(())
    }

    /// Re-parse the render view from `raw_bytes` without marking the document
    /// modified (unlike [`Self::sync_after_mutation`]).
    fn sync_render_from_raw(&mut self) -> Result<(), String> {
        self.invalidate_page_caches();
        self.pdf_doc = Arc::new(
            PdfDocument::open(self.raw_bytes.clone())
                .map_err(|e| format!("Failed to re-parse saved PDF: {e}"))?,
        );
        self.render_doc = Self::make_render_doc(&self.pdf_doc);
        Ok(())
    }

    /// Re-parse the pdf-syntax document from the current lopdf state.
    /// Call this after mutations to keep the rendering view in sync.
    pub fn sync_after_mutation(&mut self) -> Result<(), String> {
        self.rebuild_views()?;
        self.mark_mutated();
        Ok(())
    }

    /// Re-derive the render view and `raw_bytes` from `lopdf_doc`.
    fn rebuild_views(&mut self) -> Result<(), String> {
        self.invalidate_page_caches();
        let mut buf = Vec::new();
        self.lopdf_doc
            .save_to(&mut buf)
            .map_err(|e| format!("Failed to serialize document: {e}"))?;
        self.pdf_doc = Arc::new(
            PdfDocument::open(buf.clone())
                .map_err(|e| format!("Failed to re-parse after mutation: {e}"))?,
        );
        self.render_doc = Self::make_render_doc(&self.pdf_doc);
        self.raw_bytes = buf;
        // New content, new OCR identity. The unsaved flag and the state id are
        // the caller's: an undo rebuilds the views and then restores them.
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    // ── Undo / redo (J-85) ────────────────────────────────────────────

    /// The content changed: give it a new identity and mark it unsaved.
    /// Every mutation reaches this, through [`Self::sync_after_mutation`] or
    /// directly where a mutation deliberately skips the re-parse.
    fn mark_mutated(&mut self) {
        self.next_state_id += 1;
        self.state_id = self.next_state_id;
        self.modified = true;
        // The OCR fingerprint: a run that started from an older generation
        // must not be applied to this content.
        self.generation = self.generation.wrapping_add(1);
    }

    /// The open document was just replaced by a file on disk (signing, an
    /// unsigned copy): that content is the saved one.
    fn mark_saved_fresh(&mut self) {
        self.next_state_id += 1;
        self.state_id = self.next_state_id;
        self.saved_state_id = Some(self.state_id);
        self.modified = false;
    }

    /// The content is not what is on disk at the path Save writes to (an
    /// adopted recovery copy): no state of this session counts as saved, so
    /// undoing every step still leaves the document unsaved.
    pub fn mark_unsaved(&mut self) {
        self.saved_state_id = None;
        self.modified = true;
    }

    fn snapshot(&self) -> DocSnapshot {
        DocSnapshot {
            lopdf_doc: self.lopdf_doc.clone(),
            access: self.access.clone(),
            state_id: self.state_id,
            requires_full_rewrite: self.requires_full_rewrite,
            signed_revision: self.signed_revision.clone(),
        }
    }

    fn snapshot_bytes(&self) -> usize {
        self.raw_bytes.len() + self.signed_revision.as_ref().map_or(0, Vec::len)
    }

    /// Put `snap` back as the current content, and return the state it
    /// replaced (for the opposite stack).
    fn restore(&mut self, snap: DocSnapshot) -> Result<DocSnapshot, String> {
        let current = self.snapshot();
        self.invalidate_page_caches();
        self.lopdf_doc = snap.lopdf_doc;
        self.access = snap.access;
        self.state_id = snap.state_id;
        self.requires_full_rewrite = snap.requires_full_rewrite;
        // The signed revision is the file on disk, which a save after the
        // snapshot moved forward: the current one is right. Only an edit that
        // replaced the whole document can have lost it.
        if self.signed_revision.is_none() {
            self.signed_revision = snap.signed_revision;
        }
        if let Err(e) = self.rebuild_views() {
            // Never leave a half-restored document: put the current one back.
            self.lopdf_doc = current.lopdf_doc;
            self.access = current.access;
            self.state_id = current.state_id;
            self.requires_full_rewrite = current.requires_full_rewrite;
            self.rebuild_views()?;
            return Err(e);
        }
        self.modified = self.saved_state_id != Some(self.state_id);
        Ok(current)
    }

    /// Run one user action on the document and keep the state before it as
    /// an undo step, if the action changed anything. Every mutating command
    /// goes through here (`AppState::with_document_edit` in lib.rs).
    pub fn edit<R>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Self) -> Result<R, String>,
    ) -> Result<R, String> {
        if self.history.group_already_recorded() {
            return f(self);
        }
        let before = self.state_id;
        let bytes = self.snapshot_bytes();
        let snap = self.snapshot();
        let result = f(self);
        if self.state_id != before {
            self.history.record(label, snap, bytes);
        }
        result
    }

    /// Steps run between these two are one undo step (a text commit is a
    /// replacement plus a size/colour change plus a weight change).
    pub fn begin_edit_group(&mut self, label: &str) {
        self.history.begin_group(label);
    }

    pub fn end_edit_group(&mut self) {
        self.history.end_group();
    }

    pub fn undo(&mut self) -> Result<bool, String> {
        let Some(entry) = self.history.pop_undo() else { return Ok(false) };
        let bytes = entry.bytes;
        let label = entry.label;
        match self.restore(entry.state) {
            Ok(replaced) => {
                self.history.push_redo(crate::history::Entry { label, state: replaced, bytes });
                Ok(true)
            }
            Err(e) => Err(format!("Undo failed: {e}")),
        }
    }

    pub fn redo(&mut self) -> Result<bool, String> {
        let Some(entry) = self.history.pop_redo() else { return Ok(false) };
        let bytes = entry.bytes;
        let label = entry.label;
        match self.restore(entry.state) {
            Ok(replaced) => {
                self.history.push_undo(crate::history::Entry { label, state: replaced, bytes });
                Ok(true)
            }
            Err(e) => Err(format!("Redo failed: {e}")),
        }
    }

    pub fn history_state(&self) -> crate::history::HistoryState {
        self.history.state(self.modified)
    }

    /// Drop every memoised page. Called from `sync_after_mutation`, which every
    /// mutation in this file goes through, and from the two places that replace
    /// the underlying documents without it. `page_caches_are_dropped_wherever_
    /// the_document_is_replaced` keeps that list honest.
    fn invalidate_page_caches(&mut self) {
        self.runs_cache.clear();
        self.spans_cache.clear();
    }

    // ── Document assembly ─────────────────────────────────────────────

    /// Append all pages from `source_path` to the end of the current document.
    /// Fixes #ASSEMBLY-append
    pub fn append_pdf(&mut self, source_path: &str) -> Result<(), String> {
        let source = lopdf::Document::load(source_path)
            .map_err(|e| format!("Failed to load source PDF: {e}"))?;
        let position = self.lopdf_doc.get_pages().len() as u32 + 1;
        pages::insert_pages(&mut self.lopdf_doc, &source, position)
            .map_err(|e| format!("Failed to append pages: {e}"))?;
        self.sync_after_mutation()
    }

    /// Insert all pages from `source_path` before page `at_index` (0-based from UI).
    /// Fixes #ASSEMBLY-insert
    pub fn insert_pdf_at(&mut self, source_path: &str, at_index: u32) -> Result<(), String> {
        let source = lopdf::Document::load(source_path)
            .map_err(|e| format!("Failed to load source PDF: {e}"))?;
        // at_index is 0-based from the UI; insert_pages uses 1-based position
        let position = at_index + 1;
        pages::insert_pages(&mut self.lopdf_doc, &source, position)
            .map_err(|e| format!("Failed to insert pages: {e}"))?;
        self.sync_after_mutation()
    }

    /// Extract the given pages (0-based from UI) into a new PDF saved at `output_path`.
    /// Does not modify the current document.
    /// Fixes #ASSEMBLY-extract
    pub fn extract_pages_to_file(
        &self,
        page_indices: &[u32],
        output_path: &str,
    ) -> Result<(), String> {
        if page_indices.is_empty() {
            return Err("No pages selected for extraction".to_string());
        }
        // Convert 0-based UI indices to 1-based pdf-manip indices
        let one_based: Vec<u32> = page_indices.iter().map(|&i| i + 1).collect();
        let mut extracted = pages::extract_pages(&self.lopdf_doc, &one_based)
            .map_err(|e| format!("Failed to extract pages: {e}"))?;
        extracted
            .save(output_path)
            .map_err(|e| format!("Failed to save extracted PDF: {e}"))?;
        Ok(())
    }
}

/// Merge multiple PDF files into a single output file.
pub fn merge_pdfs(paths: &[String], output_path: &str) -> Result<(), String> {
    let path_refs: Vec<&Path> = paths.iter().map(|p| Path::new(p.as_str())).collect();
    let mut merged = pages::merge(&path_refs).map_err(|e| format!("Failed to merge PDFs: {e}"))?;
    merged
        .save(output_path)
        .map_err(|e| format!("Failed to save merged PDF: {e}"))?;
    Ok(())
}

/// Split a PDF by page ranges, writing each range to a separate file in output_dir.
/// Ranges are strings like "1-3", "4-6", "7" (1-based, inclusive).
pub fn split_pdf(
    source_doc: &lopdf::Document,
    ranges: &[String],
    output_dir: &str,
) -> Result<Vec<String>, String> {
    let output_path = Path::new(output_dir);
    if !output_path.exists() {
        std::fs::create_dir_all(output_path)
            .map_err(|e| format!("Failed to create output directory: {e}"))?;
    }

    let parsed_ranges: Vec<(u32, u32)> = ranges
        .iter()
        .map(|r| parse_page_range(r))
        .collect::<Result<Vec<_>, _>>()?;

    let mut parts = pages::split_by_ranges(source_doc, &parsed_ranges)
        .map_err(|e| format!("Failed to split PDF: {e}"))?;

    let mut output_paths = Vec::new();
    for (i, part) in parts.iter_mut().enumerate() {
        let file_name = format!("split_{}.pdf", i + 1);
        let file_path = output_path.join(&file_name);
        let file_path_str = file_path.to_string_lossy().to_string();
        part.save(&file_path)
            .map_err(|e| format!("Failed to save split part {}: {e}", i + 1))?;
        output_paths.push(file_path_str);
    }

    Ok(output_paths)
}

/// Split the current document into individual single-page PDFs in `output_dir`.
/// Returns the list of created file paths.
/// Fixes #ASSEMBLY-split
pub fn split_into_pages(
    source_doc: &lopdf::Document,
    output_dir: &str,
) -> Result<Vec<String>, String> {
    let output_path = Path::new(output_dir);
    if !output_path.exists() {
        std::fs::create_dir_all(output_path)
            .map_err(|e| format!("Failed to create output directory: {e}"))?;
    }
    let mut parts = pages::split_per_page(source_doc)
        .map_err(|e| format!("Failed to split PDF into pages: {e}"))?;
    let mut output_paths = Vec::new();
    for (i, part) in parts.iter_mut().enumerate() {
        let file_name = format!("page_{}.pdf", i + 1);
        let file_path = output_path.join(&file_name);
        let file_path_str = file_path.to_string_lossy().to_string();
        part.save(&file_path)
            .map_err(|e| format!("Failed to save page {}: {e}", i + 1))?;
        output_paths.push(file_path_str);
    }
    Ok(output_paths)
}

/// Parse a page range string like "1-3" or "5" into (start, end) tuple (1-based, inclusive).
fn parse_page_range(range: &str) -> Result<(u32, u32), String> {
    let range = range.trim();
    if let Some((start_str, end_str)) = range.split_once('-') {
        let start: u32 = start_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid page number in range: {start_str}"))?;
        let end: u32 = end_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid page number in range: {end_str}"))?;
        if start == 0 || end == 0 || start > end {
            return Err(format!("Invalid page range: {range}"));
        }
        Ok((start, end))
    } else {
        let page: u32 = range
            .parse()
            .map_err(|_| format!("Invalid page number: {range}"))?;
        if page == 0 {
            return Err(format!("Invalid page number: {range}"));
        }
        Ok((page, page))
    }
}

// ── Attachment types ─────────────────────────────────────────────────────────

/// Metadata for a single embedded file (PDF/A-3 §7.11.4).
#[derive(Debug, Clone, Serialize)]
pub struct AttachmentInfo {
    /// Filename from /F or /UF in the filespec dictionary.
    pub name: String,
    /// Uncompressed byte size from /Params/Size (0 if not present).
    pub size_bytes: u64,
    /// Description from /Desc (empty string if not present).
    pub description: String,
    /// MIME type from /Subtype on the embedded file stream.
    pub mime_type: String,
    /// Creation date string from /Params/CreationDate (empty if not present).
    pub creation_date: String,
}

// ── Layer types ───────────────────────────────────────────────────────────────

/// Metadata for a single PDF Optional Content Group (OCG / layer).
#[derive(Debug, Clone, Serialize)]
pub struct LayerInfo {
    /// Unique identifier derived from the lopdf object ID ("gen:num").
    pub id: String,
    /// Layer name from the /Name entry of the OCG dictionary.
    pub name: String,
    /// Default visibility computed from BaseState + /D/ON and /D/OFF arrays.
    pub visible: bool,
    /// Whether this layer appears in the /D/Locked array.
    pub locked: bool,
}

// ── Attachment helpers ────────────────────────────────────────────────────────

/// Compress `data` with zlib (FlateDecode).
fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

/// Resolve an Object::Reference to the underlying object (or return the object
/// directly if it is already a non-reference).
fn resolve_obj<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// Resolve an object to a &Dictionary, following one level of indirection.
fn resolve_dict<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match resolve_obj(doc, obj)? {
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

/// Walk the /Names/EmbeddedFiles name tree and collect (name, filespec_id) pairs.
/// Handles both flat /Names arrays and multi-level /Kids trees.
fn collect_embedded_file_entries(
    doc: &lopdf::Document,
    node: &Dictionary,
) -> Vec<(String, ObjectId)> {
    let mut result = Vec::new();

    // Flat name array: [name1, ref1, name2, ref2, …]
    if let Ok(Object::Array(arr)) = node.get(b"Names") {
        for pair in arr.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let name = match &pair[0] {
                Object::String(s, _) => String::from_utf8_lossy(s).into_owned(),
                _ => continue,
            };
            if let Ok(id) = pair[1].as_reference() {
                result.push((name, id));
            }
        }
        return result;
    }

    // Intermediate node with /Kids array.
    if let Ok(Object::Array(kids)) = node.get(b"Kids") {
        for kid in kids {
            if let Some(kid_dict) = resolve_dict(doc, kid) {
                result.extend(collect_embedded_file_entries(doc, kid_dict));
            }
        }
    }

    result
}

impl OpenDocument {
    // ── Attachment methods ─────────────────────────────────────────────────

    /// Return metadata for all embedded files in the /Names/EmbeddedFiles name tree.
    pub fn list_attachments(&self) -> Vec<AttachmentInfo> {
        let doc = &self.lopdf_doc;

        // Get the catalog.
        let catalog_id = match doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|o| o.as_reference().ok())
        {
            Some(id) => id,
            None => return Vec::new(),
        };
        let catalog = match doc
            .get_object(catalog_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
        {
            Some(d) => d,
            None => return Vec::new(),
        };

        // Navigate /Names/EmbeddedFiles.
        let names_dict = match catalog
            .get(b"Names")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
        {
            Some(d) => d,
            None => return Vec::new(),
        };
        let ef_tree = match names_dict
            .get(b"EmbeddedFiles")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
        {
            Some(d) => d,
            None => return Vec::new(),
        };

        let entries = collect_embedded_file_entries(doc, ef_tree);
        let mut attachments = Vec::with_capacity(entries.len());

        for (name, filespec_id) in entries {
            let filespec = match doc
                .get_object(filespec_id)
                .ok()
                .and_then(|o| o.as_dict().ok())
            {
                Some(d) => d,
                None => continue,
            };

            // Description (/Desc).
            let description = filespec
                .get(b"Desc")
                .ok()
                .and_then(|o| match o {
                    Object::String(s, _) => Some(String::from_utf8_lossy(s).into_owned()),
                    _ => None,
                })
                .unwrap_or_default();

            // Locate the embedded file stream via /EF/F.
            let ef_dict = match filespec.get(b"EF").ok().and_then(|o| resolve_dict(doc, o)) {
                Some(d) => d,
                None => {
                    attachments.push(AttachmentInfo {
                        name,
                        size_bytes: 0,
                        description,
                        mime_type: "application/octet-stream".to_owned(),
                        creation_date: String::new(),
                    });
                    continue;
                }
            };

            let stream_id = match ef_dict.get(b"F").ok().and_then(|o| o.as_reference().ok()) {
                Some(id) => id,
                None => {
                    attachments.push(AttachmentInfo {
                        name,
                        size_bytes: 0,
                        description,
                        mime_type: "application/octet-stream".to_owned(),
                        creation_date: String::new(),
                    });
                    continue;
                }
            };

            let stream = match doc
                .get_object(stream_id)
                .ok()
                .and_then(|o| o.as_stream().ok())
            {
                Some(s) => s,
                None => {
                    attachments.push(AttachmentInfo {
                        name,
                        size_bytes: 0,
                        description,
                        mime_type: "application/octet-stream".to_owned(),
                        creation_date: String::new(),
                    });
                    continue;
                }
            };

            // MIME type from /Subtype.
            let mime_type = stream
                .dict
                .get(b"Subtype")
                .ok()
                .and_then(|o| match o {
                    Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    Object::String(s, _) => Some(String::from_utf8_lossy(s).into_owned()),
                    _ => None,
                })
                .unwrap_or_else(|| "application/octet-stream".to_owned());

            // Size and creation date from /Params.
            let (size_bytes, creation_date) = stream
                .dict
                .get(b"Params")
                .ok()
                .and_then(|o| resolve_dict(doc, o))
                .map(|params| {
                    let size = params
                        .get(b"Size")
                        .ok()
                        .and_then(|o| o.as_i64().ok())
                        .unwrap_or(0) as u64;
                    let date = params
                        .get(b"CreationDate")
                        .ok()
                        .and_then(|o| match o {
                            Object::String(s, _) => Some(String::from_utf8_lossy(s).into_owned()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    (size, date)
                })
                .unwrap_or((0, String::new()));

            attachments.push(AttachmentInfo {
                name,
                size_bytes,
                description,
                mime_type,
                creation_date,
            });
        }

        attachments
    }

    /// Extract the decompressed bytes of an embedded file by filename.
    pub fn extract_attachment(&self, name: &str) -> Result<Vec<u8>, String> {
        let doc = &self.lopdf_doc;

        let catalog_id = doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|o| o.as_reference().ok())
            .ok_or("No /Root in trailer")?;
        let catalog = doc
            .get_object(catalog_id)
            .map_err(|e| e.to_string())?
            .as_dict()
            .map_err(|_| "catalog not a dict")?;

        let names_dict = catalog
            .get(b"Names")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
            .ok_or("No /Names in catalog")?;
        let ef_tree = names_dict
            .get(b"EmbeddedFiles")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
            .ok_or("No /EmbeddedFiles name tree")?;

        let entries = collect_embedded_file_entries(doc, ef_tree);
        let filespec_id = entries
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, id)| id)
            .ok_or_else(|| format!("Attachment '{}' not found", name))?;

        let filespec = doc
            .get_object(filespec_id)
            .map_err(|e| e.to_string())?
            .as_dict()
            .map_err(|_| "filespec not a dict")?;

        let ef_dict = filespec
            .get(b"EF")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
            .ok_or("No /EF in filespec")?;

        let stream_id = ef_dict
            .get(b"F")
            .map_err(|_| "No /F in /EF")?
            .as_reference()
            .map_err(|_| "/EF/F is not a reference")?;

        let stream = doc
            .get_object(stream_id)
            .map_err(|e| e.to_string())?
            .as_stream()
            .map_err(|_| "embedded file object is not a stream")?;

        stream.decompressed_content().map_err(|e| e.to_string())
    }

    /// Add a new embedded file to the PDF's /Names/EmbeddedFiles name tree.
    pub fn add_attachment(
        &mut self,
        name: &str,
        data: &[u8],
        mime_type: &str,
    ) -> Result<(), String> {
        let doc = &mut self.lopdf_doc;

        // Create the embedded file stream with FlateDecode compression.
        let compressed = zlib_compress(data);
        let mut ef_stream_dict = Dictionary::new();
        ef_stream_dict.set("Type", Object::Name(b"EmbeddedFile".to_vec()));
        ef_stream_dict.set("Subtype", Object::Name(mime_type.as_bytes().to_vec()));
        ef_stream_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        ef_stream_dict.set(
            "Params",
            Object::Dictionary({
                let mut p = Dictionary::new();
                p.set("Size", Object::Integer(data.len() as i64));
                p
            }),
        );
        let ef_stream = Stream::new(ef_stream_dict, compressed);
        let ef_stream_id = doc.add_object(ef_stream);

        // Create the filespec dictionary.
        let mut filespec = Dictionary::new();
        filespec.set("Type", Object::Name(b"Filespec".to_vec()));
        filespec.set(
            "F",
            Object::String(name.as_bytes().to_vec(), StringFormat::Literal),
        );
        filespec.set(
            "UF",
            Object::String(name.as_bytes().to_vec(), StringFormat::Hexadecimal),
        );
        let mut ef_ref_dict = Dictionary::new();
        ef_ref_dict.set("F", Object::Reference(ef_stream_id));
        ef_ref_dict.set("UF", Object::Reference(ef_stream_id));
        filespec.set("EF", Object::Dictionary(ef_ref_dict));
        let filespec_id = doc.add_object(filespec);

        // Get the catalog object ID.
        let catalog_id = doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|o| o.as_reference().ok())
            .ok_or("No /Root in trailer")?;

        // Get or create the /Names indirect object.
        let names_id: ObjectId = {
            let catalog = doc
                .get_object(catalog_id)
                .map_err(|e| e.to_string())?
                .as_dict()
                .map_err(|_| "catalog not a dict")?;

            match catalog.get(b"Names") {
                Ok(Object::Reference(id)) => *id,
                Ok(Object::Dictionary(_)) => {
                    // Externalize the inline dict.
                    let d = catalog.get(b"Names").unwrap().as_dict().unwrap().clone();
                    let id = doc.add_object(d);
                    let cat = doc
                        .get_object_mut(catalog_id)
                        .map_err(|e| e.to_string())?
                        .as_dict_mut()
                        .map_err(|_| "catalog not a dict")?;
                    cat.set("Names", Object::Reference(id));
                    id
                }
                _ => {
                    let id = doc.add_object(Dictionary::new());
                    let cat = doc
                        .get_object_mut(catalog_id)
                        .map_err(|e| e.to_string())?
                        .as_dict_mut()
                        .map_err(|_| "catalog not a dict")?;
                    cat.set("Names", Object::Reference(id));
                    id
                }
            }
        };

        // Get or create the /EmbeddedFiles name tree node under /Names.
        let ef_node_id: Option<ObjectId> = {
            let names_dict = doc
                .get_object(names_id)
                .map_err(|e| e.to_string())?
                .as_dict()
                .map_err(|_| "names not a dict")?;
            match names_dict.get(b"EmbeddedFiles").ok() {
                Some(Object::Reference(id)) => Some(*id),
                _ => None,
            }
        };

        if let Some(ef_id) = ef_node_id {
            // Append to existing /Names array inside the EmbeddedFiles node.
            let ef_dict = doc
                .get_object_mut(ef_id)
                .map_err(|e| e.to_string())?
                .as_dict_mut()
                .map_err(|_| "EmbeddedFiles node not a dict")?;
            match ef_dict.get_mut(b"Names") {
                Ok(Object::Array(ref mut arr)) => {
                    arr.push(Object::String(
                        name.as_bytes().to_vec(),
                        StringFormat::Literal,
                    ));
                    arr.push(Object::Reference(filespec_id));
                }
                _ => {
                    ef_dict.set(
                        "Names",
                        Object::Array(vec![
                            Object::String(name.as_bytes().to_vec(), StringFormat::Literal),
                            Object::Reference(filespec_id),
                        ]),
                    );
                }
            }
        } else {
            // Create new EmbeddedFiles node and add to /Names.
            let new_ef_node = Dictionary::from_iter(vec![(
                "Names",
                Object::Array(vec![
                    Object::String(name.as_bytes().to_vec(), StringFormat::Literal),
                    Object::Reference(filespec_id),
                ]),
            )]);
            let new_ef_id = doc.add_object(new_ef_node);
            let names_dict = doc
                .get_object_mut(names_id)
                .map_err(|e| e.to_string())?
                .as_dict_mut()
                .map_err(|_| "names not a dict")?;
            names_dict.set("EmbeddedFiles", Object::Reference(new_ef_id));
        }

        // Through the sync, so the metadata and attachment readers (which
        // read the re-parsed view) see the change at once.
        self.sync_after_mutation()
    }

    /// Remove an embedded file from the /Names/EmbeddedFiles name tree by filename.
    pub fn remove_attachment(&mut self, name: &str) -> Result<(), String> {
        let doc = &mut self.lopdf_doc;

        let catalog_id = doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|o| o.as_reference().ok())
            .ok_or("No /Root in trailer")?;

        let names_id: ObjectId = {
            let catalog = doc
                .get_object(catalog_id)
                .map_err(|e| e.to_string())?
                .as_dict()
                .map_err(|_| "catalog not a dict")?;
            match catalog.get(b"Names") {
                Ok(Object::Reference(id)) => *id,
                _ => return Err("No /Names in catalog".to_owned()),
            }
        };

        let ef_id: ObjectId = {
            let names_dict = doc
                .get_object(names_id)
                .map_err(|e| e.to_string())?
                .as_dict()
                .map_err(|_| "names not a dict")?;
            match names_dict.get(b"EmbeddedFiles") {
                Ok(Object::Reference(id)) => *id,
                _ => return Err("No /EmbeddedFiles in names".to_owned()),
            }
        };

        let ef_dict = doc
            .get_object_mut(ef_id)
            .map_err(|e| e.to_string())?
            .as_dict_mut()
            .map_err(|_| "EmbeddedFiles not a dict")?;

        match ef_dict.get_mut(b"Names") {
            Ok(Object::Array(ref mut arr)) => {
                // Find and remove the pair [name_str, filespec_ref].
                let pos = arr.chunks(2).enumerate().find_map(|(i, pair)| {
                    if let Object::String(s, _) = &pair[0] {
                        if String::from_utf8_lossy(s) == name {
                            return Some(i * 2);
                        }
                    }
                    None
                });
                match pos {
                    Some(idx) if idx + 1 < arr.len() => {
                        arr.remove(idx + 1);
                        arr.remove(idx);
                    }
                    Some(idx) => {
                        arr.remove(idx);
                    }
                    None => return Err(format!("Attachment '{}' not found", name)),
                }
            }
            _ => return Err("EmbeddedFiles /Names is not an array".to_owned()),
        }

        // Through the sync, so the metadata and attachment readers (which
        // read the re-parsed view) see the change at once.
        self.sync_after_mutation()
    }

    // ── Layer methods ──────────────────────────────────────────────────────

    /// Return all Optional Content Groups (OCGs) with their default visibility.
    #[allow(dead_code)]
    pub fn list_layers(&self) -> Vec<LayerInfo> {
        let doc = &self.lopdf_doc;

        // Navigate to /Root/OCProperties.
        let catalog_id = match doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|o| o.as_reference().ok())
        {
            Some(id) => id,
            None => return Vec::new(),
        };
        let catalog = match doc
            .get_object(catalog_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
        {
            Some(d) => d,
            None => return Vec::new(),
        };
        let oc_props = match catalog
            .get(b"OCProperties")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
        {
            Some(d) => d,
            None => return Vec::new(), // No optional content groups.
        };

        // Collect OCG object IDs from /OCGs array.
        let ocg_ids: Vec<ObjectId> = match oc_props.get(b"OCGs").ok() {
            Some(Object::Array(arr)) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
            _ => return Vec::new(),
        };

        // Read default display dict /D.
        let default_dict = oc_props.get(b"D").ok().and_then(|o| resolve_dict(doc, o));

        // Determine BaseState (default ON).
        let base_on = default_dict
            .and_then(|d| d.get(b"BaseState").ok())
            .and_then(|o| match o {
                Object::Name(n) => Some(n.as_slice()),
                _ => None,
            })
            .is_none_or(|n| n != b"OFF");

        // Build sets of IDs in /ON, /OFF, /Locked arrays.
        let on_ids: std::collections::HashSet<ObjectId> = default_dict
            .and_then(|d| d.get(b"ON").ok())
            .and_then(|o| o.as_array().ok())
            .map(|arr| arr.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default();

        let off_ids: std::collections::HashSet<ObjectId> = default_dict
            .and_then(|d| d.get(b"OFF").ok())
            .and_then(|o| o.as_array().ok())
            .map(|arr| arr.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default();

        let locked_ids: std::collections::HashSet<ObjectId> = default_dict
            .and_then(|d| d.get(b"Locked").ok())
            .and_then(|o| o.as_array().ok())
            .map(|arr| arr.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default();

        ocg_ids
            .into_iter()
            .filter_map(|id| {
                let ocg_dict = doc.get_object(id).ok()?.as_dict().ok()?;
                let name = ocg_dict
                    .get(b"Name")
                    .ok()
                    .and_then(|o| match o {
                        Object::String(s, _) => Some(String::from_utf8_lossy(s).into_owned()),
                        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("Layer {}", id.0));

                // Visibility: BaseState, then override with /ON / /OFF arrays.
                let visible = if on_ids.contains(&id) {
                    true
                } else if off_ids.contains(&id) {
                    false
                } else {
                    base_on
                };

                Some(LayerInfo {
                    id: format!("{}:{}", id.0, id.1),
                    name,
                    visible,
                    locked: locked_ids.contains(&id),
                })
            })
            .collect()
    }
}

/// Render a page to raw RGBA bytes prefixed with an 8-byte header
/// (`width: u32 LE`, `height: u32 LE`). Used by the binary IPC path: no PNG
/// encode, no base64, no JSON — the frontend reads the header and feeds the
/// pixels straight into an `ImageData`.
pub fn render_page_raw_bytes(
    doc: &PdfDocument,
    page_index: u32,
    scale: f32,
) -> Result<Vec<u8>, String> {
    let dpi = (scale * 72.0) as f64;
    let options = RenderOptions {
        dpi,
        render_annotations: true,
        ..Default::default()
    };

    let rendered = doc
        .render_page(page_index as usize, &options)
        .map_err(|e| format!("Failed to render page {page_index}: {e}"))?;

    let mut body = Vec::with_capacity(8 + rendered.pixels.len());
    body.extend_from_slice(&rendered.width.to_le_bytes());
    body.extend_from_slice(&rendered.height.to_le_bytes());
    body.extend_from_slice(&rendered.pixels);
    Ok(body)
}

/// Render a thumbnail to PNG bytes (no base64/JSON wrapper). Thumbnails are
/// small enough that PNG keeps the payload tiny and the frontend can feed the
/// bytes straight into a `Blob` object URL for `<img>` tags.
pub fn render_thumbnail_png_bytes(doc: &PdfDocument, page_index: u32) -> Result<Vec<u8>, String> {
    let options = ThumbnailOptions { max_dimension: 280 };

    let rendered = doc
        .thumbnail(page_index as usize, &options)
        .map_err(|e| format!("Failed to render thumbnail {page_index}: {e}"))?;

    let img = image::RgbaImage::from_raw(rendered.width, rendered.height, rendered.pixels)
        .ok_or("Failed to create image from rendered pixels")?;
    let mut png_bytes: Vec<u8> = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("Failed to encode PNG: {e}"))?;
    Ok(png_bytes)
}

fn encode_rendered_page(
    page_index: u32,
    rendered: &pdf_engine::RenderedPage,
) -> Result<RenderedPage, String> {
    let img = image::RgbaImage::from_raw(rendered.width, rendered.height, rendered.pixels.clone())
        .ok_or("Failed to create image from rendered pixels")?;

    let mut png_bytes: Vec<u8> = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("Failed to encode PNG: {e}"))?;

    let data_base64 = general_purpose::STANDARD.encode(&png_bytes);

    Ok(RenderedPage {
        index: page_index,
        width: rendered.width,
        height: rendered.height,
        data_base64,
    })
}

/// Parse a PDF/A level string like "1b", "2a", "2b", "3u" into a PdfALevel.
fn parse_pdfa_level(level: &str) -> Result<PdfALevel, String> {
    let level = level.trim().to_lowercase();
    // Support formats: "1b", "2a", "2b", "3u", "a-1b", "a-2b", "pdf/a-2b", etc.
    //
    // Prefixes only. This used to end in `.replace("a", "")`, which strips the
    // letter wherever it sits: "2a" reached the match as "2" and came back as
    // PDF/A-2b, so the three accessible levels were unreachable and a caller
    // asking for one was silently given the basic level instead. Longest
    // prefix first, or "pdfa-2b" loses its separator to the "pdfa" arm.
    let normalized = level
        .strip_prefix("pdf/a-")
        .or_else(|| level.strip_prefix("pdfa-"))
        .or_else(|| level.strip_prefix("pdf/a"))
        .or_else(|| level.strip_prefix("pdfa"))
        .or_else(|| level.strip_prefix("a-"))
        .or_else(|| level.strip_prefix('a'))
        .unwrap_or(level.as_str());

    // Now normalized should be like "1b", "2b", "3u", "4", etc.
    let trimmed = normalized.trim();
    match trimmed {
        "1a" => Ok(PdfALevel::A1a),
        "1b" | "1" => Ok(PdfALevel::A1b),
        "2a" => Ok(PdfALevel::A2a),
        "2b" | "2" => Ok(PdfALevel::A2b),
        "2u" => Ok(PdfALevel::A2u),
        "3a" => Ok(PdfALevel::A3a),
        "3b" | "3" => Ok(PdfALevel::A3b),
        "3u" => Ok(PdfALevel::A3u),
        "4" => Ok(PdfALevel::A4),
        "4f" => Ok(PdfALevel::A4f),
        "4e" => Ok(PdfALevel::A4e),
        _ => Err(format!(
            "Unknown PDF/A level: '{level}'. Expected: 1a, 1b, 2a, 2b, 2u, 3a, 3b, 3u, 4, 4f, 4e"
        )),
    }
}

/// A 45-degree text watermark centred on a `width` x `height` page, at the
/// largest size up to 72 pt whose text stays inside 85% of the page.
fn centred_watermark(text: &str, width: f32, height: f32) -> TextWatermark {
    let base = TextWatermark::default();
    let angle = base.rotation.to_radians();
    let (sin, cos) = angle.sin_cos();
    let per_point = crate::annot_write::text_width(text, 1.0).max(f32::EPSILON);
    let fit = 0.85 * (width / cos.abs().max(0.01)).min(height / sin.abs().max(0.01)) / per_point;
    let font_size = base.font_size.min(fit).max(1.0);
    let half = crate::annot_write::text_width(text, font_size) / 2.0;
    // Half the cap height (0.718 em for Helvetica) below the centre line, so
    // the letters, not their baseline, sit on the centre.
    let drop = 0.359 * font_size;
    let x = width / 2.0 - half * cos + drop * sin;
    let y = height / 2.0 - half * sin - drop * cos;
    TextWatermark {
        text: text.to_string(),
        font_size,
        position: watermark::Position::Exact(x, y),
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Release gate for the post-commit render corruption reported on
    /// 2026-06-11. It uses the bundled digital-text fixture and exercises the
    /// complete edit → render → save-as → reopen route in one process.
    #[test]
    fn post_commit_render_pollution_repro() {
        let needle = "Hello";
        // H and N have the same advance in the fixture font. This makes every
        // subsequent glyph an explicitly unmodified render region.
        let replacement = "Nello";

        // 1. Establish a clean baseline.
        let clean1 = sample_doc();
        let base = clean1.render_page(0, 2.0).expect("render clean #1");
        let untouched_page_base = clean1
            .render_page(1, 2.0)
            .expect("render untouched page #2");
        drop(clean1);

        // 2. Commit and render the in-memory document, then save-as.
        let mut edited = sample_doc();
        let result = edited
            .replace_text_span(0, needle, replacement, None)
            .expect("replace_text_span");
        assert!(
            result.replaced,
            "fixture text must be replaced: {:?}",
            result.reason
        );
        let edited_live = edited.render_page(0, 2.0).expect("render edited copy");
        let tmp = op_tmp("render_pollution_edited.pdf");
        let _ = std::fs::remove_file(&tmp);
        edited
            .save_to(tmp.to_str().unwrap())
            .expect("save edited copy");
        drop(edited);

        // 3. Reopen the save-as result. The live and reopened render must be
        // exactly the same, and the replacement must remain extractable.
        let reopened = OpenDocument::open(tmp.to_str().unwrap()).expect("reopen edited copy");
        let edited_reopened = reopened
            .render_page(0, 2.0)
            .expect("render reopened edited copy");
        let untouched_page_after = reopened
            .render_page(1, 2.0)
            .expect("render untouched page #2 after edit");
        assert_eq!(
            edited_live.data_base64, edited_reopened.data_base64,
            "live edited render differs from save/reopen render"
        );
        assert!(
            reopened
                .extract_page_text(0)
                .expect("extract reopened text")
                .contains(replacement),
            "replacement disappeared after save/reopen"
        );
        assert_eq!(
            untouched_page_base.data_base64, untouched_page_after.data_base64,
            "an untouched page changed after editing page 1"
        );

        // The fixture stores the complete top line in one text-showing
        // operator, so that operator is the edited canvas region. Every pixel
        // outside its deliberately generous 325×50pt mask must stay identical.
        let base_png = general_purpose::STANDARD
            .decode(&base.data_base64)
            .expect("decode clean render");
        let edited_png = general_purpose::STANDARD
            .decode(&edited_reopened.data_base64)
            .expect("decode edited render");
        let base_pixels = image::load_from_memory(&base_png)
            .expect("decode clean PNG")
            .to_rgba8();
        let edited_pixels = image::load_from_memory(&edited_png)
            .expect("decode edited PNG")
            .to_rgba8();
        assert_eq!(base_pixels.dimensions(), edited_pixels.dimensions());

        let mut changed_inside_mask = 0_u32;
        let mut changed_outside_mask = 0_u32;
        let mut changed_bounds = (u32::MAX, u32::MAX, 0_u32, 0_u32);
        for (x, y, clean_pixel) in base_pixels.enumerate_pixels() {
            let edited_pixel = edited_pixels.get_pixel(x, y);
            if clean_pixel != edited_pixel {
                changed_bounds.0 = changed_bounds.0.min(x);
                changed_bounds.1 = changed_bounds.1.min(y);
                changed_bounds.2 = changed_bounds.2.max(x);
                changed_bounds.3 = changed_bounds.3.max(y);
                if x <= 650 && y <= 100 {
                    changed_inside_mask += 1;
                } else {
                    changed_outside_mask += 1;
                }
            }
        }
        assert_eq!(
            changed_outside_mask, 0,
            "unmodified pixels changed; full diff bounds: {changed_bounds:?}"
        );
        assert!(
            changed_inside_mask > 0,
            "edit did not change any rendered pixels"
        );

        // 4. Reopen the untouched fixture after the unrelated commit. This
        // catches process-wide font/glyph/display-list/resource pollution.
        let clean2 = sample_doc();
        let after = clean2.render_page(0, 2.0).expect("render clean #2");

        assert_eq!((base.width, base.height), (after.width, after.height));
        assert_eq!(
            base.data_base64, after.data_base64,
            "render of the CLEAN file changed after an edit in another document \
             — render-state pollution reproduced without any frontend involvement"
        );

        let _ = std::fs::remove_file(&tmp);
    }

    fn run(text: &str, x: f64, y: f64) -> pdf_manip::text_run::TextRun {
        pdf_manip::text_run::TextRun {
            text: text.to_string(),
            ops_range: 0..1,
            font_name: "F1".to_string(),
            font_size: 12.0,
            x,
            y,
            width: 100.0,
        }
    }

    #[test]
    fn wrapped_lines_are_read_back_in_order_and_stop_at_the_text() {
        let runs = vec![
            run("Heading", 72.0, 740.0),
            run("one two three", 72.0, 700.0),
            run("four five six", 72.0, 685.6),
            run("seven", 72.0, 671.2),
            // Another paragraph in the same column, below: never part of it.
            run("seven", 72.0, 600.0),
            // Another column: never part of it.
            run("one two three", 300.0, 699.0),
        ];
        let got = wrapped_lines_from(&runs, (72.0, 700.0), 12.0, "one two three four five six seven");
        assert_eq!(got, Some(vec!["one two three".into(), "four five six".into(), "seven".into()]));
    }

    #[test]
    fn wrapped_lines_that_do_not_add_up_are_not_trusted() {
        let runs = vec![run("one two", 72.0, 700.0), run("three", 72.0, 686.0)];
        assert_eq!(wrapped_lines_from(&runs, (72.0, 700.0), 12.0, "one two three four"), None);
        assert_eq!(wrapped_lines_from(&runs, (72.0, 700.0), 12.0, "uno dos tres"), None);
    }

    #[test]
    fn broken_lines_go_into_the_original_lines() {
        use pdf_manip::text_edit::FitPolicy::{Exact, ReflowInBounds};
        let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Fewer lines than the paragraph had: the rest are emptied.
        assert_eq!(
            texts_per_original_line(3, w(&["a b", "c d"])),
            vec![("a b".to_string(), Exact), ("c d".to_string(), Exact), (String::new(), Exact)]
        );
        // As many: one each, nothing left to the SDK.
        assert_eq!(
            texts_per_original_line(2, w(&["a b", "c d"])),
            vec![("a b".to_string(), Exact), ("c d".to_string(), Exact)]
        );
        // More: the last original line carries the rest and the SDK reflows it.
        assert_eq!(
            texts_per_original_line(2, w(&["a b", "c d", "e f", "g"])),
            vec![("a b".to_string(), Exact), ("c d e f g".to_string(), ReflowInBounds)]
        );
    }

    #[test]
    fn the_fallback_hands_the_whole_text_to_the_first_line() {
        use pdf_manip::text_edit::FitPolicy::{Exact, ReflowInBounds};
        assert_eq!(
            reflow_in_first_line(3, "x y z"),
            vec![("x y z".to_string(), ReflowInBounds), (String::new(), Exact), (String::new(), Exact)]
        );
    }

    #[test]
    fn parse_pdfa_level_variants() {
        assert_eq!(parse_pdfa_level("2b").unwrap(), PdfALevel::A2b);
        assert_eq!(parse_pdfa_level("PDF/A-1b").unwrap(), PdfALevel::A1b);
        assert_eq!(parse_pdfa_level("3u").unwrap(), PdfALevel::A3u);
        assert!(parse_pdfa_level("5z").is_err());
    }

    /// The accessible conformance levels have to survive being parsed.
    ///
    /// They did not: the prefix stripping ended in `.replace("a", "")`, which
    /// does not care where in the string the letter sits, so `"2a"` arrived at
    /// the match arm as `"2"` and came back as PDF/A-2b. The `"1a"`, `"2a"` and
    /// `"3a"` arms were unreachable, and a caller asking for the accessible
    /// level was silently given the basic one — no error, no warning, a
    /// different document than the one requested.
    #[test]
    fn parse_pdfa_level_keeps_the_accessible_conformance() {
        assert_eq!(parse_pdfa_level("1a").unwrap(), PdfALevel::A1a);
        assert_eq!(parse_pdfa_level("2a").unwrap(), PdfALevel::A2a);
        assert_eq!(parse_pdfa_level("3a").unwrap(), PdfALevel::A3a);
        assert_eq!(parse_pdfa_level("PDF/A-2a").unwrap(), PdfALevel::A2a);
        assert_eq!(parse_pdfa_level("pdfa-3a").unwrap(), PdfALevel::A3a);
        assert_eq!(parse_pdfa_level("A-1a").unwrap(), PdfALevel::A1a);
    }

    /// The prefixes the doc comment promises, and nothing beyond them.
    #[test]
    fn parse_pdfa_level_accepts_the_documented_spellings() {
        for spelling in ["2b", " 2B ", "a-2b", "A2b", "pdfa-2b", "pdf/a-2b", "pdf/a2b"] {
            assert_eq!(
                parse_pdfa_level(spelling).unwrap(),
                PdfALevel::A2b,
                "{spelling} did not parse as PDF/A-2b"
            );
        }
        assert_eq!(parse_pdfa_level("4e").unwrap(), PdfALevel::A4e);
        assert!(parse_pdfa_level("").is_err());
        assert!(parse_pdfa_level("2z").is_err());
    }

    // === Toolbar operation backends ===
    // Drives the exact engine entry points the desktop toolbar buttons invoke,
    // on a real 2-page PDF, and verifies real output. The engine code is the
    // same on macOS, Windows, and Linux, so this exercises all three platforms.
    const SAMPLE_PDF: &[u8] = include_bytes!("../tests/fixtures/two_pages.pdf");

    fn sample_doc() -> OpenDocument {
        OpenDocument::open_bytes(SAMPLE_PDF.to_vec()).expect("open sample pdf")
    }

    fn op_tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("pdfluent_op_tests");
        std::fs::create_dir_all(&dir).expect("mk tmp dir");
        dir.join(name)
    }

    #[test]
    fn op_open_reports_page_count() {
        let info = sample_doc().document_info();
        assert!(info.page_count >= 2, "expected >=2 pages, got {}", info.page_count);
    }

    #[test]
    fn op_render_page_and_thumbnail_produce_image_bytes() {
        let doc = sample_doc();
        let page = doc.render_page(0, 1.5).expect("render_page");
        assert!(page.width > 0 && page.height > 0, "zero-size render");
        assert!(page.data_base64.len() > 1000, "render too small: {} b64 chars", page.data_base64.len());
        let thumb = doc.render_thumbnail(0).expect("render_thumbnail");
        assert!(thumb.width > 0 && thumb.data_base64.len() > 200, "thumbnail too small");
    }

    #[test]
    fn op_extract_text_returns_content() {
        let text = sample_doc().extract_page_text(0).expect("extract_page_text");
        assert!(!text.trim().is_empty(), "no text extracted from page 0");
    }

    #[test]
    fn op_save_writes_reopenable_pdf() {
        let mut doc = sample_doc();
        let out = op_tmp("saved.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save_to");
        let bytes = std::fs::read(&out).expect("read saved");
        assert!(bytes.starts_with(b"%PDF"), "saved file is not a PDF");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen saved");
        assert!(reopened.document_info().page_count >= 2);
    }

    #[test]
    fn op_extract_pages_to_file_yields_single_page() {
        let out = op_tmp("extracted.pdf");
        sample_doc()
            .extract_pages_to_file(&[0_u32], out.to_str().unwrap())
            .expect("extract_pages_to_file");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen extracted");
        assert_eq!(reopened.document_info().page_count, 1, "extract should yield 1 page");
    }

    #[test]
    fn op_merge_pdfs_combines_page_counts() {
        let a = op_tmp("merge_a.pdf");
        let b = op_tmp("merge_b.pdf");
        let out = op_tmp("merged.pdf");
        std::fs::write(&a, SAMPLE_PDF).unwrap();
        std::fs::write(&b, SAMPLE_PDF).unwrap();
        merge_pdfs(
            &[a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()],
            out.to_str().unwrap(),
        )
        .expect("merge_pdfs");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen merged");
        assert!(
            reopened.document_info().page_count >= 4,
            "merged should have >=4 pages, got {}",
            reopened.document_info().page_count
        );
    }

    #[test]
    fn op_split_into_pages_yields_one_pdf_per_page() {
        let doc = sample_doc();
        let dir = op_tmp("split_out");
        std::fs::create_dir_all(&dir).unwrap();
        let files = split_into_pages(&doc.lopdf_doc, dir.to_str().unwrap()).expect("split_into_pages");
        assert!(files.len() >= 2, "expected >=2 split files, got {}", files.len());
        for f in &files {
            assert!(OpenDocument::open(f).is_ok(), "split output not a valid PDF: {f}");
        }
    }

    #[test]
    fn op_rotate_pages_keeps_document_valid() {
        let mut doc = sample_doc();
        doc.rotate_pages(&[0_u32], 90).expect("rotate_pages");
        let out = op_tmp("rotated.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save rotated");
        assert!(OpenDocument::open(out.to_str().unwrap()).is_ok(), "rotated doc not reopenable");
    }

    #[test]
    fn op_search_text_finds_known_word() {
        let pages = sample_doc().search_text("Hello");
        assert!(!pages.is_empty(), "search for 'Hello' found nothing");
    }

    #[test]
    fn op_replace_text_span_writes_parser_backed_content_stream() {
        let mut doc = sample_doc();
        let before = doc.extract_page_text(0).expect("extract text before replacement");
        assert!(before.contains("Hello"), "fixture should contain text to replace: {before:?}");

        let result = doc
            .replace_text_span(0, "Hello", "Hello native vector editor", None)
            .expect("replace_text_span");
        assert!(result.replaced, "replacement failed: {:?}", result.reason);

        let after = doc.extract_page_text(0).expect("extract text after replacement");
        assert!(
            after.contains("Hello native vector editor"),
            "replacement was not visible through the synced render/extract document: {after:?}"
        );
    }

    /// In-memory PDF with one text block of three lines (separate Td-positioned
    /// Tj ops, same font), where the middle line is split across two Tj
    /// operators — the shape that forces replace_text through the cross-run path.
    fn multiline_fixture_bytes() -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.7");
        let font_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        }));
        let resources = dictionary! {
            "Font" => Object::Dictionary(dictionary! { "F1" => Object::Reference(font_id) }),
        };
        let content: &[u8] = b"BT /F1 12 Tf 72 700 Td (First line here.) Tj 0 -14 Td (Some words to ) Tj (edit now.) Tj 0 -14 Td (Third line stays.) Tj ET";
        let content_id = doc.add_object(Object::Stream(Stream::new(dictionary! {}, content.to_vec())));
        let page_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => Object::Dictionary(resources),
        }));
        let pages_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1_i64,
        }));
        if let Ok(Object::Dictionary(ref mut d)) = doc.get_object_mut(page_id) {
            d.set("Parent", Object::Reference(pages_id));
        }
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize multiline fixture");
        bytes
    }

    /// One page, MediaBox [0 0 600 800], a black 200 x 20 box at
    /// [100 700 300 720], with the given /Rotate and an optional CropBox.
    fn s14_page_bytes(rotate: i64, crop: Option<[i64; 4]>) -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};
        let mut doc = Document::with_version("1.7");
        let content: &[u8] = b"0 0 0 rg 100 700 200 20 re f";
        let content_id =
            doc.add_object(Object::Stream(Stream::new(dictionary! {}, content.to_vec())));
        let mut page = dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => Object::Dictionary(dictionary! {}),
            "Rotate" => rotate,
        };
        if let Some(c) = crop {
            page.set("CropBox", c.iter().map(|v| Object::Integer(*v)).collect::<Vec<_>>());
        }
        let page_id = doc.add_object(Object::Dictionary(page));
        let pages_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1_i64,
        }));
        if let Ok(Object::Dictionary(ref mut d)) = doc.get_object_mut(page_id) {
            d.set("Parent", Object::Reference(pages_id));
        }
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize S14 fixture");
        bytes
    }

    // S14 (#1046 rest): the page info carried only the MediaBox size, so the
    // overlays could not know that the renderer draws the CropBox turned by
    // /Rotate.
    #[test]
    fn page_info_reports_the_visible_box_and_the_rotation() {
        type Case = (i64, Option<[i64; 4]>, [f64; 4], u32);
        let cases: [Case; 6] = [
            (0, None, [0.0, 0.0, 600.0, 800.0], 0),
            (90, None, [0.0, 0.0, 600.0, 800.0], 90),
            (180, None, [0.0, 0.0, 600.0, 800.0], 180),
            (-90, None, [0.0, 0.0, 600.0, 800.0], 270),
            (0, Some([50, 100, 550, 750]), [50.0, 100.0, 550.0, 750.0], 0),
            // A CropBox reaching past the MediaBox is clipped to it.
            (270, Some([50, 100, 700, 900]), [50.0, 100.0, 600.0, 800.0], 270),
        ];
        for (rotate, crop, view_box, rotation) in cases {
            let doc = OpenDocument::open_bytes(s14_page_bytes(rotate, crop)).expect("open");
            let page = &doc.document_info().pages[0];
            assert_eq!(page.view_box, view_box, "/Rotate {rotate}, CropBox {crop:?}");
            assert_eq!(page.rotation, rotation, "/Rotate {rotate}, CropBox {crop:?}");
            assert_eq!((page.width_pt, page.height_pt), (600.0, 800.0));
        }
    }

    // The box the overlays compute (src/viewer/geometry/pageSpace.ts) has to
    // be where the renderer paints. Rendered at 72 dpi, one pixel is one
    // point; the expected boxes are the ones the vitest table expects for the
    // same field (pageSpace.test.ts), left/top/width/height from the top-left.
    #[test]
    fn the_renderer_paints_the_field_where_the_overlay_puts_it() {
        let crop = Some([50, 100, 550, 750]);
        let cases: [(i64, Option<[i64; 4]>, [u32; 4]); 6] = [
            (0, None, [100, 80, 200, 20]),
            (90, None, [700, 100, 20, 200]),
            (180, None, [300, 700, 200, 20]),
            (270, None, [80, 300, 20, 200]),
            (0, crop, [50, 30, 200, 20]),
            (90, crop, [600, 50, 20, 200]),
        ];
        for (rotate, crop, want) in cases {
            let doc = OpenDocument::open_bytes(s14_page_bytes(rotate, crop)).expect("open");
            let options = RenderOptions { dpi: 72.0, ..Default::default() };
            let page = doc.render_doc.render_page(0, &options).expect("render");
            let (w, h) = (page.width, page.height);
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    if page.pixels[i] < 128 && page.pixels[i + 1] < 128 && page.pixels[i + 2] < 128 {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                    }
                }
            }
            assert!(x1 > 0, "/Rotate {rotate}, CropBox {crop:?}: nothing painted");
            let got = [x0, y0, x1 - x0, y1 - y0];
            let close = got.iter().zip(want.iter()).all(|(g, e)| g.abs_diff(*e) <= 1);
            assert!(close, "/Rotate {rotate}, CropBox {crop:?}: painted at {got:?}, overlay expects {want:?}");
        }
    }

    /// [`s14_page_bytes`] with a line of 20 pt Helvetica text "Hello" set at
    /// user-space (100, 700) in place of the box.
    fn s15_text_page_bytes(rotate: i64, crop: Option<[i64; 4]>) -> Vec<u8> {
        use lopdf::{dictionary, Object};
        let raw = s14_page_bytes(rotate, crop);
        let mut doc = lopdf::Document::load_mem(&raw).expect("reload S14 fixture");
        let page_id = *doc.get_pages().get(&1).expect("page 1");
        let font_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        }));
        let content_id = doc.add_object(Object::Stream(lopdf::Stream::new(
            dictionary! {},
            b"BT /F1 20 Tf 100 700 Td (Hello) Tj ET".to_vec(),
        )));
        if let Ok(Object::Dictionary(ref mut d)) = doc.get_object_mut(page_id) {
            d.set("Contents", Object::Reference(content_id));
            d.set(
                "Resources",
                Object::Dictionary(dictionary! {
                    "Font" => Object::Dictionary(dictionary! { "F1" => Object::Reference(font_id) }),
                }),
            );
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize S15 fixture");
        bytes
    }

    // S15: which space the engine's text spans are in. Not user space: a
    // span's x/y is its first glyph's origin on the page as rendered (the
    // CropBox turned by /Rotate), in points from the rendered page's
    // bottom-left corner, y up; its width runs along the text whatever the
    // turn, and `transform` says which way the text reads. On a turned page
    // the glyphs come back one span each, or a few, and the width of a span
    // of several turned glyphs is not their length ("llo" reports one
    // glyph's width at this pin). src/viewer/geometry/pageSpace.ts
    // (`runTurnOf`, `runBox`, `textRectToPdf`) is written against exactly
    // this, and its vitest table builds its engine spans the same way.
    #[test]
    fn text_spans_are_in_the_rendered_page_space() {
        let crop = Some([50, 100, 550, 750]);
        // /Rotate, CropBox, the origin of "Hello" (set at user space (100, 700))
        // on the rendered page with y up, and the reading direction (a, b).
        type Case = (i64, Option<[i64; 4]>, [f64; 2], [f64; 2]);
        let cases: [Case; 6] = [
            (0, None, [100.0, 700.0], [1.0, 0.0]),
            (90, None, [700.0, 500.0], [0.0, -1.0]),
            (180, None, [500.0, 100.0], [-1.0, 0.0]),
            (270, None, [100.0, 100.0], [0.0, 1.0]),
            (0, crop, [50.0, 600.0], [1.0, 0.0]),
            (90, crop, [600.0, 450.0], [0.0, -1.0]),
        ];
        for (rotate, crop, origin, dir) in cases {
            let mut doc =
                OpenDocument::open_bytes(s15_text_page_bytes(rotate, crop)).expect("open");
            let spans = doc.extract_page_text_spans(0).expect("spans");
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(text, "Hello", "/Rotate {rotate}, CropBox {crop:?}");
            let first = &spans[0];
            let at = [first.x, first.y];
            let close = at.iter().zip(origin.iter()).all(|(g, w)| (g - w).abs() < 0.5);
            assert!(close, "/Rotate {rotate}, CropBox {crop:?}: first glyph at {at:?}, expected {origin:?}");
            assert!((first.height - 20.0).abs() < 0.5, "height is the size across the text");
            let t = first.transform.expect("transform");
            let len = (t[0] * t[0] + t[1] * t[1]).sqrt();
            let got = [t[0] / len, t[1] / len];
            let same = got.iter().zip(dir.iter()).all(|(g, w)| (g - w).abs() < 1e-6);
            assert!(same, "/Rotate {rotate}, CropBox {crop:?}: reads {got:?}, expected {dir:?}");
        }
    }

    // J-77: the engine's `Position::Center` puts the *start* of the text at the
    // page centre, so a 72 pt "CONFIDENTIAL" at 45 degrees ran off the top-right
    // corner of a Letter page. SDK 1.7's text extraction stops at the page
    // edge and read "CONFIDENTI". The watermark is centred on the page and fits.
    #[test]
    fn a_watermark_is_centred_and_stays_on_the_page() {
        for text in ["CONFIDENTIAL", "DRAFT", "DO NOT DISTRIBUTE OUTSIDE THE COMPANY"] {
            let mut doc = OpenDocument::open_bytes(multiline_fixture_bytes()).expect("open fixture");
            doc.add_watermark(text, 0.3).expect("watermark");
            let page = doc.extract_page_text(0).expect("page text");
            assert!(page.contains(text), "{text:?} is cut off by the page edge: {page:?}");
            let (x, y, size) = watermark_origin(&doc);
            let width = crate::annot_write::text_width(text, size) * std::f32::consts::FRAC_1_SQRT_2;
            let mid_x = x + width / 2.0;
            let mid_y = y + width / 2.0;
            assert!((mid_x - 306.0).abs() < 30.0 && (mid_y - 396.0).abs() < 30.0, "{text:?} is not centred: mid ({mid_x}, {mid_y})");
            assert!(x >= 0.0 && y >= 0.0 && x + width <= 612.0 && y + width <= 792.0, "{text:?} leaves the page");
        }
    }

    /// Start point and font size of the watermark text on page 1.
    fn watermark_origin(doc: &OpenDocument) -> (f32, f32, f32) {
        let page_id = *doc.lopdf_doc.get_pages().get(&1).expect("page 1");
        let content = doc.lopdf_doc.get_and_decode_page_content(page_id).expect("content");
        let mut size = 0.0;
        for op in &content.operations {
            if op.operator == "Tf" {
                if let Some(s) = op.operands.get(1).and_then(|o| o.as_float().ok()) {
                    size = s;
                }
            }
            if op.operator == "Tm" {
                let f = |i: usize| op.operands[i].as_float().expect("number");
                return (f(4), f(5), size);
            }
        }
        panic!("no watermark text matrix");
    }

    #[test]
    fn op_replace_text_span_preserves_multiline_layout() {
        // Regression for the release-blocking multiline collapse: editing one
        // line of a multi-line block must not concatenate the whole block into
        // the first line's operator.
        let mut doc =
            OpenDocument::open_bytes(multiline_fixture_bytes()).expect("open multiline fixture");

        let result = doc
            .replace_text_span(0, "Some words to edit now.", "Some words to edit.", None)
            .expect("replace_text_span");
        assert!(result.replaced, "replacement failed: {:?}", result.reason);

        let expected = "First line here.Some words to edit.Third line stays.";
        let runs = pdf_manip::text_run::extract_page_text_runs(&doc.lopdf_doc, 1)
            .expect("extract runs after edit");
        assert_eq!(
            runs.first().map(|r| r.text.as_str()),
            Some("First line here."),
            "first line must keep only its own text"
        );
        assert_eq!(
            runs.last().map(|r| r.text.as_str()),
            Some("Third line stays."),
            "third line must not be emptied"
        );
        let combined: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(combined, expected);

        // Save → reopen: the layout-preserving edit must survive a round-trip.
        let out = op_tmp("multiline_edited.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save multiline");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen multiline");
        let reopened_runs = pdf_manip::text_run::extract_page_text_runs(&reopened.lopdf_doc, 1)
            .expect("extract runs after reopen");
        let reopened_combined: String = reopened_runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(reopened_combined, expected);
        assert_eq!(
            reopened_runs.first().map(|r| r.text.as_str()),
            Some("First line here.")
        );
        assert_eq!(
            reopened_runs.last().map(|r| r.text.as_str()),
            Some("Third line stays.")
        );
    }


    /// In-memory page carrying the same word twice, on two lines, in one font.
    /// Two occurrences are what makes an anchor necessary: a writer that always
    /// takes "the first match" cannot be told which one the user clicked.
    fn two_occurrence_fixture_bytes() -> Vec<u8> {
        one_page_fixture(
            b"BT /F1 12 Tf 72 720 Td (Lorem one) Tj 0 -30 Td (Lorem two) Tj ET",
            None,
        )
    }

    /// Same shape, but the font's encoding is an explicit /Differences table
    /// covering only the characters the page already shows. Anything outside it
    /// can only be written through an injected standard font — which is the
    /// decision the result has to report instead of making it silently.
    fn narrow_encoding_fixture_bytes() -> Vec<u8> {
        use lopdf::{dictionary, Object};
        let differences = Object::Array(vec![
            32.into(),
            Object::Name(b"space".to_vec()),
            76.into(),
            Object::Name(b"L".to_vec()),
            101.into(),
            Object::Name(b"e".to_vec()),
            109.into(),
            Object::Name(b"m".to_vec()),
            110.into(),
            Object::Name(b"n".to_vec()),
            111.into(),
            Object::Name(b"o".to_vec()),
            114.into(),
            Object::Name(b"r".to_vec()),
            116.into(),
            Object::Name(b"t".to_vec()),
            119.into(),
            Object::Name(b"w".to_vec()),
        ]);
        one_page_fixture(
            b"BT /F1 12 Tf 72 720 Td (Lorem one) Tj 0 -30 Td (Lorem two) Tj ET",
            Some(dictionary! {
                "Type" => "Encoding",
                "Differences" => differences,
            }),
        )
    }

    /// A page whose glyphs disagree with the `/ActualText` wrapped around them.
    /// Rewriting the glyphs would leave the accessible text saying the old
    /// thing, so the engine refuses and the editor has to say why.
    fn actual_text_fixture_bytes() -> Vec<u8> {
        one_page_fixture(
            b"BT /F1 12 Tf 72 720 Td /Span <</ActualText (Lorem)>> BDC (L\xfarem) Tj EMC ET",
            None,
        )
    }

    /// One-page document with a single Type1 Helvetica resource named `F1`,
    /// optionally carrying an explicit `/Encoding` dictionary.
    fn one_page_fixture(content: &[u8], encoding: Option<lopdf::Dictionary>) -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.7");
        let mut font = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        };
        if let Some(enc) = encoding {
            font.set("Encoding", Object::Dictionary(enc));
        }
        let font_id = doc.add_object(Object::Dictionary(font));
        let resources = dictionary! {
            "Font" => Object::Dictionary(dictionary! { "F1" => Object::Reference(font_id) }),
        };
        let content_id =
            doc.add_object(Object::Stream(Stream::new(dictionary! {}, content.to_vec())));
        let page_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => Object::Dictionary(resources),
        }));
        let pages_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1_i64,
        }));
        if let Ok(Object::Dictionary(ref mut d)) = doc.get_object_mut(page_id) {
            d.set("Parent", Object::Reference(pages_id));
        }
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize fixture");
        bytes
    }

    fn page_run_texts(doc: &OpenDocument) -> Vec<String> {
        pdf_manip::text_run::extract_page_text_runs(&doc.lopdf_doc, 1)
            .expect("extract runs")
            .into_iter()
            .map(|r| r.text)
            .collect()
    }

    /// The occurrence the user pointed at is the one that changes. The legacy
    /// writer took the first match on the page, so editing the second line
    /// silently rewrote the first one.
    /// The caches are only correct because every path that replaces the
    /// underlying documents drops them. That list is not enforceable by the
    /// type system and it grows: `sync_after_mutation`, the signing reload and
    /// the XFA flatten are the three today. A fourth added without dropping the
    /// caches would serve the text of the document as it was — no crash, no
    /// failing assertion anywhere else, just stale words on screen.
    #[test]
    fn page_caches_are_dropped_wherever_the_document_is_replaced() {
        let source = include_str!("pdf_engine.rs");
        let mut current = String::from("<file scope>");
        let mut offenders: Vec<String> = Vec::new();
        let mut body = String::new();
        let mut bodies: Vec<(String, String)> = Vec::new();
        for line in source.lines() {
            let trimmed = line.trim_start();
            let is_fn_start = line.starts_with("    pub fn ") || line.starts_with("    fn ");
            if is_fn_start {
                bodies.push((current.clone(), std::mem::take(&mut body)));
                current = trimmed.to_string();
            }
            body.push_str(line);
            body.push('\n');
        }
        bodies.push((current, body));

        for (signature, text) in bodies {
            let replaces = text.contains("self.lopdf_doc = ")
                || text.contains("self.pdf_doc = ")
                || text.contains("*self = ");
            if !replaces {
                continue;
            }
            // `*self = <a freshly opened document>` carries empty caches with
            // it, so it needs nothing further.
            let handled = text.contains("sync_after_mutation")
                || text.contains("invalidate_page_caches")
                || text.contains("*self = ");
            if !handled {
                offenders.push(signature);
            }
        }
        assert!(
            offenders.is_empty(),
            "these replace the document without dropping the per-page caches, so text runs and \
             spans of the previous document stay live: {offenders:?}"
        );
    }

    /// A second read of the same page must not interpret it again.
    #[test]
    fn page_text_is_extracted_once_until_something_changes() {
        let mut doc = sample_doc();

        let first = doc.extract_page_text_spans(0).expect("spans");
        let second = doc.extract_page_text_spans(0).expect("spans again");
        assert_eq!(first.len(), second.len());
        assert_eq!(doc.spans_cache.misses.get(), 1, "the first read must miss");
        assert_eq!(doc.spans_cache.hits.get(), 1, "the second read must hit");

        // Runs are the other half: format and style each look one up, so a
        // commit changing size and weight decoded the page's content stream
        // twice.
        let _ = doc.page_runs(1).expect("runs");
        let _ = doc.page_runs(1).expect("runs again");
        assert_eq!(doc.runs_cache.misses.get(), 1);
        assert_eq!(doc.runs_cache.hits.get(), 1);
    }

    /// The failure that matters: a cache that outlives the edit. After a
    /// mutation the next read has to see the new text, not the memo.
    #[test]
    fn a_mutation_drops_the_memoised_page() {
        let mut doc = sample_doc();
        let before = doc.extract_page_text_spans(0).expect("spans");
        assert!(
            before.iter().any(|span| span.text.contains("Hello")),
            "fixture no longer contains the word this case edits"
        );

        let result = doc
            .replace_text_span(0, "Hello", "Howdy", None)
            .expect("replace");
        assert!(result.replaced, "the fixture edit must apply: {result:?}");

        let after = doc.extract_page_text_spans(0).expect("spans after the edit");
        assert!(
            after.iter().any(|span| span.text.contains("Howdy")),
            "the page was served from the cache after it changed"
        );
        assert!(
            !after.iter().any(|span| span.text.contains("Hello")),
            "the old text is still being served"
        );
    }

    #[test]
    fn replace_text_span_replaces_only_the_anchored_occurrence() {
        let mut doc =
            OpenDocument::open_bytes(two_occurrence_fixture_bytes()).expect("open fixture");

        let result = doc
            .replace_text_span(
                0,
                "Lorem",
                "Ipsum",
                Some(SpanAnchor {
                    x: 72.0,
                    y: 690.0,
                    width: 60.0,
                    height: 12.0,
                }),
            )
            .expect("replace_text_span");

        assert!(result.replaced, "anchored replace failed: {result:?}");
        assert_eq!(result.occurrence_index, Some(1), "wrong occurrence chosen");
        assert_eq!(result.occurrence_count, Some(2));
        assert_eq!(
            page_run_texts(&doc),
            vec!["Lorem one".to_string(), "Ipsum two".to_string()],
            "the anchored occurrence must be the only one that changed"
        );
    }

    /// No anchor means the first occurrence, which is what the golden gate and
    /// the two older regression tests rely on.
    #[test]
    fn replace_text_span_without_anchor_takes_the_first_occurrence() {
        let mut doc =
            OpenDocument::open_bytes(two_occurrence_fixture_bytes()).expect("open fixture");

        let result = doc
            .replace_text_span(0, "Lorem", "Ipsum", None)
            .expect("replace_text_span");

        assert!(result.replaced, "unanchored replace failed: {result:?}");
        assert_eq!(result.occurrence_index, Some(0));
        assert_eq!(
            page_run_texts(&doc),
            vec!["Ipsum one".to_string(), "Lorem two".to_string()]
        );
    }

    /// Whether the original font wrote the replacement, or a standard font
    /// stood in for it, is a visible fact about the page. It used to be neither
    /// reported nor knowable.
    #[test]
    fn replace_text_span_reports_font_decision() {
        let mut kept =
            OpenDocument::open_bytes(two_occurrence_fixture_bytes()).expect("open fixture");
        let same_font = kept
            .replace_text_span(0, "Lorem", "Ipsum", None)
            .expect("replace_text_span");
        assert!(same_font.replaced, "{same_font:?}");
        assert_eq!(same_font.font_substituted, Some(false));
        assert_eq!(same_font.font_used.as_deref(), Some("F1"));
        assert_eq!(same_font.fit_applied.as_deref(), Some("exact"));

        // The narrow /Differences encoding has no 'é', so writing one needs the
        // injected Helvetica — allowed, but never silent.
        let mut substituted =
            OpenDocument::open_bytes(narrow_encoding_fixture_bytes()).expect("open fixture");
        let fallback = substituted
            .replace_text_span(0, "Lorem", "Lorém", None)
            .expect("replace_text_span");
        assert!(
            fallback.replaced,
            "InjectStandard must write the text, not refuse it: {fallback:?}"
        );
        assert_eq!(fallback.font_substituted, Some(true));
        assert_ne!(
            fallback.font_used.as_deref(),
            Some("F1"),
            "a substituted glyph run must name the font that actually wrote it"
        );

        // WinAnsi is the ceiling of the injected font: above U+00FF the honest
        // answer is a refusal, not a box on the page.
        let mut refused =
            OpenDocument::open_bytes(narrow_encoding_fixture_bytes()).expect("open fixture");
        let outside = refused
            .replace_text_span(0, "Lorem", "Loreμ", None)
            .expect("replace_text_span");
        assert!(!outside.replaced);
        assert_eq!(outside.reason.as_deref(), Some("encoding-not-supported"));
    }

    /// Editing a signed document invalidates the signature. The legacy wrapper
    /// did it anyway and said nothing; now it is refused with a reason the
    /// panel can print.
    #[test]
    fn replace_text_span_refuses_signed_document_with_typed_reason() {
        let mut source = sample_doc();
        let cert = test_certificate_path();
        let out = op_tmp("text_edit_signed_source.pdf");
        let _ = std::fs::remove_file(&out);
        source
            .sign(
                cert.to_str().unwrap(),
                TEST_P12_PASSWORD,
                "I approve this document",
                out.to_str().unwrap(),
            )
            .expect("sign the fixture");
        drop(source);

        let mut signed = OpenDocument::open(out.to_str().unwrap()).expect("reopen signed file");
        assert_eq!(signed.verify_signatures().len(), 1, "fixture must be signed");
        let before = signed.extract_page_text(0).expect("text before");

        let result = signed
            .replace_text_span(0, "Hello", "Nello", None)
            .expect("replace_text_span");

        assert!(!result.replaced, "a signed document must not be rewritten");
        assert_eq!(result.reason.as_deref(), Some("document-signed"));
        assert_eq!(result.signatures_present, Some(true));
        assert!(
            result
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("signed"),
            "the engine's own sentence must reach the user: {:?}",
            result.detail
        );
        assert_eq!(
            signed.extract_page_text(0).expect("text after"),
            before,
            "a refused edit must leave the document alone"
        );
        let _ = std::fs::remove_file(&out);
    }

    /// `/ActualText` is what a screen reader reads. Rewriting the glyphs under
    /// it would make the two disagree, so the edit is refused by name.
    #[test]
    fn replace_text_span_refuses_actual_text_conflict() {
        let mut doc = OpenDocument::open_bytes(actual_text_fixture_bytes()).expect("open fixture");

        let result = doc
            .replace_text_span(0, "Lúrem", "Lorem", None)
            .expect("replace_text_span");

        assert!(!result.replaced, "{result:?}");
        assert_eq!(result.reason.as_deref(), Some("tagged-text-conflict"));
        assert!(
            result
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("ActualText"),
            "the detail must name the conflict: {:?}",
            result.detail
        );
    }

    /// The whole point, on real bytes: the word the user changed is in the
    /// saved file, and the line that merely contains the same word is not.
    #[test]
    fn sample_text_edit_survives_save_and_reopen() {
        const SAMPLE_TEXT_PDF: &[u8] = include_bytes!("../../tests/fixtures/sample-text.pdf");
        let mut doc =
            OpenDocument::open_bytes(SAMPLE_TEXT_PDF.to_vec()).expect("open sample-text.pdf");
        assert_eq!(doc.page_count(), 3);

        let result = doc
            .replace_text_span(
                0,
                "Lorem ipsum visual E2E page one",
                "Lorem ipsum visual E2E page uno",
                Some(SpanAnchor {
                    x: 72.0,
                    y: 720.0,
                    width: 340.0,
                    height: 24.0,
                }),
            )
            .expect("replace_text_span");
        assert!(result.replaced, "{result:?}");

        // Live document first: a commit that only shows up after a reload is
        // the stale-render bug this route already had once.
        let live = doc.extract_page_text(0).expect("live text");
        assert!(live.contains("page uno"), "live extract is stale: {live:?}");

        let out = op_tmp("sample_text_edit.pdf");
        let _ = std::fs::remove_file(&out);
        doc.save_to(out.to_str().unwrap()).expect("save");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen");

        assert_eq!(reopened.page_count(), 3, "the edit changed the page count");
        let text = reopened.extract_page_text(0).expect("reopened text");
        assert!(
            text.contains("Lorem ipsum visual E2E page uno"),
            "the edit did not survive the save: {text:?}"
        );
        assert!(
            text.contains("Search target Lorem appears on this page."),
            "the other line on the page was rewritten too: {text:?}"
        );
        let _ = std::fs::remove_file(&out);
    }

    /// The eleven keys the frontend reads. Renaming one here without renaming
    /// it in `src/lib/textSpanWireContract.ts` breaks the editor silently, so
    /// both halves are pinned.
    #[test]
    fn text_replace_result_wire_contract_is_stable() {
        let result = TextReplaceResult {
            replaced: true,
            reason: None,
            detail: Some("detail".to_string()),
            occurrence_index: Some(0),
            occurrence_count: Some(2),
            font_used: Some("F1".to_string()),
            font_substituted: Some(false),
            fit_applied: Some("exact".to_string()),
            signatures_present: Some(false),
            usage_rights_invalidated: Some(false),
            tags_affected: Some(false),
            diagnostics: vec![TextReplaceDiagnostic {
                code: "approximate-bbox".to_string(),
                message: "message".to_string(),
            }],
        };
        let value = serde_json::to_value(&result).expect("serialize TextReplaceResult");
        let object = value.as_object().expect("object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "detail",
                "diagnostics",
                "fit_applied",
                "font_substituted",
                "font_used",
                "occurrence_count",
                "occurrence_index",
                "reason",
                "replaced",
                "signatures_present",
                "tags_affected",
                "usage_rights_invalidated",
            ]
        );

        let diagnostic = object["diagnostics"][0]
            .as_object()
            .expect("diagnostic object");
        let mut diagnostic_keys: Vec<&str> = diagnostic.keys().map(String::as_str).collect();
        diagnostic_keys.sort_unstable();
        assert_eq!(diagnostic_keys, vec!["code", "message"]);
    }

    #[test]
    fn op_delete_pages_reduces_count() {
        let mut doc = sample_doc();
        doc.delete_pages(&[0_u32]).expect("delete_pages");
        assert_eq!(doc.document_info().page_count, 1, "delete should leave 1 page");
    }

    #[test]
    fn op_reorder_pages_keeps_document_valid() {
        let mut doc = sample_doc();
        doc.reorder_pages(&[1_u32, 0_u32]).expect("reorder_pages");
        assert_eq!(doc.document_info().page_count, 2);
        let out = op_tmp("reordered.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save reordered");
        assert!(OpenDocument::open(out.to_str().unwrap()).is_ok());
    }

    #[test]
    fn op_compress_produces_valid_pdf() {
        let mut doc = sample_doc();
        let out = op_tmp("compressed.pdf");
        doc.compress(out.to_str().unwrap()).expect("compress");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen compressed");
        assert!(reopened.document_info().page_count >= 2);
    }

    #[test]
    fn op_watermark_keeps_document_valid() {
        let mut doc = sample_doc();
        doc.add_watermark("DRAFT", 0.3).expect("add_watermark");
        let out = op_tmp("watermarked.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save watermarked");
        assert!(OpenDocument::open(out.to_str().unwrap()).is_ok());
    }

    #[test]
    fn op_add_highlight_annotation_persists() {
        let mut doc = sample_doc();
        let before = doc.get_all_annotations().len();
        doc.add_highlight_annotation(0, &[[100.0, 100.0, 220.0, 120.0]], [1.0, 1.0, 0.0])
            .expect("add_highlight_annotation");
        let after = doc.get_all_annotations().len();
        assert!(after > before, "highlight annotation not added ({before} -> {after})");
    }

    #[test]
    fn op_convert_to_docx_produces_non_empty_output() {
        let doc = sample_doc();
        let tmp = op_tmp("converted.docx");
        convert_doc_to_docx(&doc.clone_lopdf(), tmp.to_str().unwrap()).expect("Conversion failed");
        let meta = std::fs::metadata(&tmp).expect("Failed to read output");
        assert!(meta.len() > 0, "DOCX output is 0 bytes!");
        let header = std::fs::read(&tmp).expect("Failed to read back");
        assert!(header.len() > 100, "DOCX output too small: {} bytes", header.len());
        assert_eq!(&header[0..2], b"PK", "DOCX must start with ZIP PK header");
    }

    #[test]
    fn op_convert_to_xlsx_produces_non_empty_output() {
        let doc = sample_doc();
        let tmp = op_tmp("converted.xlsx");
        convert_doc_to_xlsx(&doc.clone_lopdf(), tmp.to_str().unwrap()).expect("Conversion failed");
        let meta = std::fs::metadata(&tmp).expect("Failed to read output");
        assert!(meta.len() > 0, "XLSX output is 0 bytes!");
        let header = std::fs::read(&tmp).expect("Failed to read back");
        assert!(header.len() > 100, "XLSX output too small: {} bytes", header.len());
        assert_eq!(&header[0..2], b"PK", "XLSX must start with ZIP PK header");
    }

    #[test]
    fn op_convert_to_pptx_produces_non_empty_output() {
        let doc = sample_doc();
        let tmp = op_tmp("converted.pptx");
        convert_doc_to_pptx(&doc.clone_lopdf(), tmp.to_str().unwrap()).expect("Conversion failed");
        let meta = std::fs::metadata(&tmp).expect("Failed to read output");
        assert!(meta.len() > 0, "PPTX output is 0 bytes!");
        let header = std::fs::read(&tmp).expect("Failed to read back");
        assert!(header.len() > 100, "PPTX output too small: {} bytes", header.len());
        assert_eq!(&header[0..2], b"PK", "PPTX must start with ZIP PK header");
    }

    #[test]
    fn test_user_file_conversion() {
        let path = "/Users/jasperdewinter/Downloads/CV_Jasper_de_Winter_AnalyticsEngineer (1).pdf";
        if std::path::Path::new(path).exists() {
            let bytes = std::fs::read(path).unwrap();
            let doc = OpenDocument::open_bytes(bytes).expect("Failed to load PDF");
            let tmp_docx = op_tmp("user_converted.docx");
            let tmp_xlsx = op_tmp("user_converted.xlsx");
            let tmp_pptx = op_tmp("user_converted.pptx");

            convert_doc_to_docx(&doc.clone_lopdf(), tmp_docx.to_str().unwrap()).expect("Conversion to DOCX failed");
            let meta_docx = std::fs::metadata(&tmp_docx).unwrap();
            assert!(meta_docx.len() > 0);

            convert_doc_to_xlsx(&doc.clone_lopdf(), tmp_xlsx.to_str().unwrap()).expect("Conversion to XLSX failed");
            let meta_xlsx = std::fs::metadata(&tmp_xlsx).unwrap();
            assert!(meta_xlsx.len() > 0);

            convert_doc_to_pptx(&doc.clone_lopdf(), tmp_pptx.to_str().unwrap()).expect("Conversion to PPTX failed");
            let meta_pptx = std::fs::metadata(&tmp_pptx).unwrap();
            assert!(meta_pptx.len() > 0);
        }
    }

    /// Drift guard (Rust half): the SDK's canonical `TextSpanInfo` must serialise
    /// to exactly the JSON keys listed here. If this test fails, update the TS
    /// interfaces and contract lists in `src/lib/tauri-api.ts` and
    /// `src/lib/textSpanWireContract.ts` together.
    #[test]
    fn text_span_info_wire_contract_is_stable() {
        use pdf_engine::{FontMetrics, WidthSource};

        let span = TextSpanInfo {
            text: "x".to_string(),
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
            font_size: 5.0,
            font_name: Some("Helvetica".to_string()),
            is_bold: true,
            is_italic: true,
            color: Some([0.1, 0.2, 0.3]),
            width_source: WidthSource::Metric,
            char_bounds: vec![[0.0, 0.0, 1.0, 1.0]],
            transform: Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            font_weight: Some(700),
            is_serif: Some(false),
            is_monospace: Some(false),
            render_mode: Some(0),
            font_metrics: Some(FontMetrics {
                ascent: 750.0,
                descent: -250.0,
                cap_height: Some(700.0),
                x_height: Some(500.0),
            }),
        };

        let value = serde_json::to_value(&span).expect("serialize TextSpanInfo");
        let mut keys: Vec<String> = value
            .as_object()
            .expect("TextSpanInfo serialises to a JSON object")
            .keys()
            .cloned()
            .collect();
        keys.sort();

        let mut expected = vec![
            "charBounds",
            "color",
            "font_size",
            "fontMetrics",
            "fontName",
            "fontWeight",
            "height",
            "isBold",
            "isItalic",
            "isMonospace",
            "isSerif",
            "renderMode",
            "text",
            "transform",
            "width",
            "widthSource",
            "x",
            "y",
        ];
        expected.sort_unstable();

        assert_eq!(
            keys, expected,
            "TextSpanInfo wire keys drifted from the editor/TS contract; update \
             src/lib/tauri-api.ts and src/lib/textSpanWireContract.ts together."
        );
    }

    #[test]
    fn pdfa_convert_result_wire_contract_is_stable() {
        let result = PdfAConvertResult {
            validation: PdfAValidationResult {
                compliant: false,
                conformance_level: Some("PDF/A-2b".to_string()),
                error_count: 1,
                warning_count: 2,
                issues: vec![PdfAIssue {
                    rule: "6.1.2".to_string(),
                    severity: "error".to_string(),
                    message: "no output intent".to_string(),
                    location: Some("catalog".to_string()),
                }],
            },
            report: PdfAConvertReportDto {
                page_count: 3,
                text_streams_repositioned: 1,
                output_intent_added: true,
                page_tree_repaired: false,
                fonts_inspected: 4,
                fonts_non_embedded: 2,
                fonts_embedded: 2,
                fonts_failed: vec!["Helvetica: no program".to_string()],
                encryption_removed: false,
                js_actions_removed: 1,
                embedded_files_removed: 0,
                file_attachment_annotations_removed: 0,
                long_string_fixes: 0,
                programs_subsetted: 1,
                subset_bytes_saved: 512,
                warnings: vec!["colour space kept".to_string()],
            },
            output_path: "/tmp/out.pdf".to_string(),
            input_bytes: 100,
            output_bytes: 120,
            size_ratio: 1.2,
            elapsed_ms: 42,
        };

        let value = serde_json::to_value(&result).expect("serialize PdfAConvertResult");
        let object = value
            .as_object()
            .expect("PdfAConvertResult serialises to a JSON object");

        let sorted = |v: &serde_json::Value| -> Vec<String> {
            let mut keys: Vec<String> = v
                .as_object()
                .expect("nested DTO serialises to a JSON object")
                .keys()
                .cloned()
                .collect();
            keys.sort();
            keys
        };
        let expect = |mut e: Vec<&str>| -> Vec<String> {
            e.sort_unstable();
            e.into_iter().map(str::to_string).collect()
        };

        let drift = "PDF/A conversion wire keys drifted from the editor/TS contract; update \
             src/lib/tauri-api.ts and src/lib/pdfaWireContract.ts together.";

        assert_eq!(
            sorted(&value),
            expect(vec![
                "validation",
                "report",
                "output_path",
                "input_bytes",
                "output_bytes",
                "size_ratio",
                "elapsed_ms",
            ]),
            "{drift}"
        );
        assert_eq!(
            sorted(&object["report"]),
            expect(vec![
                "page_count",
                "text_streams_repositioned",
                "output_intent_added",
                "page_tree_repaired",
                "fonts_inspected",
                "fonts_non_embedded",
                "fonts_embedded",
                "fonts_failed",
                "encryption_removed",
                "js_actions_removed",
                "embedded_files_removed",
                "file_attachment_annotations_removed",
                "long_string_fixes",
                "programs_subsetted",
                "subset_bytes_saved",
                "warnings",
            ]),
            "{drift}"
        );
        assert_eq!(
            sorted(&object["validation"]),
            expect(vec![
                "compliant",
                "conformance_level",
                "error_count",
                "warning_count",
                "issues",
            ]),
            "{drift}"
        );
        assert_eq!(
            sorted(&object["validation"]["issues"][0]),
            expect(vec!["rule", "severity", "message", "location"]),
            "{drift}"
        );
    }

    /// PDF/A-4 used to be accepted and quietly converted to A2b: `parse_pdfa_level`
    /// takes "4", the conformance table has no part 4, and the fall-through arm
    /// mapped it onto A2b. The file was A2b, its metadata said A2b, and nothing
    /// told the caller their request had been changed.
    #[test]
    fn pdfa_conversion_refuses_a_level_it_cannot_write() {
        for level in [PdfALevel::A4, PdfALevel::A4f, PdfALevel::A4e] {
            let err = pdfa_conformance_for(level).expect_err("PDF/A-4 has no conformance to write");
            assert!(
                err.contains("PDF/A-4"),
                "the refusal has to name the level: {err}"
            );
        }
        assert_eq!(
            pdfa_conformance_for(PdfALevel::A2u).expect("2u is writable"),
            pdf_manip::pdfa::PdfAConformance::A2u
        );
    }

    #[test]
    fn form_model_wire_contract_is_stable() {
        // A representative text field plus one widget exercises every level of
        // the wire shape (field, tagged kind, widget, DA).
        let dto = FormFieldModelDto {
            name: "1.1".to_string(),
            kind: FormFieldKindDto::Text {
                multiline: false,
                comb: true,
                password: false,
            },
            value: Some("x".to_string()),
            selected_values: None,
            default_value: None,
            tooltip: Some("Bedrijfsnaam".to_string()),
            read_only: false,
            required: false,
            max_len: Some(9),
            quadding: 1,
            da: DaInfoDto {
                font_name: Some("Helv".to_string()),
                font_size: 0.0,
                color: vec![0.0],
            },
            widgets: vec![WidgetModelDto {
                page_index: Some(1),
                rect: [0.0, 0.0, 90.0, 12.0],
                on_state: None,
                appearance_state: None,
            }],
        };

        let value = serde_json::to_value(&dto).expect("serialize FormFieldModelDto");
        let obj = value.as_object().expect("serialises to a JSON object");
        let mut keys: Vec<String> = obj.keys().cloned().collect();
        keys.sort();
        let mut expected = vec![
            "da",
            "defaultValue",
            "kind",
            "maxLen",
            "name",
            "quadding",
            "readOnly",
            "required",
            "selectedValues",
            "tooltip",
            "value",
            "widgets",
        ];
        expected.sort_unstable();
        assert_eq!(
            keys, expected,
            "FormFieldModelDto wire keys drifted; update src/lib/tauri-api.ts \
             (FormFieldModelDto) and tests/viewer-form-overlay.test.ts together."
        );

        // The tagged kind must expose the `type` discriminant + kind data.
        let kind = obj["kind"].as_object().expect("kind is an object");
        assert_eq!(kind["type"], "text");
        assert!(kind.contains_key("multiline") && kind.contains_key("comb"));

        // Widget + DA camelCase keys are part of the contract.
        let widget = obj["widgets"][0].as_object().expect("widget object");
        for k in ["pageIndex", "rect", "onState", "appearanceState"] {
            assert!(widget.contains_key(k), "widget missing wire key {k}");
        }
        let da = obj["da"].as_object().expect("da object");
        for k in ["fontName", "fontSize", "color"] {
            assert!(da.contains_key(k), "da missing wire key {k}");
        }
    }

    // === AcroForm Save-As roundtrip proof ===
    // Proves that apply_form_value writes a value to the in-memory lopdf document,
    // that save_to serialises it correctly, and that reopening the saved file reads
    // back the same value.  This is the definitive closure for the "Save As"
    // question: NSSavePanel cannot be driven by automation, but the underlying
    // ⌘S code path (save_to on the lopdf Document) is exercised here end-to-end.

    const SAMPLE_ACROFORM_PDF: &[u8] =
        include_bytes!("../tests/fixtures/sample_acroform.pdf");

    #[test]
    fn acroform_fill_save_reopens_with_value() {
        // 1. Load a real AcroForm PDF (I-551 immigration form — multiple text fields).
        let mut doc =
            OpenDocument::open_bytes(SAMPLE_ACROFORM_PDF.to_vec()).expect("open acroform pdf");

        // 2. Discover the first writable text field via the form model.
        let model = doc.get_form_model();
        let text_field = model.iter().find(|f| {
            !f.read_only
                && matches!(
                    f.kind,
                    FormFieldKindDto::Text { .. }
                )
        });
        let field = match text_field {
            Some(f) => f.clone(),
            None => {
                // The PDF has AcroForm but no writable text fields in the model —
                // possibly all read-only or unsupported.  Treat as a known skip.
                eprintln!("acroform_fill_save_reopens_with_value: no writable text field found — skipped");
                return;
            }
        };

        // 3. Fill the field with a sentinel value.
        let sentinel = "PDFLUENT_SAVE_PROOF_2026";
        doc.apply_form_value(&FormWriteRequest::Text {
            name: field.name.clone(),
            value: sentinel.to_string(),
        })
        .expect("apply_form_value should succeed on a writable text field");

        // 4. Save to a temp file (equivalent to ⌘S Save-As path).
        let out = op_tmp("acroform_roundtrip.pdf");
        doc.save_to(out.to_str().unwrap()).expect("save_to");

        // 5. Reopen the saved file — completely fresh parse from disk.
        let reopened =
            OpenDocument::open(out.to_str().unwrap()).expect("reopen saved acroform");

        // 6. Verify the sentinel value is present in the reopened form model.
        let reopened_model = reopened.get_form_model();
        let reopened_field = reopened_model.iter().find(|f| f.name == field.name);
        let persisted_value = reopened_field
            .and_then(|f| f.value.as_deref())
            .unwrap_or("");
        assert_eq!(
            persisted_value, sentinel,
            "form field '{}' value did not persist through save/reopen: got {:?}",
            field.name, persisted_value
        );
    }

    // === Render-path performance baseline ===
    // Not a regression gate — a measurement harness for the render path work.
    // Run: PDFLUENT_BENCH_PDF=/path/to.pdf cargo test --release perf_render_baseline -- --ignored --nocapture
    #[test]
    #[ignore]
    fn perf_render_baseline() {
        use std::time::Instant;

        let path = std::env::var("PDFLUENT_BENCH_PDF")
            .unwrap_or_else(|_| "tests/fixtures/two_pages.pdf".to_string());
        let file_len = std::fs::metadata(&path).expect("bench pdf exists").len();
        println!("\n=== perf_render_baseline: {path} ({file_len} bytes) ===");

        fn median_ms(mut runs: Vec<f64>) -> f64 {
            runs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            runs[runs.len() / 2]
        }
        fn time_ms<R>(f: impl FnOnce() -> R) -> (f64, R) {
            let t = Instant::now();
            let r = f();
            (t.elapsed().as_secs_f64() * 1000.0, r)
        }

        // -- Open path, current shape: fs::read + PdfDocument::open(clone) + lopdf load(path)
        let mut open_runs = Vec::new();
        for _ in 0..5 {
            let (ms, doc) = time_ms(|| OpenDocument::open(&path).expect("open"));
            open_runs.push(ms);
            drop(doc);
        }
        println!("open (current: 2 disk reads + byte clone): {:.2} ms", median_ms(open_runs));

        // -- Open path, stage split
        let (read_ms, bytes) = time_ms(|| std::fs::read(&path).expect("read"));
        let (sdk_open_ms, _pdf_doc) =
            time_ms(|| PdfDocument::open(bytes.clone()).expect("sdk open"));
        let (lopdf_disk_ms, _l1) =
            time_ms(|| lopdf::Document::load(&path).expect("lopdf load disk"));
        let (lopdf_mem_ms, _l2) =
            time_ms(|| lopdf::Document::load_mem(&bytes).expect("lopdf load mem"));
        println!("  fs::read: {read_ms:.2} ms | sdk open(+clone): {sdk_open_ms:.2} ms | lopdf load(path): {lopdf_disk_ms:.2} ms | lopdf load_mem: {lopdf_mem_ms:.2} ms");

        let doc = OpenDocument::open(&path).expect("open");

        // -- document_info split: full vs scan_active_content alone
        let mut info_runs = Vec::new();
        for _ in 0..5 {
            let (ms, _) = time_ms(|| doc.document_info());
            info_runs.push(ms);
        }
        let mut scan_runs = Vec::new();
        for _ in 0..5 {
            let (ms, _) = time_ms(|| doc.scan_active_content());
            scan_runs.push(ms);
        }
        println!(
            "document_info (geometry+acroform+scan): {:.2} ms | scan_active_content alone: {:.2} ms",
            median_ms(info_runs),
            median_ms(scan_runs)
        );

        // -- Render path stage split at viewer scale 2.0 (≈ 144 dpi)
        let options = RenderOptions { dpi: 144.0, render_annotations: true, ..Default::default() };

        // OLD path: raw (possibly XFA) doc — SDK re-flattens per render call.
        let mut old_render_runs = Vec::new();
        for _ in 0..5 {
            let (ms, _) = time_ms(|| doc.pdf_doc.render_page(0, &options).expect("sdk render"));
            old_render_runs.push(ms);
        }
        println!("render page0 @scale2 OLD (raw doc, per-render XFA flatten): {:.2} ms", median_ms(old_render_runs));

        // NEW path: render snapshot (XFA flattened once at open).
        let snapshot = doc.render_snapshot();
        let mut sdk_render_runs = Vec::new();
        let mut rendered_holder = None;
        for _ in 0..5 {
            let (ms, r) = time_ms(|| snapshot.render_page(0, &options).expect("sdk render"));
            sdk_render_runs.push(ms);
            rendered_holder = Some(r);
        }
        let rendered = rendered_holder.unwrap();

        // NEW transport: raw RGBA bytes (header + pixels), no PNG/base64.
        let mut raw_runs = Vec::new();
        for _ in 0..5 {
            let (ms, _) = time_ms(|| render_page_raw_bytes(&snapshot, 0, 2.0).expect("raw render"));
            raw_runs.push(ms);
        }
        println!("render page0 @scale2 NEW (snapshot, raw bytes incl. render): {:.2} ms", median_ms(raw_runs));
        let raw_len = rendered.pixels.len();

        let mut png_runs = Vec::new();
        let mut png_len = 0usize;
        for _ in 0..5 {
            let (ms, png) = time_ms(|| {
                let img = image::RgbaImage::from_raw(
                    rendered.width,
                    rendered.height,
                    rendered.pixels.clone(),
                )
                .unwrap();
                let mut out: Vec<u8> = Vec::new();
                img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
                out
            });
            png_runs.push(ms);
            png_len = png.len();
        }

        let img = image::RgbaImage::from_raw(rendered.width, rendered.height, rendered.pixels.clone()).unwrap();
        let mut png_bytes: Vec<u8> = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png).unwrap();
        let mut b64_runs = Vec::new();
        let mut b64_len = 0usize;
        for _ in 0..5 {
            let (ms, s) = time_ms(|| general_purpose::STANDARD.encode(&png_bytes));
            b64_runs.push(ms);
            b64_len = s.len();
        }

        println!(
            "render page0 @scale2: sdk {:.2} ms | png encode(+clone) {:.2} ms | base64 {:.2} ms",
            median_ms(sdk_render_runs),
            median_ms(png_runs),
            median_ms(b64_runs)
        );
        println!(
            "payload {}x{}: raw RGBA {} KB | png {} KB | base64 {} KB",
            rendered.width,
            rendered.height,
            raw_len / 1024,
            png_len / 1024,
            b64_len / 1024
        );

        // -- Thumbnail stage split
        let mut thumb_runs = Vec::new();
        for _ in 0..5 {
            let (ms, _) = time_ms(|| doc.render_thumbnail(0).expect("thumb"));
            thumb_runs.push(ms);
        }
        println!("render_thumbnail (sdk+png+b64): {:.2} ms", median_ms(thumb_runs));
    }

    // === XFA Phase 0 — page-count regression tests ===
    // Invariants: normal PDFs and AcroForms are unchanged; dynamic XFA now
    // reports the rendered (flattened) page count instead of the 1-page shell.

    // A fixture we generate ourselves (#259). It replaced a third-party
    // immigration form whose redistribution terms were never established; that
    // file is gone, and `include_bytes!` resolves at build time, so these four
    // tests went with it. The replacement is built by
    // `crates/xfa-test-runner/examples/generate_xfa_layout_fixtures.rs` in the
    // engine repository, which also asserts there that the shell stays one page
    // and the layout keeps flattening to three -- the property this file
    // depends on and cannot see.
    const DYNAMIC_XFA_PDF: &[u8] =
        include_bytes!("../tests/fixtures/xl_31_dynamic_multipage_overflow.pdf");

    /// The fixture's field count. Pinned rather than `!is_empty()`: a model that
    /// enumerated one field of fifty would satisfy "not empty" while leaving the
    /// overlay with nothing to place on pages two and three.
    const XFA_FIELD_COUNT: usize = 50;

    #[test]
    fn document_info_page_count_normal_pdf() {
        let info = sample_doc().document_info();
        assert_eq!(info.page_count, 2, "two_pages.pdf must still report 2 pages");
        assert!(!info.xfa_detected, "two_pages.pdf must not be flagged as XFA");
    }

    #[test]
    fn document_info_page_count_acroform() {
        let doc = OpenDocument::open_bytes(SAMPLE_ACROFORM_PDF.to_vec())
            .expect("open acroform");
        let info = doc.document_info();
        assert_eq!(info.page_count, 1, "sample AcroForm is 1 page");
        assert!(!info.xfa_detected, "AcroForm must not be flagged as XFA");
    }

    #[test]
    fn dynamic_xfa_document_info_uses_render_page_count() {
        let doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec())
            .expect("open dynamic XFA");

        let shell_pages = doc.pdf_doc.page_count();
        let render_pages = doc.render_doc_page_count();
        let info = doc.document_info();

        // The fixture is a 1-page shell whose 50 fields lay out over 3 pages.
        assert_eq!(shell_pages, 1, "shell PDF is 1 page");
        assert_eq!(render_pages, 3, "flattened layout produces 3 pages");
        assert!(info.xfa_detected, "must be detected as XFA");
        assert_eq!(
            info.page_count, render_pages as u32,
            "document_info must report the render page count ({render_pages}), not the shell count ({shell_pages})"
        );
        assert_eq!(
            info.pages.len(),
            render_pages,
            "pages vec must have one entry per rendered page"
        );
        // Every rendered page must report a non-zero size.
        for (i, p) in info.pages.iter().enumerate() {
            assert!(p.width_pt > 0.0, "page {i} width must be > 0");
            assert!(p.height_pt > 0.0, "page {i} height must be > 0");
        }
    }

    // ── XFA Phase 1 fill ──────────────────────────────────────────────

    #[test]
    fn xfa_form_model_enumerates_fields() {
        let mut doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec())
            .expect("open dynamic XFA");
        let render_pages = doc.render_doc_page_count();
        let model = doc.xfa_form_model().expect("build XFA form model");

        assert_eq!(
            model.fields.len(),
            XFA_FIELD_COUNT,
            "the fixture declares {XFA_FIELD_COUNT} data-bound fields; the model \
             must enumerate all of them"
        );

        // The session lays out the RAW (pre-suppression) page set: the XFA layout
        // engine over-produces empty repeated `occur` instance pages for some
        // dynamic forms, which the flatten path's Sec. 4.3 suppression drops. So
        // the session's page_count is >= the rendered/flattened page count, and
        // the overlay bounds field placement by the RENDERED count rather than
        // session.page_count. On this fixture the two agree (3 and 3, measured):
        // nothing is suppressed, so it pins the bound and not the gap. A form
        // that does over-produce is what the inequality is there for.
        assert!(
            model.page_count >= render_pages,
            "session layout pages ({}) must be >= rendered pages ({})",
            model.page_count,
            render_pages
        );

        // The overlay only shows fields on rendered pages ("fill visible fields").
        // At least one fillable text field must land within the rendered range,
        // otherwise the overlay would have nothing to offer.
        let visible_fillable_text = model.fields.iter().find(|f| {
            f.field_type == "text"
                && !f.read_only
                && f.page.is_some_and(|p| p < render_pages)
                && f.rect.is_some()
        });
        assert!(
            visible_fillable_text.is_some(),
            "expected a fillable text field on a rendered page"
        );
        let f = visible_fillable_text.unwrap();
        assert!(!f.name.is_empty(), "field must have a name");
        assert!(
            f.widgets.iter().any(|w| w.page < render_pages),
            "field must have a widget on a rendered page"
        );
    }

    #[test]
    fn xfa_fill_persists_across_save_reopen() {
        let mut doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec())
            .expect("open dynamic XFA");
        let model = doc.xfa_form_model().expect("build XFA form model");

        // Choose a fillable, data-bound text field so the value lands in datasets.
        let target = model
            .fields
            .iter()
            .find(|f| f.field_type == "text" && !f.read_only && !f.bind_none)
            .expect("a fillable, datasets-bound text field")
            .name
            .clone();

        let sentinel = "PDFLUENT_XFA_PHASE1";
        doc.set_xfa_field_value(&XfaWriteRequest::Text {
            name: target.clone(),
            value: sentinel.to_string(),
        })
        .expect("set XFA field value");
        assert!(doc.modified, "fill must mark the document dirty");

        // Save and reopen from disk — the round-trip an end user performs.
        let mut out = std::env::temp_dir();
        out.push("pdfluent_xfa_fill_roundtrip.pdf");
        let out_str = out.to_string_lossy().to_string();
        doc.save_to(&out_str).expect("save filled XFA");

        let mut reopened = OpenDocument::open_bytes(
            std::fs::read(&out_str).expect("re-read saved XFA"),
        )
        .expect("reopen saved XFA");
        let model2 = reopened.xfa_form_model().expect("re-read XFA model");
        let again = model2
            .fields
            .iter()
            .find(|f| f.name == target)
            .expect("field still present after reopen");
        assert_eq!(
            again.value, sentinel,
            "filled XFA value must persist across save/reopen"
        );

        let _ = std::fs::remove_file(&out_str);
    }

    // The UEA dynamic-XFA fixture (a Dutch procurement form) lives in the SDK
    // checkout's test-data, not in the editor repo. Its radio control
    // `Type_aanbesteding` carries a `change` script that reveals a conditional
    // section (`Erkenningsregeling…`) and repaginates when set to "3" — the
    // canonical Phase 2 commit-loop demonstration. Feature-gated (the commit loop
    // + QuickJS runtime) and skipped when the fixture is absent (e.g. CI without
    // the test-data, or a non-local checkout layout).
    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn xfa_commit_reveals_conditional_section_on_uea() {
        let uea = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../XFA/test-data/xfa-golden/xfa_test_input.pdf"
        );
        let Ok(bytes) = std::fs::read(uea) else {
            eprintln!("SKIPPED (not a pass): xfa_commit_reveals_conditional_section_on_uea: UEA fixture not at {uea}");
            return;
        };
        let mut doc = OpenDocument::open_bytes(bytes).expect("open UEA");
        doc.set_scripts_allowed(true).expect("allow scripts");

        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Radio {
                name: "formulier1.H1.Heading.Type_aanbesteding".to_string(),
                export: "3".to_string(),
            })
            .expect("commit reveal control");

        eprintln!(
            "=UEA-REVEAL= interactive={} scripts={} pages {}->{} presence_changes={}",
            result.interactive,
            result.scripts_executed,
            result.page_count_before,
            result.page_count_after,
            result.presence_changes.len()
        );

        assert!(result.interactive, "commit ran the interactive change script");
        assert!(result.scripts_executed > 0, "change/calculate scripts executed");
        assert!(
            result.page_count_after > result.page_count_before,
            "revealing a section repaginates: {} -> {}",
            result.page_count_before,
            result.page_count_after
        );
        assert!(
            result
                .presence_changes
                .iter()
                .any(|c| c.name.contains("Erkenningsregeling") && c.after == "visible"),
            "the conditional section must be revealed; changes={:?}",
            result
                .presence_changes
                .iter()
                .map(|c| (c.name.as_str(), c.before.as_str(), c.after.as_str()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn xfa_commit_returns_refreshed_model_and_persists() {
        let mut doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec())
            .expect("open dynamic XFA");
        doc.set_scripts_allowed(true).expect("allow scripts");
        let model = doc.xfa_form_model().expect("build XFA form model");
        let target = model
            .fields
            .iter()
            .find(|f| f.field_type == "text" && !f.read_only && !f.bind_none)
            .expect("a fillable, datasets-bound text field")
            .name
            .clone();

        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: target.clone(),
                value: "PHASE2_COMMIT".to_string(),
            })
            .expect("commit XFA field value");

        // The commit always returns a refreshed model + a sane page-count delta,
        // and surfaces presence changes (possibly empty for a non-triggering field).
        assert!(!result.model.fields.is_empty(), "commit returns a refreshed model");
        assert!(result.page_count_after >= 1, "page_count_after is sane");
        assert_eq!(result.raw_value, "PHASE2_COMMIT");
        assert!(doc.modified, "commit marks the document dirty");

        // Feature-aware: with the commit loop compiled, the edit runs interactively
        // (change/click + calculate scripts); without it, it degrades to a static
        // value write.
        #[cfg(feature = "xfa-interactive")]
        assert!(
            result.interactive,
            "commit must run interactively when xfa-interactive is enabled"
        );
        #[cfg(not(feature = "xfa-interactive"))]
        {
            assert!(!result.interactive, "fallback must report interactive=false");
            assert_eq!(result.scripts_executed, 0);
            assert!(result.presence_changes.is_empty());
            assert_eq!(result.page_count_before, result.page_count_after);
        }

        // Value persists across save/reopen.
        let mut out = std::env::temp_dir();
        out.push("pdfluent_xfa_commit_roundtrip.pdf");
        let out_str = out.to_string_lossy().to_string();
        doc.save_to(&out_str).expect("save committed XFA");
        let mut reopened =
            OpenDocument::open_bytes(std::fs::read(&out_str).expect("re-read")).expect("reopen");
        let m2 = reopened.xfa_form_model().expect("re-read model");
        assert_eq!(
            m2.fields.iter().find(|f| f.name == target).expect("field present").value,
            "PHASE2_COMMIT",
            "committed XFA value persists across save/reopen"
        );
        let _ = std::fs::remove_file(&out_str);
    }

    // ── XFA scripts: recalculation, refusal, and the scripts that cannot run ──
    //
    // `xfa_calc_order.pdf` is generated (tests/fixtures/make_xfa_calc.py): a
    // `total` field whose JavaScript `calculate` multiplies `quantity` by
    // `unit_price`, a FormCalc `change` script on `discount_code` that the
    // sandboxed runtime does not run, and a read-only `internal_ref`.
    const XFA_CALC_PDF: &[u8] = include_bytes!("../tests/fixtures/xfa_calc_order.pdf");
    #[cfg(feature = "xfa-interactive")]
    const XFA_QUANTITY: &str = "order.lines.quantity";
    #[cfg(feature = "xfa-interactive")]
    const XFA_TOTAL: &str = "order.lines.total";

    #[cfg(feature = "xfa-interactive")]
    fn xfa_value(model: &XfaFormModelDto, name: &str) -> String {
        model
            .fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("field {name} in the model"))
            .value
            .clone()
    }

    // Needs the commit loop: without `xfa-interactive` nothing recalculates, and
    // that is the very promise this test holds. CI runs it with the feature on.
    // ── Export writer (#925) ────────────────────────────────────────────────

    fn export_scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pdfluent-export-writer-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn an_export_replaces_the_target_whole() {
        let dir = export_scratch("replace");
        let target = dir.join("out.docx");
        std::fs::write(&target, b"old contents").unwrap();
        write_export_bytes(b"new contents", target.to_str().unwrap(), "DOCX", "hint").expect("export");
        assert_eq!(std::fs::read(&target).unwrap(), b"new contents");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "no temporary file is left next to the export: {names:?}");
    }

    #[test]
    fn a_failed_export_leaves_the_previous_file_and_no_empty_one() {
        let dir = export_scratch("failed");
        let target = dir.join("out.docx");
        std::fs::write(&target, b"the only copy").unwrap();
        // The write dies halfway, the way a full disk does: the old file must be whole.
        let err = write_export_bytes_with(b"new contents", target.to_str().unwrap(), "DOCX", "hint", |file, bytes| {
            std::io::Write::write_all(file, &bytes[..4])?;
            Err(std::io::Error::other("disk full"))
        })
        .unwrap_err();
        assert!(err.contains("Failed to save DOCX file"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"the only copy");
        // The write is refused (the target is read-only): the old file must be untouched.
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&target, perms).unwrap();
        let err = write_export_bytes(b"new contents", target.to_str().unwrap(), "DOCX", "hint").unwrap_err();
        assert!(err.contains("Failed to save DOCX file"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"the only copy");
        // Empty conversions are refused before anything is written.
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&target, perms).unwrap();
        assert!(write_export_bytes(b"", target.to_str().unwrap(), "DOCX", "hint").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"the only copy");
        // A target in a folder that does not exist leaves nothing behind.
        let missing = dir.join("nope").join("out.docx");
        assert!(write_export_bytes(b"x", missing.to_str().unwrap(), "DOCX", "hint").is_err());
        assert!(!missing.exists());
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "only the original file remains: {names:?}");
    }

    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn xfa_commit_recalculates_a_dependent_field() {
        let mut doc = OpenDocument::open_bytes(XFA_CALC_PDF.to_vec()).expect("open calc form");
        doc.set_scripts_allowed(true).expect("allow scripts");
        let before = xfa_value(&doc.xfa_form_model().expect("model"), XFA_TOTAL);

        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: XFA_QUANTITY.to_string(),
                value: "4".to_string(),
            })
            .expect("commit quantity");

        assert!(result.interactive, "the commit ran the scripts");
        assert!(result.scripts_executed > 0, "the calculate script executed");
        assert_eq!(xfa_value(&result.model, XFA_QUANTITY), "4");
        let after = xfa_value(&result.model, XFA_TOTAL);
        assert_eq!(after, "20", "total = quantity 4 x unit price 5");
        assert_ne!(before, after, "the commit changed the dependent field");

        // Save, reopen: the typed value is in the file and the total is
        // recomputed on open (a script's result is not stored).
        let mut out = std::env::temp_dir();
        out.push("pdfluent_xfa_calc_roundtrip.pdf");
        let out_str = out.to_string_lossy().to_string();
        doc.save_to(&out_str).expect("save calc form");
        let mut reopened =
            OpenDocument::open_bytes(std::fs::read(&out_str).expect("re-read")).expect("reopen");
        // Permission belongs to the open document, not to the file.
        reopened.set_scripts_allowed(true).expect("allow scripts");
        let model = reopened.xfa_form_model().expect("model after reopen");
        assert_eq!(xfa_value(&model, XFA_QUANTITY), "4", "typed value survives save and reopen");
        assert_eq!(xfa_value(&model, XFA_TOTAL), "20", "total is recalculated on reopen");
        let _ = std::fs::remove_file(&out_str);
    }

    #[cfg(not(feature = "xfa-interactive"))]
    #[test]
    fn xfa_commit_recalculates_a_dependent_field_needs_the_commit_loop() {
        eprintln!(
            "SKIPPED (not a pass): xfa_commit_recalculates_a_dependent_field: \
             built without the `xfa-interactive` feature"
        );
    }

    #[test]
    fn xfa_commit_to_a_read_only_field_is_refused_with_a_code() {
        let mut doc = OpenDocument::open_bytes(XFA_CALC_PDF.to_vec()).expect("open calc form");
        doc.set_scripts_allowed(true).expect("allow scripts");
        // Granting runs the open lifecycle, which recalculates `total` and so
        // legitimately marks the document modified (the value is written back).
        // What this test holds is that the refused write adds nothing to that.
        let modified_after_grant = doc.modified;
        let err = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: "order.lines.internal_ref".to_string(),
                value: "tampered".to_string(),
            })
            .expect_err("a read-only field refuses the write");
        assert_eq!(err, "XFA_FIELD_READ_ONLY: order.lines.internal_ref");
        assert_eq!(doc.modified, modified_after_grant, "a refused write leaves the document state as it was");

        let missing = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: "order.lines.nothing".to_string(),
                value: "x".to_string(),
            })
            .expect_err("an unknown field is refused");
        assert_eq!(missing, "XFA_FIELD_NOT_FOUND: order.lines.nothing");
    }

    // The count is the engine's script report: a script counts once it was due.
    // `discount_code` has a FormCalc change script, so it is due when that field
    // is committed, not at open. Without the commit loop nothing is reported.
    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn xfa_model_counts_the_formcalc_scripts_that_were_due() {
        let mut doc = OpenDocument::open_bytes(XFA_CALC_PDF.to_vec()).expect("open calc form");
        doc.set_scripts_allowed(true).expect("allow scripts");
        let at_open = doc.xfa_form_model().expect("model");
        assert_eq!(at_open.unsupported_scripts, 0, "no FormCalc script is due at open");

        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: "order.lines.discount_code".to_string(),
                value: "save10".to_string(),
            })
            .expect("commit discount code");
        assert_eq!(result.model.unsupported_scripts, 1, "the FormCalc change script was due and not run");

        // A commit that triggers no FormCalc script reports none.
        let other = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: XFA_QUANTITY.to_string(),
                value: "2".to_string(),
            })
            .expect("commit quantity");
        assert_eq!(other.model.unsupported_scripts, 0);
    }

    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn xfa_commit_names_the_script_that_threw() {
        let mut doc = OpenDocument::open_bytes(XFA_CALC_PDF.to_vec()).expect("open calc form");
        doc.set_scripts_allowed(true).expect("allow scripts");
        assert!(doc.xfa_form_model().expect("model").script_errors.is_empty());
        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: "order.lines.broken_hook".to_string(),
                value: "x".to_string(),
            })
            .expect("a throwing script does not fail the commit");
        let errors: Vec<(&str, &str)> = result
            .model
            .script_errors
            .iter()
            .map(|e| (e.script_id.as_str(), e.kind.as_str()))
            .collect();
        assert_eq!(errors, vec![("order[0].lines[0].broken_hook[0]:change#0", "threw")]);
        assert!(doc.modified, "the typed value still landed");
    }

    // The open lifecycle of `xfa_calc_runaway.pdf` writes `total` and then never
    // returns, so it always ends in the script time limit. A script that did not
    // finish has no result the user asked for: the document stays as it was, so
    // opening the form and closing it does not offer to save.
    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn a_script_that_times_out_on_open_leaves_the_document_clean() {
        let mut doc = OpenDocument::open_bytes(include_bytes!("../tests/fixtures/xfa_calc_runaway.pdf").to_vec())
            .expect("open runaway form");
        let report = doc.set_scripts_allowed(true).expect("allow scripts");
        assert!(report.ran, "the open lifecycle ran");
        let errors: Vec<(String, String)> = doc
            .xfa_form_model()
            .expect("model")
            .script_errors
            .iter()
            .map(|e| (e.script_id.clone(), e.kind.clone()))
            .collect();
        assert_eq!(errors, vec![("order[0].lines[0].total[0]:calculate#0".to_string(), "timeout".to_string())]);
        assert_eq!(report.fields_changed, 0, "a timed-out script changes nothing");
        assert!(!doc.modified, "a timed-out script on open does not mark the document modified");
    }

    // === Digital signature: the Sign panel's backend, end to end ===
    //
    // The v3 Sign panel calls `sign_pdf` with a PKCS#12 file, a password, a
    // reason and an output path; the panel showed "PAdES-compliant digital
    // signature" for months over a control that drew a picture instead. These
    // two tests are what that claim rests on: a real certificate signs a real
    // document, the signed file is read back from disk, and the signature in
    // it verifies.
    //
    // The certificate is a throwaway self-signed RSA-2048 pair generated for
    // this repository, valid to 2126, and it signs nothing outside the test:
    //
    //   openssl req -x509 -newkey rsa:2048 -keyout k.pem -out c.pem \
    //     -days 36500 -nodes -subj "/CN=PDFluent Test Signer/O=PDFluent Test"
    //   openssl pkcs12 -export -inkey k.pem -in c.pem -out signer-test.p12 \
    //     -passout pass:pdfluent-test -name "PDFluent Test Signer" \
    //     -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1
    //
    // The three legacy algorithm flags keep this fixture readable by the SDK
    // before 1.7, whose `p12` crate did not read (and panicked on) OpenSSL 3's
    // AES-256-CBC/PBKDF2 default. 1.7 reads both; see the OpenSSL 3 test below.

    const TEST_P12: &[u8] = include_bytes!("../tests/fixtures/signer-test.p12");
    const TEST_P12_PASSWORD: &str = "pdfluent-test";

    /// A private copy of the test certificate, written whole.
    ///
    /// Three tests need this file and cargo runs them at once, so one shared
    /// path meant one thread's truncating write landing inside another's read:
    /// the reader got a prefix and the loader said `ASN1Error Eof`. Six runs in
    /// thirty failed that way, in two different tests, which is exactly the
    /// shape that reads as "the signing code is flaky" and is nothing of the
    /// kind.
    ///
    /// Unique per call, so no two tests share the file at all, and the process
    /// id is in the name because this machine runs more than one gate at a
    /// time. Written to a neighbour and renamed, so even a reader that guessed
    /// the name would see the whole file or no file.
    fn test_certificate_path() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = op_tmp(&format!("signer-test-{}-{}.p12", std::process::id(), n));
        let staging = path.with_extension("p12.part");
        std::fs::write(&staging, TEST_P12).expect("write test certificate");
        std::fs::rename(&staging, &path).expect("publish test certificate");
        path
    }

    #[test]
    fn op_sign_with_certificate_verifies_after_reopen() {
        let mut doc = sample_doc();
        let pages_before = doc.document_info().page_count;
        assert!(
            doc.verify_signatures().is_empty(),
            "the fixture must start out unsigned, or this test proves nothing"
        );

        let cert = test_certificate_path();
        let out = op_tmp("op_sign_two_pages.pdf");
        let _ = std::fs::remove_file(&out);

        doc.sign(
            cert.to_str().unwrap(),
            TEST_P12_PASSWORD,
            "I approve this document",
            out.to_str().unwrap(),
        )
        .expect("sign the document");

        // 1. The live document is the signed one: the panel re-checks straight
        //    after signing and must not show the pre-signature state.
        let live = doc.verify_signatures();
        assert_eq!(live.len(), 1, "signing must add exactly one signature");
        assert!(
            live[0].valid,
            "the signature just made does not verify: {}",
            live[0].status
        );

        // 2. So is the file the user keeps.
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen the signed file");
        let after = reopened.verify_signatures();
        assert_eq!(after.len(), 1, "the saved file must carry the signature");
        assert!(
            after[0].valid,
            "the signature in the saved file does not verify: {}",
            after[0].status
        );
        assert_eq!(
            after[0].signer.as_deref(),
            Some("PDFluent Test Signer"),
            "the panel shows this string as the signer"
        );
        assert_eq!(
            reopened.document_info().page_count,
            pages_before,
            "signing must not change the document it signs"
        );

        let _ = std::fs::remove_file(&out);
    }

    // #1139: a certificate exported with OpenSSL 3's defaults (PBES2, PBKDF2,
    // AES-256-CBC, HMAC-SHA256 MAC) was refused with "Failed to load PKCS#12
    // certificate". SDK 1.7's pdf-sign reads it. Same throwaway kind of pair as
    // above, exported without the legacy flags:
    //
    //   openssl pkcs12 -export -inkey k.pem -in c.pem -out signer-test-openssl3.p12 \
    //     -passout pass:pdfluent-test -name "PDFluent Test Signer"
    #[test]
    fn op_sign_with_an_openssl3_default_certificate_verifies() {
        const MODERN_P12: &[u8] = include_bytes!("../tests/fixtures/signer-test-openssl3.p12");
        let cert = op_tmp(&format!("signer-test-openssl3-{}.p12", std::process::id()));
        std::fs::write(&cert, MODERN_P12).expect("write certificate");
        let out = op_tmp("op_sign_openssl3.pdf");
        let _ = std::fs::remove_file(&out);
        let mut doc = sample_doc();
        doc.sign(cert.to_str().unwrap(), TEST_P12_PASSWORD, "OpenSSL 3 default export", out.to_str().unwrap())
            .expect("an OpenSSL 3 default PKCS#12 signs");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen the signed file");
        let after = reopened.verify_signatures();
        assert_eq!(after.len(), 1);
        assert!(after[0].valid, "the signature does not verify: {}", after[0].status);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(&cert);
    }

    // #1139, the export made fresh rather than read from a committed fixture:
    // whatever OpenSSL 3 defaults to today is what a user's certificate is. The
    // test runs the `openssl` command line (OpenSSL 3; `OPENSSL_BIN` points at
    // another binary, e.g. Homebrew's on a Mac whose /usr/bin/openssl is
    // LibreSSL). It fails rather than skips when that is missing: a skip would
    // read as a pass.
    fn openssl3(args: &[&str]) -> std::process::Output {
        let bin = std::env::var("OPENSSL_BIN").unwrap_or_else(|_| "openssl".to_string());
        let out = std::process::Command::new(&bin)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("this test needs the OpenSSL 3 command line ({bin}): {e}"));
        assert!(
            out.status.success(),
            "openssl {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    /// A self-signed pair exported as PKCS#12 with OpenSSL 3's defaults; checks
    /// that the export really is AES-256-CBC with a SHA-256 MAC.
    fn fresh_openssl3_p12(tag: &str, password: &str) -> std::path::PathBuf {
        fresh_openssl3_p12_with_mac(tag, password, "sha256")
    }

    /// As `fresh_openssl3_p12`, with the MAC digest named by `macalg`
    /// (`openssl pkcs12 -export -macalg`); checks the export really uses it.
    fn fresh_openssl3_p12_with_mac(tag: &str, password: &str, macalg: &str) -> std::path::PathBuf {
        let version = openssl3(&["version"]);
        let version = String::from_utf8_lossy(&version.stdout).to_string();
        assert!(version.starts_with("OpenSSL 3"), "needs OpenSSL 3, found: {version}");
        let dir = op_tmp(&format!("fresh-openssl3-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mk cert dir");
        let key = dir.join("k.pem");
        let crt = dir.join("c.pem");
        let p12 = dir.join("signer.p12");
        let (key_s, crt_s, p12_s) = (
            key.to_str().unwrap(),
            crt.to_str().unwrap(),
            p12.to_str().unwrap(),
        );
        openssl3(&[
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key_s, "-out", crt_s,
            "-days", "2", "-subj", "/CN=PDFluent Fresh Test Signer",
        ]);
        let pass_out = format!("pass:{password}");
        openssl3(&[
            "pkcs12", "-export", "-inkey", key_s, "-in", crt_s, "-out", p12_s, "-passout",
            &pass_out, "-name", "PDFluent Fresh Test Signer", "-macalg", macalg,
        ]);
        let info = openssl3(&["pkcs12", "-info", "-noout", "-in", p12_s, "-passin", &pass_out]);
        let info = format!(
            "{}{}",
            String::from_utf8_lossy(&info.stdout),
            String::from_utf8_lossy(&info.stderr)
        );
        assert!(info.contains(&format!("MAC: {macalg},")), "expected a {macalg} MAC: {info}");
        assert!(info.contains("AES-256-CBC"), "expected AES-256-CBC: {info}");
        p12
    }

    #[test]
    fn op_sign_with_a_fresh_openssl3_default_export_verifies() {
        let cert = fresh_openssl3_p12("sign", "fresh-pass");
        let out = op_tmp(&format!("op_sign_fresh_openssl3-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let mut doc = sample_doc();
        doc.sign(cert.to_str().unwrap(), "fresh-pass", "fresh OpenSSL 3 export", out.to_str().unwrap())
            .expect("a fresh OpenSSL 3 default PKCS#12 signs");
        let reopened = OpenDocument::open(out.to_str().unwrap()).expect("reopen the signed file");
        let after = reopened.verify_signatures();
        assert_eq!(after.len(), 1);
        assert!(after[0].valid, "the signature does not verify: {}", after[0].status);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_dir_all(cert.parent().unwrap());
    }

    #[test]
    fn op_sign_with_a_fresh_openssl3_export_and_the_wrong_password_fails_cleanly() {
        let cert = fresh_openssl3_p12("wrongpw", "fresh-pass");
        let out = op_tmp(&format!("op_sign_fresh_openssl3_wrong-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let mut doc = sample_doc();
        // A panic in the PKCS#12 parser (the SDK 1.1 failure on these files)
        // would abort the test here instead of returning an error.
        let err = doc
            .sign(cert.to_str().unwrap(), "not-the-password", "", out.to_str().unwrap())
            .expect_err("a wrong certificate password must fail");
        assert!(
            err.contains("PKCS#12"),
            "the message must name the certificate as the problem, got: {err}"
        );
        assert!(
            err.starts_with(SIGN_WRONG_PASSWORD),
            "a wrong password must still say wrong password, got: {err}"
        );
        assert!(!out.exists(), "a failed signature must not leave a file behind");
        let _ = std::fs::remove_dir_all(cert.parent().unwrap());
    }

    #[test]
    fn op_sign_with_the_wrong_password_fails_and_writes_nothing() {
        let mut doc = sample_doc();
        let cert = test_certificate_path();
        let out = op_tmp("op_sign_wrong_password.pdf");
        let _ = std::fs::remove_file(&out);

        let err = doc
            .sign(
                cert.to_str().unwrap(),
                "not-the-password",
                "",
                out.to_str().unwrap(),
            )
            .expect_err("a wrong certificate password must fail");
        assert!(
            err.contains("PKCS#12"),
            "the message must name the certificate as the problem, got: {err}"
        );
        assert!(
            err.starts_with(SIGN_WRONG_PASSWORD),
            "a wrong password must still say wrong password, got: {err}"
        );
        assert!(
            !out.exists(),
            "a failed signature must not leave a file the user could mistake for a signed one"
        );
        assert!(
            doc.verify_signatures().is_empty(),
            "a failed signature must leave the open document alone"
        );
    }

    // A certificate the engine cannot read for a reason other than the password
    // -- here a MAC over SHA-224, which `openssl pkcs12 -export -macalg sha224`
    // writes and pdf-sign does not implement -- used to reach the Sign panel as
    // "Failed to load PKCS#12 certificate: PKCS#12 load error: ...", which reads
    // as a damaged file or a wrong password. The engine knows the reason; the
    // message leads with it and does not suggest the password.
    #[test]
    fn op_sign_with_an_unsupported_pkcs12_mac_names_the_engine_reason() {
        let cert = fresh_openssl3_p12_with_mac("sha224mac", "fresh-pass", "sha224");
        let out = op_tmp(&format!("op_sign_unsupported_mac-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let mut doc = sample_doc();
        let err = doc
            .sign(cert.to_str().unwrap(), "fresh-pass", "", out.to_str().unwrap())
            .expect_err("a PKCS#12 with a SHA-224 MAC is not readable by the pinned engine");
        assert!(
            !err.contains("Failed to load PKCS#12 certificate"),
            "the generic message hides the engine's reason, got: {err}"
        );
        assert_eq!(
            err,
            format!("{SIGN_CERTIFICATE_UNUSABLE}: unsupported PKCS#12 MAC digest"),
            "the message must carry the engine's reason as it is"
        );
        assert!(
            !err.to_lowercase().contains("password"),
            "the right password was given; the message must not blame it, got: {err}"
        );
        assert!(!out.exists(), "a failed signature must not leave a file behind");
        assert!(doc.verify_signatures().is_empty());
        let _ = std::fs::remove_dir_all(cert.parent().unwrap());
    }

    // ── Form scripts run only with the user's permission ─────────────────────

    #[test]
    fn a_freshly_opened_document_has_its_scripts_blocked() {
        let doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec()).expect("open dynamic XFA");
        let status = doc.form_scripts_status();
        assert!(!status.allowed, "scripts are closed by default");
        assert_eq!(status.content_hash.len(), 64, "the choice is keyed by a SHA-256");
        assert!(!doc.scripts.is_open());
    }

    #[test]
    fn the_content_hash_follows_the_file_and_not_the_edits() {
        let a = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec()).expect("open");
        let b = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec()).expect("open");
        let other = OpenDocument::open_bytes(include_bytes!("../tests/fixtures/two_pages.pdf").to_vec()).expect("open");
        assert_eq!(a.form_scripts_status().content_hash, b.form_scripts_status().content_hash);
        assert_ne!(a.form_scripts_status().content_hash, other.form_scripts_status().content_hash);
    }

    #[test]
    fn an_xfa_commit_without_permission_writes_the_value_and_runs_no_script() {
        let mut doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec()).expect("open dynamic XFA");
        let model = doc.xfa_form_model().expect("model");
        let target = model
            .fields
            .iter()
            .find(|f| f.field_type == "text" && !f.read_only && !f.bind_none)
            .expect("a fillable text field");
        let result = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: target.name.clone(),
                value: "consent".to_string(),
            })
            .expect("commit");
        assert!(!result.interactive, "no script loop without permission");
        assert_eq!(result.scripts_executed, 0);
        assert!(result.presence_changes.is_empty());
        assert!(doc.modified, "the typed value itself is kept");
    }

    #[test]
    fn permission_belongs_to_the_document_and_survives_undo_and_redo() {
        let mut doc = OpenDocument::open_bytes(include_bytes!("../tests/fixtures/two_pages.pdf").to_vec()).expect("open");
        doc.set_scripts_allowed(true).expect("grant");
        assert!(doc.form_scripts_status().allowed);
        doc.edit("some edit", |d| {
            d.mark_mutated();
            Ok(())
        })
        .expect("edit");
        assert!(doc.undo().expect("undo"));
        assert!(doc.form_scripts_status().allowed, "undo does not take a permission back");
        assert!(doc.redo().expect("redo"));
        doc.set_scripts_allowed(false).expect("withdraw");
        assert!(!doc.form_scripts_status().allowed);
        assert!(doc.undo().expect("undo"));
        assert!(!doc.form_scripts_status().allowed, "undo does not give a permission either");
    }

    #[test]
    fn print_and_save_leave_the_document_alone_without_permission() {
        let mut doc = OpenDocument::open_bytes(DYNAMIC_XFA_PDF.to_vec()).expect("open dynamic XFA");
        let before = doc.xfa_form_model().expect("model");
        let _ = doc.print_copy().expect("print copy");
        let mut out = std::env::temp_dir();
        out.push("pdfluent_script_consent_save.pdf");
        let out_str = out.to_string_lossy().to_string();
        doc.save_to(&out_str).expect("save");
        let after = doc.xfa_form_model().expect("model after");
        let values = |m: &XfaFormModelDto| m.fields.iter().map(|f| (f.name.clone(), f.value.clone())).collect::<Vec<_>>();
        assert_eq!(values(&before), values(&after), "print and save run no script");
        assert!(!doc.form_scripts_status().allowed);
        let _ = std::fs::remove_file(&out_str);
    }

    /// Every call that hands a script to an interpreter sits behind the guard.
    /// A new entry point added without one fails here, in the same change.
    #[test]
    fn script_entry_points_sit_behind_the_guard() {
        const ENTRY_POINTS: &[&str] = &[".commit_value(", ".open_interactive(", "calculate::recalculate(", ".run_script("];
        let src = include_str!("pdf_engine.rs");
        let body = &src[..src.find("\nmod tests {").expect("tests module")];
        let lines: Vec<&str> = body.lines().collect();
        let mut offenders = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") || !ENTRY_POINTS.iter().any(|e| t.contains(e)) {
                continue;
            }
            let from = i.saturating_sub(40);
            // rustfmt may split `self\n.scripts\n.check(`: compare without space.
            let above: String = lines[from..i].concat().split_whitespace().collect();
            if !above.contains("self.scripts.check(") {
                offenders.push(format!("line {}: {}", i + 1, t));
            }
        }
        assert!(offenders.is_empty(), "script entry points without a guard check in the 40 lines above: {offenders:?}");
    }

    // The scripted order form: `total` has a JavaScript calculate script. With
    // the commit loop in the build, the typed value lands either way; the
    // calculation waits for the user, then runs once and shows.
    #[cfg(feature = "xfa-interactive")]
    #[test]
    fn xfa_scripts_wait_for_permission_then_calculate_once() {
        let mut doc = OpenDocument::open_bytes(XFA_CALC_PDF.to_vec()).expect("open calc form");
        let at_open = xfa_value(&doc.xfa_form_model().expect("model"), XFA_TOTAL);
        assert!(!doc.form_scripts_status().allowed);
        assert!(doc.form_scripts_status().total > 0, "the form carries scripts");

        let typed = doc
            .commit_xfa_field_value(&XfaWriteRequest::Text {
                name: XFA_QUANTITY.to_string(),
                value: "4".to_string(),
            })
            .expect("commit without permission");
        assert!(!typed.interactive && typed.scripts_executed == 0, "no script ran");
        assert_eq!(xfa_value(&typed.model, XFA_QUANTITY), "4", "the value landed");
        assert_eq!(xfa_value(&typed.model, XFA_TOTAL), at_open, "nothing was calculated");
        assert_eq!(
            xfa_value(&doc.xfa_form_model().expect("model"), XFA_TOTAL),
            at_open,
            "not on a later read either"
        );

        let ran = doc
            .edit("run-form-scripts", |d| d.set_scripts_allowed(true))
            .expect("allow scripts");
        assert!(ran.ran);
        assert!(ran.fields_changed >= 1, "the calculation changed a field");
        assert_eq!(xfa_value(&doc.xfa_form_model().expect("model"), XFA_TOTAL), "20", "total = 4 x 5");
    }
}
