// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

//! The version of the PDF engine (SDK) this build links, for the capability
//! profile in the webview (`src/core/capabilities/profiles.ts`).
//!
//! `build.rs` reads it from the `pdf-engine` entry in `Cargo.lock` and passes it
//! in as `PDF_ENGINE_VERSION`, so the value follows the pin without anyone
//! editing a constant.

/// The `pdf-engine` version in `Cargo.lock` at build time.
pub const PDF_ENGINE_VERSION: &str = env!("PDF_ENGINE_VERSION");

/// The PDF engine version this build links, e.g. `2.1.0`.
#[tauri::command]
pub fn get_sdk_version() -> String {
    PDF_ENGINE_VERSION.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `version` of the `pdf-engine` package in a `Cargo.lock` text.
    fn locked_version(lock: &str) -> Option<&str> {
        lock.split("[[package]]")
            .find(|block| block.lines().any(|l| l.trim() == "name = \"pdf-engine\""))?
            .lines()
            .find_map(|l| l.trim().strip_prefix("version = \"")?.strip_suffix('"'))
    }

    #[test]
    fn the_command_reports_the_pdf_engine_version_in_cargo_lock() {
        let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock"))
            .expect("Cargo.lock beside Cargo.toml");
        let locked = locked_version(&lock).expect("pdf-engine in Cargo.lock");
        assert_eq!(get_sdk_version(), locked);
        assert!(!locked.is_empty());
    }
}
