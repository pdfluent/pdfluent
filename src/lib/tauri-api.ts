// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
import { invokeCommand as invoke, invokeQuietly } from "./commandBridge";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export interface PageInfo {
  index: number;
  width_pt: number;
  height_pt: number;
  /** Visible box [x0, y0, x1, y1] the renderer draws (S14). */
  view_box?: [number, number, number, number];
  /** Clockwise /Rotate: 0, 90, 180 or 270 (S14). */
  rotation?: number;
}

export interface DocumentInfo {
  page_count: number;
  pages: PageInfo[];
  title: string | null;
  author: string | null;
  form_type: string;
  xfa_detected?: boolean;
  xfa_rendering_supported?: boolean;
  xfa_notice?: string | null;
  active_content?: ActiveContentInfo | null;
}

export interface ActiveContentInfo {
  has_active_content: boolean;
  has_javascript: boolean;
  has_open_action: boolean;
  has_additional_actions: boolean;
  has_launch_actions: boolean;
  has_submit_form: boolean;
  has_uri_actions: boolean;
  has_xfa: boolean;
  flags: string[];
}

export interface RenderedPage {
  index: number;
  width: number;
  height: number;
  data_base64: string;
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/** Open a PDF file and return its document info. */
export async function openPdf(path: string): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("open_pdf", { path });
}

/** Close the currently open PDF. */
export async function closePdf(): Promise<void> {
  return invoke<void>("close_pdf");
}

/** Get metadata and page list for the currently open PDF. */
export async function getDocumentInfo(): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("get_document_info");
}

/** Render a single page at the given scale (default determined by backend). */
export async function renderPage(
  pageIndex: number,
  scale?: number,
): Promise<RenderedPage> {
  return invoke<RenderedPage>("render_page", {
    pageIndex,
    scale: scale ?? null,
  });
}

/** Render a small thumbnail for a page. */
export async function renderThumbnail(
  pageIndex: number,
): Promise<RenderedPage> {
  return invoke<RenderedPage>("render_thumbnail", { pageIndex });
}

/** Extract the text content of a single page. */
export async function extractPageText(pageIndex: number): Promise<string> {
  return invoke<string>("extract_page_text", { pageIndex });
}

/** Search for a query string across the document; returns matching page indices. */
export async function searchText(query: string): Promise<number[]> {
  return invoke<number[]>("search_text", { query });
}

/** Save the (possibly modified) PDF to the given path. */
export async function savePdf(path: string): Promise<void> {
  return invoke<void>("save_pdf", { path });
}

/** Check whether the document has unsaved modifications. */
export async function hasUnsavedChanges(): Promise<boolean> {
  return invoke<boolean>("has_unsaved_changes");
}

/** Get the file-system path of the currently open PDF, or null if none is open. */
export async function getCurrentPath(): Promise<string | null> {
  return invoke<string | null>("get_current_path");
}

/**
 * Open the current PDF in the system default viewer for printing.
 * Saves a temporary copy first to reflect any in-memory edits.
 */
export async function printDocument(): Promise<void> {
  return invoke<void>("print_document");
}

// ---------------------------------------------------------------------------
// Form fields
// ---------------------------------------------------------------------------

export interface FormFieldInfo {
  name: string;
  field_type: string;
  value: string;
  read_only: boolean;
  required: boolean;
  options: { export: string; display: string }[];
  page_index: number | null;
  rect: [number, number, number, number] | null;
}

export async function getFormFields(): Promise<FormFieldInfo[]> {
  return invoke<FormFieldInfo[]>("get_form_fields");
}

export async function setFormFieldValue(
  name: string,
  value: string,
): Promise<void> {
  return invoke<void>("set_form_field_value", { request: { name, value } });
}

// ---------------------------------------------------------------------------
// First-class AcroForm model (mirrors pdf_engine::FormFieldModelDto / the SDK
// `build_form_model` contract). Wire shape is protected by the
// formModelWireContract drift-guard — keep these in sync with the Rust DTO.
// ---------------------------------------------------------------------------

export interface FormFieldOptionDto {
  export: string;
  display: string;
}

export type FormFieldKindDto =
  | { type: "text"; multiline: boolean; comb: boolean; password: boolean }
  | { type: "checkbox"; onState: string; checked: boolean }
  | { type: "radioGroup"; options: string[] }
  | { type: "comboBox"; editable: boolean; options: FormFieldOptionDto[] }
  | { type: "listBox"; multiSelect: boolean; options: FormFieldOptionDto[] }
  | { type: "pushButton" }
  | { type: "signature" };

