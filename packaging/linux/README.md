# Linux packages (#1044)

Linux is not a release-gating platform (owner decision 18-10, beta.6 platform
scope). This folder is what it takes to build a `.deb` and an AppImage on
Ubuntu 24.04 and to check that the result opens a PDF. It does not publish
anything, and `latest.json` has no Linux entry.

| File | What it is |
|---|---|
| `install-build-deps.sh` | The apt packages a build needs (WebKitGTK 4.1, GTK 3, the bundler tools, xvfb for the smoke check). |
| `pdfluent.desktop` | The desktop entry template that `bundle.linux.deb.desktopTemplate` in `src-tauri/tauri.conf.json` points at. The AppImage carries the same entry. |
| `smoke-appimage.sh` | Headless open check: runs the AppImage (or any built binary) under `xvfb-run` with a PDF and waits for the app's own log to report the parse and the first painted page. |

## Build

```sh
packaging/linux/install-build-deps.sh
npm ci
npm run tauri build -- --bundles deb,appimage
```

Output: `src-tauri/target/release/bundle/deb/PDFluent_<version>_amd64.deb` and
`src-tauri/target/release/bundle/appimage/PDFluent_<version>_amd64.AppImage`.

`bundle.createUpdaterArtifacts` is on for every platform, so the command ends
with `A public key has been found, but no private key` and exit 1 **after**
both bundles are written, unless `TAURI_SIGNING_PRIVATE_KEY` (and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) are set. With the key set it exits 0 and
writes a `.sig` beside each bundle. The updater key is the owner's; a build
without it is still a usable package, just not an update feed artefact.

## Check

```sh
packaging/linux/smoke-appimage.sh \
  src-tauri/target/release/bundle/appimage/PDFluent_<version>_amd64.AppImage \
  tests/fixtures/sample-text.pdf
```

PASS means the log carried `open_pdf: document parsed OK` and
`perf first_paint`, and the process was still running. It runs in a throwaway
`HOME`, so an installed copy's data is not touched. On a machine without FUSE
the AppImage runs extracted; WebKitGTK's sandbox is turned off for that run
only, because bubblewrap cannot start in an unprivileged container.

## What the desktop entry fixes

Tauri's default entry has `Exec=pdfluent-desktop` with no field code, so a
file manager's "Open with PDFluent" started the app without the file. The
template passes `%F`, ends `MimeType` with `;` and passes
`desktop-file-validate` without a warning.

## Known limits

- **No OCR.** The OCR component manifest
  (`src-tauri/resources/ocr/tesseract-component.json`) has no Linux platform, so
  a Linux build reports `OCR_COMPONENT_NOT_INSTALLED` and the OCR tools are
  unavailable. Everything else opens and renders.
- **Debian package name.** Tauri 2.10 derives it from `productName` as
  `pd-fluent` and has no setting to change it. Installing and removing works;
  the name is only cosmetic (`apt remove pd-fluent`).
- **Not signed.** Neither the `.deb` nor the AppImage carries a distribution
  signature (no GPG-signed apt repository, no AppImage signature). Only the
  updater `.sig` exists, and only when the key is set.
- **x86_64 only.** No aarch64 build has been tried.
