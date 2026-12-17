// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

//! `axes-measure` -- the release suite's seam for two capabilities that
//! `docs/QUALITY_ROUNDS.md` listed as "not measured": open/render and Office
//! export (#1023).
//!
//! It calls exactly what the editor calls (`OpenDocument::open_bytes`,
//! `render_page`, `convert_doc_to_{docx,xlsx,pptx}`) and prints one JSON line
//! per invocation. It judges nothing: the package checks, the run file and the
//! comparison with the baseline happen in `assemble.mjs` and `ratchet.py`, so
//! the part that decides is testable without a Rust toolchain.
//!
//! One document per process, on purpose: peak RSS is a per-process number, and
//! a second document measured in the same process would inherit the first
//! one's high-water mark.
//!
//! ```text
//! axes-measure open   <pdf> <runs>
//! axes-measure export <pdf> <docx|xlsx|pptx> <out-file> <runs>
//! ```
//!
//! Exit 0 whenever a line was printed, including for a document that did not
//! open: "did not complete" is a measurement. Exit 2 only for a usage error or
//! an unreadable input file.

use std::fs;
use std::path::Path;
use std::time::Instant;

use base64::Engine as _;
use pdfluent_lib::{convert_doc_to_docx, convert_doc_to_pptx, convert_doc_to_xlsx, OpenDocument};
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("open") if args.len() == 3 => runs(&args[2]).and_then(|n| measure_open(&args[1], n)),
        Some("export") if args.len() == 5 => {
            runs(&args[4]).and_then(|n| measure_export(&args[1], &args[2], &args[3], n))
        }
        _ => Err(
            "usage: axes-measure open <pdf> <runs> | export <pdf> <docx|xlsx|pptx> <out> <runs>"
                .into(),
        ),
    };
    match result {
        Ok(line) => println!("{line}"),
        Err(e) => {
            eprintln!("axes-measure: {e}");
            std::process::exit(2);
        }
    }
}

fn runs(raw: &str) -> Result<usize, String> {
    match raw.parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!("runs must be a positive number, got {raw:?}")),
    }
}

fn doc_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn ms(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

/// Peak resident set size of this process in KiB, or `None` where the platform
/// gives no cheap answer (Windows, for now: said in the run, not guessed).
fn peak_rss_kib() -> Option<u64> {
    #[cfg(unix)]
    {
        // SAFETY: getrusage only writes into the struct it is handed.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        if rc != 0 {
            return None;
        }
        let raw = usage.ru_maxrss as u64;
        // macOS reports bytes, Linux reports KiB.
        if cfg!(target_os = "macos") {
            Some(raw / 1024)
        } else {
            Some(raw)
        }
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// A page with no pixel darker than near-white. Decoded outside the timed
/// part: the editor does not decode its own PNGs either.
fn is_blank(png_base64: &str) -> Result<bool, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png_base64)
        .map_err(|e| format!("rendered page is not base64: {e}"))?;
    let image = image::load_from_memory(&bytes)
        .map_err(|e| format!("rendered page is not an image: {e}"))?;
    Ok(!image.to_luma8().pixels().any(|p| p.0[0] < 250))
}

fn measure_open(path: &str, runs: usize) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
    let mut speed_ms = Vec::with_capacity(runs);
    let mut last_pages = Vec::new();
    let mut pages = 0usize;
    let mut words = 0usize;
    for run in 0..runs {
        let start = Instant::now();
        let doc = match OpenDocument::open_bytes(bytes.clone()) {
            Ok(doc) => doc,
            Err(e) => {
                return Ok(open_failed(
                    path,
                    bytes.len(),
                    &speed_ms,
                    &format!("open: {e}"),
                ))
            }
        };
        pages = doc.page_count();
        let mut rendered = Vec::with_capacity(pages);
        for page in 0..pages {
            match doc.render_page(page as u32, 1.0) {
                Ok(r) => rendered.push(r.data_base64),
                Err(e) => {
                    return Ok(open_failed(
                        path,
                        bytes.len(),
                        &speed_ms,
                        &format!("render page {page}: {e}"),
                    ))
                }
            }
        }
        speed_ms.push(ms(start));
        if run + 1 == runs {
            last_pages = rendered;
            words = (0..pages)
                .map(|p| doc.extract_page_text(p as u32).unwrap_or_default())
                .map(|t| t.split_whitespace().count())
                .sum();
        }
    }
    let mut nonblank = 0usize;
    for png in &last_pages {
        if !is_blank(png)? {
            nonblank += 1;
        }
    }
    Ok(json!({
        "kind": "open",
        "doc": doc_name(path),
        "bytes": bytes.len(),
        "completes": true,
        "error": null,
        "pages": pages,
        "pages_rendered": last_pages.len(),
        "nonblank_pages": nonblank,
        "words": words,
        "speed_ms": speed_ms,
        "peak_rss_kib": peak_rss_kib(),
    }))
}

fn open_failed(path: &str, bytes: usize, speed_ms: &[f64], error: &str) -> Value {
    json!({
        "kind": "open",
        "doc": doc_name(path),
        "bytes": bytes,
        "completes": false,
        "error": error,
        "pages": null,
        "pages_rendered": 0,
        "nonblank_pages": 0,
        "words": null,
        "speed_ms": speed_ms,
        "peak_rss_kib": peak_rss_kib(),
    })
}

/// The editor converts a clone of the open document; so does this.
fn convert(format: &str, doc: &OpenDocument, out: &str) -> Result<(), String> {
    let copy = doc.clone_lopdf();
    match format {
        "docx" => convert_doc_to_docx(&copy, out),
        "xlsx" => convert_doc_to_xlsx(&copy, out),
        _ => convert_doc_to_pptx(&copy, out),
    }
}

fn measure_export(path: &str, format: &str, out: &str, runs: usize) -> Result<Value, String> {
    if !matches!(format, "docx" | "xlsx" | "pptx") {
        return Err(format!("unknown export format {format:?}"));
    }
    let bytes = fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
    let failed = |speed_ms: &[f64], error: String| {
        json!({
            "kind": "export", "format": format, "doc": doc_name(path), "bytes": bytes.len(),
            "completes": false, "error": error, "speed_ms": speed_ms, "out": null, "out_bytes": null,
        })
    };
    // Opening is the other capability's number; only the conversion is timed.
    let doc = match OpenDocument::open_bytes(bytes.clone()) {
        Ok(doc) => doc,
        Err(e) => return Ok(failed(&[], format!("open: {e}"))),
    };
    let mut speed_ms = Vec::with_capacity(runs);
    for _ in 0..runs {
        let _ = fs::remove_file(out);
        let start = Instant::now();
        if let Err(e) = convert(format, &doc, out) {
            return Ok(failed(&speed_ms, e));
        }
        speed_ms.push(ms(start));
    }
    let out_bytes = fs::metadata(out).map(|m| m.len()).ok();
    Ok(json!({
        "kind": "export", "format": format, "doc": doc_name(path), "bytes": bytes.len(),
        "completes": out_bytes.is_some(),
        "error": if out_bytes.is_some() { Value::Null } else { json!("the converter returned Ok and wrote no file") },
        "speed_ms": speed_ms, "out": out, "out_bytes": out_bytes,
    }))
}