export interface WidgetModelDto {
  pageIndex: number | null;
  /** [x0, y0, x1, y1] in PDF user space (origin bottom-left). */
  rect: [number, number, number, number];
  onState: string | null;
  appearanceState: string | null;
}

export interface DaInfoDto {
  fontName: string | null;
  /** Font size in points; 0 means auto-size. */
  fontSize: number;
  color: number[];
}

export interface FormFieldModelDto {
  name: string;
  kind: FormFieldKindDto;
  value: string | null;
  /** Array of selected export values; only set for multi-select list boxes. */
  selectedValues: string[] | null;
  defaultValue: string | null;
  tooltip: string | null;
  readOnly: boolean;
  required: boolean;
  maxLen: number | null;
  /** 0 = left, 1 = centered, 2 = right. */
  quadding: number;
  da: DaInfoDto;
  widgets: WidgetModelDto[];
}

/** Typed write request matching pdf_engine::FormWriteRequest (serde tag "kind"). */
export type FormWriteRequest =
  | { kind: "text"; name: string; value: string }
  | { kind: "checkbox"; name: string; checked: boolean }
  | { kind: "radio"; name: string; export: string }
  | { kind: "choice"; name: string; value: string }
  | { kind: "multiChoice"; name: string; values: string[] };

export async function getFormModel(): Promise<FormFieldModelDto[]> {
  return invoke<FormFieldModelDto[]>("get_form_model");
}

/** A /Link annotation carrying a /URI action (mirrors pdf_engine::LinkAnnotationDto). */
export interface LinkAnnotationDto {
  pageIndex: number;
  /** [x0, y0, x1, y1] in PDF user space (origin bottom-left). */
  rect: [number, number, number, number];
  uri: string;
}

export async function getLinkAnnotations(): Promise<LinkAnnotationDto[]> {
  return invoke<LinkAnnotationDto[]>("get_link_annotations");
}

/** What a document's scripts are and whether they may run (mirrors script_consent.rs). */
export interface FormScriptsStatus {
  /** XFA JavaScript scripts. */
  javascript: number;
  /** XFA FormCalc scripts (also XFA scripts with no declared language). */
  formcalc: number;
  /** AcroForm calculate / format / validate / keystroke JavaScript actions. */
  acroform: number;
  total: number;
  /** Whether scripts may run for this document now. Closed until the user allows them. */
  allowed: boolean;
  /** SHA-256 of the file as opened: the key a choice is remembered under. */
  contentHash: string;
}

/** What running a document's scripts did (mirrors script_consent::FormScriptsRunReport). */
export interface FormScriptsRunReport {
  ran: boolean;
  fieldsChanged: number;
  /** Calculations or scripts that failed. Empty when everything ran. `name` is the field, or the XFA script id. */
  failed: { name: string; message: string }[];
}

export interface FormScriptsOutcome {
  status: FormScriptsStatus;
  report: FormScriptsRunReport;
}

/** The organisation's "Form scripts" choice from the OS-managed location, or null. */
export async function getFormScriptsPolicy(): Promise<"ask" | "always" | "never" | null> {
  return invoke<"ask" | "always" | "never" | null>("get_form_scripts_policy");
}

/** The scripts the open document carries. Reads the document, runs nothing. */
export async function getFormScripts(): Promise<FormScriptsStatus> {
  return invoke<FormScriptsStatus>("get_form_scripts");
}

/**
 * Give or take back the permission to run the document's scripts. On a grant
 * the form's initial scripts run once; the effect is one undo step.
 */
export async function setFormScriptsAllowed(allowed: boolean): Promise<FormScriptsOutcome> {
  return invoke<FormScriptsOutcome>("set_form_scripts_allowed", { allowed });
}

/** Flatten the AcroForm (J-58): values become page content, fields are removed. */
export async function flattenForm(): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("flatten_form");
}

/** What the calculations after a field change did (mirrors pdf_engine::FormCalcReport). */
export interface FormCalcReport {
  /** Fields the calculations set, with their new value. */
  updated: { name: string; value: string }[];
  /** Calculations that failed. `name` is empty when the form as a whole could not be recalculated. */
  failed: { name: string; message: string }[];
}

/**
 * Apply a typed value through the SDK writeback chain (/V + /AS + /AP), then
 * run the form's calculations (`/AA /C` in `/CO` order). The report names the
 * calculated fields so the overlay can show them.
 */
export async function setFormValue(request: FormWriteRequest): Promise<FormCalcReport | undefined> {
  return invoke<FormCalcReport | undefined>("set_form_value", { request });
}

// ---------------------------------------------------------------------------
// XFA form model (Phase 1 fill). Distinct from the AcroForm model above: XFA
// rects are in page space with a TOP-LEFT origin (y grows downward), so the
// XFA overlay maps them WITHOUT the y-flip the AcroForm overlay applies.
// Mirrors pdf_engine::Xfa*Dto (serde camelCase). Keep in sync with the Rust DTOs.
// ---------------------------------------------------------------------------

export type XfaFieldType =
  | "text"
  | "checkbox"
  | "radioGroup"
  | "button"
  | "dropdown"
  | "signature"
  | "dateTime"
  | "numeric"
  | "password"
  | "image"
  | "barcode";

/** Rectangle in XFA page space: points, top-left origin (y grows downward). */
export interface XfaRectDto {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface XfaFieldOptionDto {
  display: string;
  save: string;
}

/** One layouted widget occurrence of an XFA field. */
export interface XfaWidgetDto {
  /** 0-based page index in the XFA layout. */
  page: number;
  rect: XfaRectDto;
  /** For radio groups: the on-value this member widget asserts. */
  onValue: string | null;
}

/** One logical XFA form field. */
export interface XfaFieldDto {
  name: string;
  somPath: string;
  fieldType: XfaFieldType;
  value: string;
  readOnly: boolean;
  required: boolean;
  multiline: boolean;
  hidden: boolean;
  options: XfaFieldOptionDto[];
  onValue: string | null;
  offValue: string | null;
  /** First layout page (0-based); null when not in the current layout. */
  page: number | null;
  rect: XfaRectDto | null;
  widgets: XfaWidgetDto[];
  boundToData: boolean;
  bindNone: boolean;
}

export interface XfaFormModelDto {
  /** XFA layout page count. May exceed the rendered page count when the layout
   *  over-produces empty `occur` instance pages (flatten suppresses those), so
   *  the overlay bounds placement by the document's rendered page count. */
  pageCount: number;
  fields: XfaFieldDto[];
  /** Scripts the form was due to run that this build cannot (FormCalc, or no
   *  declared language), from the engine's script report for this call. The
   *  sandboxed runtime runs JavaScript only. */
  unsupportedScripts: number;
  /** Scripts that threw, timed out or were refused (engine script report). */
  scriptErrors: XfaScriptErrorDto[];
}

export interface XfaScriptErrorDto {
  /** `<field>:<activity>#<n>`. */
  scriptId: string;
  kind: 'threw' | 'timeout' | 'refused';
}

/** Typed XFA write request (mirrors pdf_engine::XfaWriteRequest, tag "kind"). */
export type XfaWriteRequest =
  | { kind: "text"; name: string; value: string }
  | { kind: "checkbox"; name: string; checked: boolean }
  | { kind: "radio"; name: string; export: string };

/** Enumerate the XFA form model (layout page count + fields). */
export async function xfaFormModel(): Promise<XfaFormModelDto> {
  return invoke<XfaFormModelDto>("xfa_form_model");
}

/** Set one XFA field value (persists into the datasets packet on save). */
export async function setXfaFieldValue(request: XfaWriteRequest): Promise<void> {
  return invoke<void>("set_xfa_field_value", { request });
}

/** One field/subform whose presence changed during a Phase 2 interactive commit. */
export interface XfaPresenceChangeDto {
  name: string;
  /** Presence before the commit: visible|hidden|invisible|inactive. */
  before: string;
  /** Presence after re-layout. */
  after: string;
}

/** Result of a Phase 2 interactive commit (commit_xfa_field_value). */
export interface XfaCommitResultDto {
  rawValue: string;
  persistedToDatasets: boolean;
  /** True when the SDK commit loop ran change/click+calculate scripts (Phase 2);
   *  false in the Phase 1 fallback (xfa-interactive feature off). */
  interactive: boolean;
  scriptsExecuted: number;
  pageCountBefore: number;
  pageCountAfter: number;
  presenceChanges: XfaPresenceChangeDto[];
  /** Refreshed field model after the commit (revealed/hidden fields, geometry). */
  model: XfaFormModelDto;
}

/**
 * Phase 2 interactive XFA commit: routes through the SDK commit loop
 * (change/click + calculate scripts → re-layout → presence changes) when the
 * backend `xfa-interactive` feature is compiled, else falls back to the Phase 1
 * value write. Returns the outcome plus the refreshed model.
 */
export async function commitXfaFieldValue(
  request: XfaWriteRequest,
): Promise<XfaCommitResultDto> {
  return invoke<XfaCommitResultDto>("commit_xfa_field_value", { request });
}

// ---------------------------------------------------------------------------
// PDF manipulation
// ---------------------------------------------------------------------------

export async function mergePdfs(
  paths: string[],
  outputPath: string,
): Promise<void> {
  return invoke<void>("merge_pdfs", { paths, outputPath });
}

export async function splitPdf(
  ranges: string[],
  outputDir: string,
): Promise<string[]> {
  return invoke<string[]>("split_pdf", { ranges, outputDir });
}

export async function rotatePages(
  pageIndices: number[],
  rotation: number,
): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("rotate_pages", { pageIndices, rotation });
}

export async function deletePages(
  pageIndices: number[],
): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("delete_pages", { pageIndices });
}

export async function reorderPages(
  newOrder: number[],
): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("reorder_pages", { newOrder });
}

export interface CompressResult {
  objects_before: number;
  objects_after: number;
  streams_compressed: number;
  duplicates_merged: number;
  unused_removed: number;
  bytes_before: number;
  bytes_after: number;
}

/** Writes a compressed copy; the open document only changes when `replaceOpen` is true. */
export async function compressPdf(
  outputPath: string,
  replaceOpen = false,
): Promise<CompressResult> {
  return invoke<CompressResult>("compress_pdf", { outputPath, replaceOpen });
}

export async function addWatermark(
  text: string,
  opacity: number,
): Promise<DocumentInfo> {
  return invoke<DocumentInfo>("add_watermark", { text, opacity });
}

// ---------------------------------------------------------------------------
// Annotations
// ---------------------------------------------------------------------------

export async function addHighlightAnnotation(
  pageIndex: number,
  rects: [number, number, number, number][],
  color: [number, number, number],
): Promise<void> {
  return invoke<void>("add_highlight_annotation", { pageIndex, rects, color });
}

export async function addUnderlineAnnotation(
  pageIndex: number,
  rects: [number, number, number, number][],
  color: [number, number, number],
): Promise<void> {
  return invoke<void>("add_underline_annotation", { pageIndex, rects, color });
}

export async function addCommentAnnotation(
  pageIndex: number,
  x: number,
  y: number,
  text: string,
): Promise<void> {
  return invoke<void>("add_comment_annotation", { pageIndex, x, y, text });
}

export async function addShapeAnnotation(
  pageIndex: number,
  rect: [number, number, number, number],
  shapeType: string,
  color: [number, number, number],
  strokeWidth?: number,
): Promise<void> {
  return invoke<void>("add_shape_annotation", {
    pageIndex,
    rect,
    shapeType,
    color,
    strokeWidth,
  });
}

export async function addInkAnnotation(
  pageIndex: number,
  paths: [number, number][][],
  color: [number, number, number],
  width: number,
): Promise<void> {
  return invoke<void>("add_ink_annotation", {
    pageIndex,
    paths,
    color,
    width,
  });
}

// ---------------------------------------------------------------------------
// Digital signatures
// ---------------------------------------------------------------------------

export interface SignatureVerifyResult {
  field_name: string;
  signer: string | null;
  timestamp: string | null;
  status: string;
  valid: boolean;
  /**
   * True for a Reader-enablement (`/Perms /UR3`) signature: it grants features
   * rather than attesting to the content, and editing the document destroys it.
   * False for an author signature, which #400 refuses to edit over.
   */
  usage_rights: boolean;
}

export async function signPdf(
  certPath: string,
  password: string,
  reason: string,
  outputPath: string,
): Promise<void> {
  return invoke<void>("sign_pdf", { certPath, password, reason, outputPath });
}

export async function verifySignatures(): Promise<SignatureVerifyResult[]> {
  return invoke<SignatureVerifyResult[]>("verify_signatures");
}

// ---------------------------------------------------------------------------
// PDF/A compliance
// ---------------------------------------------------------------------------

export interface PdfAIssue {
  rule: string;
  severity: string;
  message: string;
  location: string | null;
}

export interface PdfAValidationResult {
  compliant: boolean;
  conformance_level: string | null;
  error_count: number;
  warning_count: number;
  issues: PdfAIssue[];
}

export async function validatePdfa(): Promise<PdfAValidationResult> {
  return invoke<PdfAValidationResult>("validate_pdfa");
}

/**
 * What the SDK's PDF/A pipeline repaired on the way through.
 *
 * A flattened view of `pdf_manip::pdfa::PdfAConvertReport` and its sub-reports.
 * It says what was *attempted*, not whether the result conforms — that is what
 * `validation` on {@link PdfAConvertResult} is for.
 */
export interface PdfAConvertReport {
  page_count: number;
  text_streams_repositioned: number;
  output_intent_added: boolean;
  page_tree_repaired: boolean;
  fonts_inspected: number;
  fonts_non_embedded: number;
  fonts_embedded: number;
  /** `"name: reason"` per font that could not be embedded. */
  fonts_failed: string[];
  encryption_removed: boolean;
  js_actions_removed: number;
  embedded_files_removed: number;
  file_attachment_annotations_removed: number;
  long_string_fixes: number;
  programs_subsetted: number;
  subset_bytes_saved: number;
  warnings: string[];
}

export interface PdfAConvertResult {
  validation: PdfAValidationResult;
  report: PdfAConvertReport;
  output_path: string;
  input_bytes: number;
  output_bytes: number;
  size_ratio: number;
  elapsed_ms: number;
}

export async function convertToPdfa(
  level: string,
  outputPath: string,
): Promise<PdfAConvertResult> {
  return invoke<PdfAConvertResult>("convert_to_pdfa", {
    level,
    outputPath,
  });
}

// ---------------------------------------------------------------------------
// Encryption
// ---------------------------------------------------------------------------

export async function encryptPdf(
  userPassword: string,
  ownerPassword: string,
  outputPath: string,
): Promise<void> {
  return invoke<void>("encrypt_pdf", { userPassword, ownerPassword, outputPath });
}

/** Omit the password when the document was opened with the owner password. */
export async function decryptPdf(password?: string): Promise<void> {
  return invoke<void>("decrypt_pdf", { password });
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

export interface RedactReport {
  areas_redacted: number;
  operations_removed: number;
  pages_affected: number;
  metadata_cleaned: boolean;
}

export interface SearchRedactReport {
  matches_found: number;
  areas_redacted: number;
  operations_removed: number;
  pages_affected: number;
  metadata_cleaned: boolean;
}

/** Permanently redact rectangular areas on a page. */
export async function redactText(
  pageIndex: number,
  rects: [number, number, number, number][],
): Promise<RedactReport> {
  return invoke<RedactReport>("redact_text", { pageIndex, rects });
}

/** Search for text and redact all occurrences across the document. */
export async function redactSearch(
  query: string,
): Promise<SearchRedactReport> {
  return invoke<SearchRedactReport>("redact_search", { query });
}

export interface PiiCandidate {
  kind:
    | "iban"
    | "credit_card"
    | "national_id"
    | "date_of_birth"
    | "email"
    | "phone"
    | "bank_account"
    | "person"
    | "address";
  text: string;
  /** 0-based pages the text appears on. */
  pages: number[];
  occurrences: number;
  detail: string | null;
  source: "pattern" | "model" | "both";
  /** The model's score in percent; 100 for a validated pattern. */
  score_pct: number;
  validated: boolean;
  /** Ticked when the list opens. Ticking is not redacting. */
  preselected: boolean;
}

export interface PiiScan {
  candidates: PiiCandidate[];
  model: { state: "not_requested" } | { state: "used" } | { state: "failed"; code: string };
}

export interface PiiComponentStatus {
  /** The evaluation gate passed and the manifest is pinned. */
  offered: boolean;
  published: boolean;
  model_in_build: boolean;
  download_in_build: boolean;
  platform_supported: boolean;
  installed: boolean;
  host: string;
  consent_text_version: number;
  total_size: number;
  files: Array<{ path: string; size: number }>;
  notices: Array<{ name: string; version: string; license: string; source: string }>;
  model: { name: string; license: string; source: string };
  /** Languages the evaluation gate passed for. */
  languages: string[];
}

export interface PiiRedactReport {
  texts_redacted: number;
  matches_found: number;
  operations_removed: number;
  pages_affected: number;
}

/**
 * Personal data proposed for review (read-only): checksum and context rules
 * always, the model too when `useModel` is set and the component is installed.
 */
export async function detectPii(useModel = false): Promise<PiiScan> {
  return invoke<PiiScan>("detect_pii", { useModel });
}

/** The personal-data model component: what it is, what it costs, whether it is installed. */
export async function piiComponentStatus(): Promise<PiiComponentStatus> {
  return invoke<PiiComponentStatus>("pii_component_status");
}

/** Install the model after the user confirmed the dialog for `consentTextVersion`. */
export async function installPiiComponent(consentTextVersion: number): Promise<void> {
  return invoke<void>("install_pii_component", { consentTextVersion, consented: true });
}

export async function removePiiComponent(): Promise<PiiComponentStatus> {
  return invoke<PiiComponentStatus>("remove_pii_component");
}

/** Redact the reviewed items; all or nothing, one undo step. */
export async function redactPii(texts: string[]): Promise<PiiRedactReport> {
  return invoke<PiiRedactReport>("redact_pii", { texts });
}

// ---------------------------------------------------------------------------
// OCR
// ---------------------------------------------------------------------------

/**
 * OCR a single page (stub — requires system OCR engine).
 * Returns an error string indicating OCR is not yet available.
 */
export async function ocrPage(pageIndex: number): Promise<string> {
  return invoke<string>("ocr_page", { pageIndex });
}

// ---------------------------------------------------------------------------
// Image extraction
// ---------------------------------------------------------------------------

export interface ExtractedImageInfo {
  page: number;
  width: number;
  height: number;
  color_space: string;
  path: string;
}

/** Extract all images from the PDF and save them to the output directory. */
export async function extractImages(
  outputDir: string,
): Promise<ExtractedImageInfo[]> {
  return invoke<ExtractedImageInfo[]>("extract_images", { outputDir });
}

// ---------------------------------------------------------------------------
// Page export as image
// ---------------------------------------------------------------------------

/** Export a single page as an image file (PNG or JPEG). */
export async function exportPageAsImage(
  pageIndex: number,
  format: string,
  outputPath: string,
): Promise<void> {
  return invoke<void>("export_page_as_image", {
    pageIndex,
    format,
    outputPath,
  });
}

// ---------------------------------------------------------------------------
// PDF to DOCX conversion
// ---------------------------------------------------------------------------

/** Convert the current PDF to DOCX format and save to the output path. */
export async function convertToDocx(outputPath: string): Promise<void> {
  return invoke<void>("convert_to_docx", { outputPath });
}

// ---------------------------------------------------------------------------
// E-invoicing
// ---------------------------------------------------------------------------

export interface InvoiceLineItem {
  id: string;
  description: string;
  quantity: number;
  unit_code: string;
  unit_price: number;
  line_total: number;
  tax_rate: number;
  tax_category: string;
}

export interface InvoiceParty {
  name: string;
  street: string | null;
  city: string | null;
  postal_code: string | null;
  country_code: string;
  tax_id: string | null;
  registration_id: string | null;
  email: string | null;
}

export interface InvoiceData {
  profile: string;
  invoice_number: string;
  type_code: string;
  issue_date: string;
  seller_name: string;
  buyer_name: string;
  currency: string;
  tax_basis_total: number;
  tax_total: number;
  grand_total: number;
  due_payable: number;
  line_items: InvoiceLineItem[];
  seller: InvoiceParty;
  buyer: InvoiceParty;
  payment_terms: string | null;
  buyer_reference: string | null;
}

/** Extract ZUGFeRD/Factur-X invoice data from the document, if present. */
export async function extractInvoiceData(): Promise<InvoiceData | null> {
  return invoke<InvoiceData | null>("extract_invoice_data");
}

export interface InvoiceValidationIssue {
  rule: string;
  severity: string;
  message: string;
}

export interface InvoiceValidationResult {
  valid: boolean;
  profile: string;
  error_count: number;
  warning_count: number;
  issues: InvoiceValidationIssue[];
}

/** Validate the embedded ZUGFeRD/Factur-X invoice XML against EN 16931 rules. */
export async function validateInvoice(): Promise<InvoiceValidationResult | null> {
  return invoke<InvoiceValidationResult | null>("validate_invoice");
}

// ---------------------------------------------------------------------------
// Legacy stubs (kept for frontend compatibility, will be removed)
// ---------------------------------------------------------------------------

export type StorageProviderKind =
  | "local"
  | "s3"
  | "azblob"
  | "gcs"
  | "onedrive"
  | "managed_s3";

export interface StorageProfilePayload {
  id: string;
  name: string;
  kind: StorageProviderKind;
  root?: string;
  endpoint?: string;
  region?: string;
  bucket?: string;
  container?: string;
  access_key_id?: string;
  secret_access_key?: string;
  account_name?: string;
  account_key?: string;
  service_account_json?: string;
}

export interface StorageValidationResult {
  ok: boolean;
  provider: string;
  message: string;
}

export interface PaddleOcrRequestPayload {
  image_base64: string;
  language: string;
  include_structure: boolean;
  preprocess_mode: "off" | "auto" | "manual";
  preprocess_steps?: Array<"deskew" | "denoise" | "contrast">;
  auto_confidence_threshold?: number;
}

export interface PaddleOcrWord {
  text: string;
  confidence: number;
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface PaddleOcrStructureBlock {
  kind: string;
  text: string;
  confidence: number;
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface PaddleOcrResponse {
  engine: string;
  language: string;
  words: PaddleOcrWord[];
  text: string;
  structure_blocks: PaddleOcrStructureBlock[];
  average_confidence: number;
  preprocessing_applied: boolean;
  preprocessing_mode: "off" | "auto" | "manual";
  preprocessing_steps: Array<"deskew" | "denoise" | "contrast">;
  preprocessing_reason: string;
  quality_metrics: {
    contrast_stddev: number;
    sharpness_laplacian_var: number;
    skew_degrees: number;
  };
}

/**
 * Retired with the Python OCR bridge. Kept as a type so the retired V1 shell
 * (src/legacy, fenced out of every bundle) still compiles.
 */
export interface OcrRuntimeStatus {
  available: boolean;
  python_path: string | null;
  python_source: string | null;
  bridge_path: string;
  bridge_available: boolean;
  missing_packages: string[];
  diagnostics: string[];
  remediation: string;
  package_versions: Record<string, string>;
}

// ---------------------------------------------------------------------------
// OCR — the Tesseract component bundled in the app and the text-layer run
// (src-tauri/src/ocr_component.rs, src-tauri/src/ocr.rs)
// ---------------------------------------------------------------------------

export interface OcrNotice {
  name: string;
  version: string;
  license: string;
  source: string;
  file: string;
}

export interface OcrLanguageStatus {
  code: string;
  name: string;
  size: number;
  installed: boolean;
}

export interface OcrComponentStatus {
  /** The build carries pinned hashes for the component, so the bundle can be checked. */
  published: boolean;
  platform_supported: boolean;
  platform: string;
  /** The OCR component that ships inside the app is complete and OCR can run. */
  installed: boolean;
  /** Why the bundle cannot be used, when it cannot (names the file). */
  problem: string | null;
  component: string;
  version: string;
  component_size: number;
  files: Array<{ path: string; size: number }>;
  notices: OcrNotice[];
  languages: OcrLanguageStatus[];
  development_override: boolean;
}

export interface OcrPageSummary {
  page: number;
  recognised: boolean;
  words: number;
  confidence: number;
}

export interface OcrTextLayerReport {
  pages_considered: number;
  pages_recognised: number;
  pages_with_text_already: number;
  words: number;
  language: string;
  pages: OcrPageSummary[];
}

/**
 * The OCR status is a background probe (it runs when the viewer mounts), so a
 * failure is not an error toast: the caller logs it and the OCR UI shows
 * "not available in this build". A missing bundle is not even a rejection --
 * the backend answers with `installed: false` and the paths it tried in
 * `problem`.
 */
export async function getOcrComponentStatus(): Promise<OcrComponentStatus> {
  return invokeQuietly<OcrComponentStatus>("ocr_component_status");
}

/** Recognise scanned pages and write the invisible text layer into the open document. */
export async function runOcr(
  languages: string[],
  pageIndices?: number[],
): Promise<OcrTextLayerReport> {
  return invoke<OcrTextLayerReport>("run_ocr", { languages, pageIndices: pageIndices ?? null });
}

export async function validateStorageProfile(
  _profile: StorageProfilePayload,
): Promise<StorageValidationResult> {
  throw new Error("Storage validation not yet implemented in XFA SDK backend");
}

/**
 * Retired: the Python bridge behind `get_ocr_status` / `run_paddle_ocr` is
 * gone (J-60). OCR is `runOcr` above. These two remain only so the retired V1
 * shell compiles; they do not reach the backend and say so.
 */
export async function getOcrStatus(): Promise<OcrRuntimeStatus> {
  throw new Error(RETIRED_OCR_BRIDGE);
}

export async function runPaddleOcr(
  _payload: PaddleOcrRequestPayload,
): Promise<PaddleOcrResponse> {
  throw new Error(RETIRED_OCR_BRIDGE);
}

const RETIRED_OCR_BRIDGE =
  "The Python OCR bridge was removed. Use Convert, Run OCR, which writes a searchable text layer.";

// ---------------------------------------------------------------------------
// TextSpanInfo — SDK canonical wire DTO
// ---------------------------------------------------------------------------

/**
 * Vertical font metrics from the embedded font (/1000 em units).
 * Mirrors `pdf_engine::text::FontMetrics`.
 */
export interface FontMetricsInfo {
  ascent: number;
  descent: number;
  /** Omitted when not present in the font. */
  capHeight?: number;
  /** Omitted when not present in the font. */
  xHeight?: number;
}

/**
 * Raw serde JSON of the SDK's `pdf_engine::TextSpanInfo` as returned by
 * `get_page_text_spans`.
 *
 * All field names and optionality mirror the Rust serde representation exactly.
 * Note: `font_size` uses snake_case (no serde rename); all other metadata keys
 * are camelCase via `#[serde(rename = ...)]`.
 *
 * Do NOT add fields here unless they are also present in the Rust struct.
 * The drift-guard test in `src/lib/__tests__/textSpanWireContract.test.ts`
 * asserts this list equals the SDK wire contract.
 */
export interface TextSpanInfo {
  text: string;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Snake_case: no serde rename on the Rust side. */
  font_size: number;
  /** PostScript font name with subset prefix stripped. Absent when unknown. */
  fontName?: string;
  /** Bold flag derived from font descriptor or PostScript name. */
  isBold: boolean;
  /** Italic flag derived from font descriptor or PostScript name. */
  isItalic: boolean;
  /** RGB fill color [0.0–1.0]. Absent for pattern/shading paints. */
  color?: [number, number, number];
  /** Whether glyph widths came from real font metrics or an estimate. */
  widthSource: 'Metric' | 'Estimate';
  /** Per-glyph bounding boxes [x0, y0, x1, y1] (y up). Absent when empty. */
  charBounds?: [number, number, number, number][];
  /** Full affine transform [a,b,c,d,e,f] of the span's first glyph. Absent when not captured. */
  transform?: [number, number, number, number, number, number];
  /** Numeric font weight (~100–900) from embedded font data. Absent when unavailable. */
  fontWeight?: number;
  /** Serif flag from embedded font data. Absent when unavailable. */
  isSerif?: boolean;
  /** Monospace flag from embedded font data. Absent when unavailable. */
  isMonospace?: boolean;
  /** Coarse PDF text render mode: 0=fill, 1=stroke, 3=invisible. Absent when default. */
  renderMode?: number;
  /** Vertical font metrics from the embedded font. Absent when unavailable. */
  fontMetrics?: FontMetricsInfo;
}

/**
 * Wire shape of `pdf_engine::TextReplaceResult`, exactly as serde sends it.
 *
 * snake_case throughout, no renames. The Rust half is pinned by
 * `text_replace_result_wire_contract_is_stable`; the TypeScript half by
 * `TEXT_REPLACE_RESULT_WIRE_KEYS` in `src/lib/textSpanWireContract.ts`. All
 * twelve keys are always present — an absent decision and a decision of "no"
 * are different answers, so the writer sends `null` rather than nothing.
 */
export interface TextReplaceResultWire {
  replaced: boolean;
  reason: string | null;
  /** The engine's own sentence. Present on every refusal. */
  detail: string | null;
  /** 0-based position of the edited occurrence among the page's matches. */
  occurrence_index: number | null;
  /** How many occurrences of the searched text the page held. */
  occurrence_count: number | null;
  /** Resource name of the font that wrote the replacement. */
  font_used: string | null;
  /** True when a standard font stood in for the original. Never silent. */
  font_substituted: boolean | null;
  /** Fit policy applied, lower-case (`"exact"`). */
  fit_applied: string | null;
  /** Whether the document carries digital signatures. */
  signatures_present: boolean | null;
  /**
   * Whether this edit destroyed a Reader-enablement signature. Present on every
   * applied edit; null on a refusal, which invalidated nothing.
   */
  usage_rights_invalidated: boolean | null;
  /** Whether the edited page participates in a structure tree. */
  tags_affected: boolean | null;
  /** Coded observations from the writer. */
  diagnostics: Array<{ code: string; message: string }>;
}

/** Fetch positioned text spans for a single page (SDK extraction path). */
export async function getPageTextSpans(pageIndex: number): Promise<TextSpanInfo[]> {
  return invoke<TextSpanInfo[]>('get_page_text_spans', { pageIndex });
}
