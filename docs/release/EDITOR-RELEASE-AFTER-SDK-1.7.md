# Editor release after SDK 1.7.0

Prepared on 2026-12-15 on branch `claude/cloud-editor-170-prep`, cut from `main`
at `ca14c09` (editor 1.1.2). The point of this file is that the editor can be
released as soon as SDK 1.7.0 is tagged. SDK 1.7.0 is on hold. It is being
built on engine branch `train/v170-rolling`.

**The editor is pinned to a moving branch head, not to a release.** Every engine
crate is pinned to `78a52493fd1736acc84ff151b2e7886f5f5bc433`, which was the
head of `train/v170-rolling` on 2026-12-15. Do not cut an editor release from
this pin. The first item in the checklist below replaces it with the
`v1.7.0` tag.

**Integration, 2026-12-17.** Branch `claude/cloud-editor-integration` is cut
from this branch at `f88e740` and carries the fix branches that were open
against it, each merged with `--no-ff` so every one can be reviewed and
reverted on its own, plus the follow-up commits they needed. Per branch:

| Branch (head) | Verdict | Commits on the integration branch | Why |
|---|---|---|---|
| `claude/cloud-editor-4295` (`3c1af6b`) | **rejected** | none | This branch already fixes #4295 in `8a5fe65`. The branch's version keeps a "whole document selected" flag that only a mouse press clears: after Cmd+A, a Tab into a form field and Ctrl+C there, the field's empty selection equals the stored empty string and the whole document is copied instead of nothing. |
| `claude/cloud-editor-4296` (`8fc6adc`) | merged, then fixed | `7ea4d25` merge, `86a6d10` fix | Conflicts resolved by keeping this branch's per-page span cache (`pageTextSpans.ts`) and taking the branch's selection kept in document coordinates and restored when a text layer remounts (`useDocumentTextSelection`). The follow-up gives every page in the render window its own spans, not only the current page; before it, the cross-page e2e case only passed because it visited page 2 first, and it fails against the old harness. |
| `claude/cloud-editor-1290` (`131f490`) | merged | `0c3c1c6` | No `list_page_images` error toast after undoing Add PDF. |
| `claude/cloud-editor-1143` (`996866d`) | merged | `15c72e8` | The export-selection save dialog opens in Rust. `docs/UI_REGISTER.md` conflicted with #1290 and is regenerated (`node scripts/quality/ui-register.mjs`). |
| `claude/cloud-editor-1046` (`c4b9719`) | merged, then fixed | `76d4b6c` merge, `65ac516` tests | The form bar shows only where fields accept input. The merge broke two wiring tests in `tests/viewer-form-overlay.test.ts`, and the branch's own `formInputGate` test could not fail (it compared the gate with itself); both fixed. The rotated or cropped page box part of #1046 is not in this branch: slice S14. |
| #1139 (no branch) | tests added | `17006ab` | Fixed by the SDK pin (`39e1b25`). Two tests now make a fresh OpenSSL 3 default export at test time (checked to be AES-256-CBC with a SHA-256 MAC): it signs and verifies, and a wrong password fails with a PKCS#12 error and no output file. The subprocess guard allows `pdf_engine.rs` one `Command::new` for this, in `mod tests` only. |

## 1. Inventory

Classes:

- **blocker**: the editor cannot be released with this open.
- **should-fix**: fix it before the release if there is time, or put it in the
  release notes as a known issue.
- **later**: not tied to this release.

| Item | Class | Status | Commit | Reason |
|---|---|---|---|---|
| #4295 Select All selects only the current page | blocker | fixed (keyboard path) | `8a5fe65`, `ec81121` | The basic edit command was visibly wrong. Cmd/Ctrl+A followed by Cmd/Ctrl+C now copies every page through the engine, and every mounted page shows the selection, also one that mounts after the Select All (slice S10, branch `claude/cloud-editor-s15`). The native menu path is still open (slice S9). |
| #4296 text selection disappears when scrolling | blocker | fixed | `7686aa1`, `7ea4d25`, `86a6d10`, `ec81121` | The basic edit interaction was visibly broken. Spans are now cached per page, per document and per page revision, and a page change no longer clears the selection. The selection is also kept in document coordinates and put back when its text layer remounts, and every page in the render window gets its spans. On `claude/cloud-editor-s15` the selection's toolbar comes back with it (slice S10). |
| #1290 `list_page_images` toast after undoing Add PDF | should-fix | fixed | `0c3c1c6` | An error toast after a plain undo. |
| #1143 export-selection save dialog | should-fix | fixed | `15c72e8` | The save dialog for exporting selected pages now opens in Rust. |
| #1046 form fields on pages where they cannot be filled | should-fix | fixed (branches `claude/cloud-editor-s14` and `claude/cloud-editor-s15`) | `76d4b6c`, `65ac516`, `6da672d`, `08f8563`, `639db31` | The form bar no longer offers fields in modes where they take no input. Form fields and links sit on their widgets on rotated and cropped pages (slice S14), and so do the text layer, annotations, search hits, drawn markup and the text in a field (slice S15). What is left is listed under S15 in section 2. |
| SDK 1.7: XFA script ids are now qualified SOM paths | blocker | adapted | `370bad0` | Users would have seen `order[0].lines[0].total[0]` in the notice. It now shows `total`. |
| SDK 1.7: `time` crate below 0.3.48 fails to compile | blocker | adapted | `370bad0` | `pdfluent-lopdf` uses format-description v3. Cargo.lock now has `time` 0.3.55. |
| SDK 1.7: XFA fill does not persist on `xfa-bda32eb1_pdf_0008.pdf` | **blocker** | **open (engine)** | none | Data loss. `commit_xfa_field_value` reports `persisted_to_datasets = true`, but the value is empty in the model straight after the commit and after save and reopen. This happens on plain fields too (`incident.Page1.ncaReportNo`). It passes at the old pin `bd658c93d` and fails at `78a52493f`. The other two forms in `tests/xfa_fill_release.rs` pass. Suspects on the train are the datasets writeback commits `b7c46a851`, `a84542d14`, `6948e87da`, `065e8aa50` and `f9618e8ad`. Slice S1. |
| J-77 watermark runs off the page | should-fix | fixed | `eb2390d` | This was already wrong in 1.1.2 (identical bytes at both pins): `Position::Center` puts the start of the text at the page centre. SDK 1.7 text extraction clips at the page edge and reads `CONFIDENTI`, so the J-77 test failed. The text is now centred and fits on each page. |
| #1139 PKCS#12 from OpenSSL 3 defaults rejected | blocker | fixed by the SDK pin, tests added | `39e1b25`, `17006ab` | At the old pin the `p12` crate **panics** on the SHA-256 MAC. At rolling the file signs and the signature verifies (engine `cdd732e43` and `ca55e7809`). |
| #3686 content editor backwards removal bounds | should-fix | fixed by the SDK pin | `370bad0` | Engine `e3109b8c9` is in the pin. Nothing in the editor changes. |
| #725 typed signature font | later | already shipped | none | `signature_fonts.rs`, journey J-62. |
| #723 edit existing page images | later | already shipped | none | `page_images.rs`, journey J-45. |
| #1704 split `src/legacy/App.tsx` (9,072 lines) | later | open | none | The legacy shell sits behind `?legacy`. Shipping it costs no user-facing risk. Slice S2. |
| #1705 split `src-tauri/src/pdf_engine.rs` (about 9,550 lines) | later | open | none | A refactor right before a release only adds risk. It touches the same file as S1-adjacent and S8 work, so run it after the release. Slice S3. |
| #1706 eslint-disable ratchet (73 today: 69 exhaustive-deps, 2 no-explicit-any, 1 rules-of-hooks, 1 no-constant-condition) | later | **done** on `claude/cloud-editor-s8` (`68d734a`) | none | The count of 73 was verified in the tree; `npm run lint` now runs the ratchet first. Slice S4. |
| #1711 / #1712 SDK pin and goldens | blocker | prepared: pinned to rolling with a TODO | `370bad0` | The pin has to become `v1.7.0`, and the goldens have to be rerun on the full private corpus. Slice S5 (OWNER/private runner). |
| #1044 Linux packaging | later | slice done | none | The beta.6 platform scope says Linux is not release-gating. `latest.json` has no Linux entry. Slice S6, done on `claude/cloud-editor-s6`. |
| #1023 quality suite | should-fix | measured, no floor blessed yet (branch `claude/cloud-editor-s7`) | see slice S7 | Release suite step S6 measures open/render and Office export (four axes each) and holds them to `quality/axes/*.tsv` through `ratchet.py`. Until the OWNER blesses a run on the private corpus, S6 is SKIPPED on every release run. Slice S7. |
| Signing error names no cause | should-fix | **done** on `claude/cloud-editor-s8` (`9bd132f`) | none | The pinned engine (`78a52493`) already names an unsupported PKCS#12 MAC, so this did not wait for 1.7. The Sign panel now says wrong password, or the engine's reason. Slice S8. |
| `engineVersion = '1.0.0'; // TODO: Get from SDK` (`src/core/capabilities/profiles.ts:210`) | should-fix | open | none | The About and capability data will claim the wrong SDK version after 1.7. Slice S11. |
| `cargo fmt --check` fails on 69 files in `src-tauri` | later | open | none | There is no `rustfmt.toml` in the public tree. This was already the case at `main`. Slice S12. |
| Text edit can render the same line blank in-session (beta.6 known issue) | should-fix | needs re-check on 1.7 | none | The cause is in the SDK render pipeline. Re-run `post_commit_render_pollution_repro` against 1.7. |
| DOCX table fidelity, over-columned glyphs (beta.18 P2) | later | open (engine `pdf-docx`) | none | Engine-side. |
| Skipped e2e: 12 v3-arch-gap and 4 runtime-gap in `tests/e2e/visual-e2e-beta-blockers.spec.ts` | later | open | none | The tests target legacy testids, and the mock engine has no spans. |

## 2. SDK diff: `bd658c93d` (editor main) to `78a52493f` (rolling, 2026-12-15)

The two revisions are 9,020 engine commits apart. Method: move every crate pin,
run `cargo update -p pdf-engine`, compile all targets, then run the full
`cargo test` plus vitest, typecheck, lint and build.

**API breakage at compile time: none.** `cargo check --all-targets` and
`cargo clippy --all-targets -- -D warnings` are clean on the editor's use of
`pdf-engine`, `pdfluent-forms`, `pdf-annot`, `pdfluent-sign`, `pdf-manip`,
`pdf-text-format`, `pdf-compliance`, `pdfluent-extract`, `pdf-redact`,
`pdf-docx`, `pdf-xlsx`, `pdf-pptx`, `pdf-invoice`, `pdfluent-lopdf` and
`pdf-syntax`. Crate versions move as follows, among others: `pdfluent-sign`
1.2.0 to 2.0.1, `xfa-layout-engine` 1.2.0 to 2.0.3, `pdfluent-lopdf` 0.39.7 to
0.39.9, `xfa-json` 1.2.0 to 1.6.0.

Breaking changes found at build time or run time, and what the editor does
about each:

1. **Dependency floor.** `pdfluent-lopdf` calls `time::format_description`
   version 3, which `time` versions below 0.3.48 reject with a const-eval
   panic. The engine still declares `time = "0.3"`. The editor locks `time`
   0.3.55, the same version the engine locks. The engine should raise its
   floor.
2. **XFA script ids.** `XfaScriptReport.runtime_errors[].script_id` used to be
   `total:calculate#0` and is now `order[0].lines[0].total[0]:calculate#0`.
   `src/viewer/state/fallbackNotices.ts` shows the last SOM name without its
   index. The `pdf_engine.rs` tests expect the new ids. The new vitest case
   pins the display.
3. **Text extraction clips at the page box.** A watermark that ran past the
   page edge now extracts truncated. The editor watermark is now centred
   (item J-77 above). The engine-side `Position::Center` semantics are
   unchanged and worth fixing upstream.
4. **XFA datasets writeback regression** on one corpus form. This is still
   open; see S1.
5. **Fixed by the bump:** OpenSSL 3 PKCS#12 (#1139) and content editor
   backwards ranges (#3686).

Result against rolling:

| Check | Command | Result |
|---|---|---|
| Frontend build | `npm run build` | pass |
| Typecheck | `npm run typecheck` | pass |
| Lint | `npm run lint` | pass |
| Unit tests | `npx vitest run` | 8,805 pass, 91 fail. The failing set is **identical** to `main` at the old pin: these tests read CI workflows, remotes and release reports that the public tree does not carry (`tests/ci/*`, `tests/release-suite/*` and similar). |
| Rust lint | `cargo clippy --all-targets -- -D warnings` | pass |
| Rust tests | `cargo test` in `src-tauri` | Public tree alone: 76 tests cannot open `tests/golden/*`, which is withheld per `docs/PUBLIC_TREE.json`. The same 76 fail at the old pin. With the five fixtures the engine repository carries copied in locally (not committed): 496 pass, 10 fail. 9 of the 10 need `baseline.tsv`, `pdfa-baseline.tsv`, `MANIFEST.json` or the full corpus. 1 is the real regression S1. |

### Checks on `claude/cloud-editor-integration` (2026-12-17)

Run on a Linux cloud container (Ubuntu 24.04, Node 22, Rust 1.99.1, OpenSSL
3.0.13). The comparison base is `claude/cloud-editor-170-prep` at `f88e740`,
run the same day on the same machine.

| Check | Command | Result |
|---|---|---|
| Frontend build | `npm run build` | pass |
| Typecheck | `npm run typecheck` | pass |
| Lint | `npm run lint` | pass |
| Unit tests | `npx vitest run` | 8,841 pass, 92 fail (8,935 total). The prep base: 8,804 pass, 92 fail (8,898 total). The failing set is the **same** test for test; no new failure. They read CI workflows, remotes, release reports and private golden files that the public tree does not carry. |
| e2e: selection while scrolling | `npx playwright test tests/e2e/text-selection-scroll.spec.ts` | 4/4 pass. The cross-page case fails (timeout, page 2 has no text) against the harness before `86a6d10`. |
| e2e: shell smoke | `npx playwright test tests/e2e/smoke-shell.spec.ts` | 1 pass, 3 skipped (declared in the spec: they need the native app) |
| Rust lint | `cargo clippy --all-targets -- -D warnings` | pass |
| Rust tests | `cargo test --no-fail-fast` in `src-tauri`, with the five fixtures the engine repository carries copied into `tests/golden/` (not committed) | 499 pass, 10 fail: the same 10 as on prep. 9 need `baseline.tsv`, `pdfa-baseline.tsv`, `MANIFEST.json` or the full corpus; 1 is S1. |

The e2e runs used the container's Chromium (`/opt/pw-browsers/chromium`)
through a local Playwright config that only sets `executablePath`; it is not
committed.

### Slice S14 on `claude/cloud-editor-s14` (2026-12-17)

Cut from `claude/cloud-editor-integration` at `91b7810`.

- `6da672d` `PageInfo` reports `view_box` (the CropBox as the renderer clips
  it, mirroring `pdf-syntax` `Page::base_dimensions`) and `rotation`.
  `width_pt` and `height_pt` still mean the MediaBox.
- `08f8563` `src/viewer/geometry/pageSpace.ts` maps user space through that
  box and rotation. The page model carries both; `ViewerApp` sizes each page
  as rendered (a rotated page was stretched into its unrotated size before)
  and hands the page space to `FormOverlay` and `LinkOverlay`.

Tests first: the vitest table in
`src/viewer/geometry/__tests__/pageSpace.test.ts` (/Rotate 90, 180, 270, a
CropBox at [50 100 550 750], and that CropBox with /Rotate 90) renders the
real overlays against hand-computed boxes; 10 of its 26 cases failed before
the fix, all of them overlay placements. A Rust test renders a known box at
72 dpi for each rotation and the offset CropBox and checks the renderer paints
it where the overlay table expects it, so the mapping is held to the renderer
and not only to itself.

| Check | Result on `claude/cloud-editor-s14` |
|---|---|
| `npm run build`, `npm run typecheck`, `npm run lint` | pass |
| `npx vitest run` | 8,871 pass, 91 fail (8,964 total): no new failure against the integration branch. One release-suite test (`state-across-steps`, a subshell timing case) failed on the integration run and passed here; it is outside this change. |
| e2e `text-selection-scroll.spec.ts` / `smoke-shell.spec.ts` | 4/4 pass / 1 pass, 3 declared skips |
| `cargo clippy --all-targets -- -D warnings` | pass |
| `cargo test --no-fail-fast` (same local fixtures) | 501 pass, the same 10 fail |

Not done in S14, now slice S15: the text layer, the annotation overlay, the
object selection overlay and the click-to-user-space mapping in
`PageCanvas.tsx` still use the upright formula, and the text in a field on a
rotated page is not turned with the page.

### Slices S15 and S10 on `claude/cloud-editor-s15` (2026-12-17)

Cut from `claude/cloud-editor-s14` at `2948939`.

**Which space the engine's text spans are in.** Not user space. Measured at
the pin (`text_spans_are_in_the_rendered_page_space` in `pdf_engine.rs`): a
span's x/y is its first glyph's origin on the page as rendered (the CropBox
turned by /Rotate), y up from the rendered page's bottom-left corner; its
width runs along the text whatever the turn, and `transform` says which way
the text reads. On a turned page the glyphs come back as separate spans. So
two spaces live on a page, and `src/viewer/geometry/pageSpace.ts` names both:
text space (spans, the text structure, its hit test, hover boxes, search
hits, the paragraph being edited) and user space (annotations, form fields,
links, anything drawn).

- `639db31` (S15). Text space: the upright mapping on the rendered size was
  already right for an offset CropBox; on a turned page each span is turned at
  ingest into the box its glyphs cover (`runTurnOf`, `runBox`) and the text
  layer lays the run out reading the way it reads (`runPlacement`). User
  space: `AnnotationOverlay` (markers, highlights, the selection frame and its
  drag, draft rectangle and ink) and the `PageCanvas` pointer go through the
  page space; a text selection that becomes markup or a redaction is moved to
  user space (`textRectToPdf`). `FormOverlay` turns the text of a text or
  choice field with the page. `ObjectSelectionOverlay` takes a page space; it
  is not mounted anywhere.
- `ec81121` (S10). The Select All state lives in
  `src/viewer/text/wholeDocumentSelection.ts`; every text layer draws its spans
  as selected while it holds, also one that mounts later. A selection that
  ends in a text layer without a mouse-up there (put back after its page
  remounted, or made with the keyboard) gets its floating toolbar.

Tests first. S15: the S14 vitest table now also takes the engine's span
through the Tauri engine and the text layer, a selection made into markup, a
click on the text, highlights, markers and search hits, a drawn rectangle and
a drag, the object selection box and the turned field text; 24 of its cases
fail without the component changes. S10: two new cases in
`text-selection-scroll.spec.ts` (Select All on a page that mounts afterwards;
the toolbar back after its page remounted) fail against the previous text
layer, plus vitest cases for the hook and the text layer.

| Check | Result on `claude/cloud-editor-s15` |
|---|---|
| `npm run build`, `npm run typecheck`, `npm run lint` | pass |
| `npx vitest run` | 8,911 pass, 91 fail (9,004 total): no new failure against `claude/cloud-editor-s14` run on the same machine the same day (8,870 pass, 92 fail). The one that passes here is the `state-across-steps` subshell timing case. |
| e2e `text-selection-scroll.spec.ts` / `smoke-shell.spec.ts` | 6/6 pass / 1 pass, 3 declared skips |
| `cargo clippy --all-targets -- -D warnings` | pass |
| `cargo test --no-fail-fast` (same local fixtures) | 502 pass, the same 10 fail |

Still open after S15:

- A span of several turned glyphs reports one glyph's width at the pin
  (`"llo"` on a page turned 90), so its box in the text layer is too short.
  Engine-side.
- The inline text editor, the text context bar and the edit pill on a turned
  page; text set at angles other than quarter turns.
- `pick_occurrence` matches a text edit's anchor (text space) against
  `pdf_manip` matches; on a cropped page the two may not be in the same space.
  Not measured.

### Slice S6 on `claude/cloud-editor-s6` (2026-12-17)

Cut from `claude/cloud-editor-s14` at `2948939`. Run on a Linux cloud
container (Ubuntu 24.04.5, Node 22, Rust 1.99.1, Tauri CLI 2.10.0).

- `23992d6` `bundle.linux.deb.desktopTemplate` points at
  `packaging/linux/pdfluent.desktop`. Tauri's default entry had
  `Exec=pdfluent-desktop` without `%F`, so "Open with" from a file manager
  started the app without the file. The explicit deb `depends` is gone: Tauri
  adds the same two packages itself and the control file listed each twice.
  New `packaging/linux/{install-build-deps.sh,smoke-appimage.sh,README.md}`
  and a Linux section in `docs/CI_DESKTOP_PLATFORMS.md`.

| Check | Result on `claude/cloud-editor-s6` |
|---|---|
| `npm run tauri build -- --bundles deb,appimage` | Both written: `PDFluent_1.1.2_amd64.deb` (34.7 MB) and `PDFluent_1.1.2_amd64.AppImage` (109.4 MB). The command then exits 1 with `A public key has been found, but no private key`, because `createUpdaterArtifacts` is on and no updater key is in a cloud job. With a throwaway key in `TAURI_SIGNING_PRIVATE_KEY` it exits 0 and writes a `.sig` for each (and warns that the key does not match the pubkey, as it should). |
| deb contents | `Depends: libwebkit2gtk-4.1-0, libgtk-3-0`; the desktop entry passes `desktop-file-validate` with no hint; `MimeType=application/pdf;`, `Exec=pdfluent-desktop %F` (the AppImage carries the same entry). |
| AppImage opens a PDF | `packaging/linux/smoke-appimage.sh` under `xvfb-run` (software GL, WebKit sandbox off, AppImage extracted because the container has no FUSE): PASS for `tests/fixtures/sample-text.pdf` and `src-tauri/tests/fixtures/sample_acroform.pdf`. The app log shows `open_pdf: document parsed OK` and `perf first_paint +747ms pageIndex=0`, with the process still running. No pixels were compared and no person looked at the window. |
| deb installs and opens a PDF | `apt-get install ./PDFluent_1.1.2_amd64.deb`, then the same script against `/usr/bin/pdfluent-desktop`: PASS. Removed afterwards. |
| `npm run typecheck`, `npm run lint` | pass |
| `npx vitest run` | 8,870 pass, 92 fail (8,964 total), the same failing set test for test as `claude/cloud-editor-s14` on the same machine the same hour: no new failure. (The S14 run above recorded 91; the extra one fails on the base here too.) |

Not done and known: a Linux build has no OCR (the OCR manifest names no Linux
platform); Tauri 2.10 names the Debian package `pd-fluent` with no setting to
change it; neither bundle has a distribution signature; x86_64 only.

### Slice S7 on `claude/cloud-editor-s7` (2026-12-17)

Cut from `claude/cloud-editor-s14`. Commits: `2c58c4e` (S6, its tests and
fixtures), `652c700` (a command entry for `office_package.mjs`, which
`tests/ci/guards-are-never-silent.test.ts` requires, and rustfmt on the seam),
and the commit that adds this record.

Release suite step **S6** (`scripts/quality/suite/steps/s6_axes.sh`) measures
two capabilities that `docs/QUALITY_ROUNDS.md` listed as "not measured":

- `open_render`: open plus render of every page at 1x, through
  `OpenDocument::open_bytes` and `render_page`. Fidelity is the share of pages
  rendered and the count of pages with ink. Peak RSS is recorded per document
  but not ratcheted: it moved by up to 17 % between two identical runs here.
- `export_docx`, `export_xlsx`, `export_pptx`: the editor's converters. Fidelity
  is `package_valid` (zip with CRCs, every XML part well formed, content types
  and relationships resolve, the required parts are present) and
  `words_retained`. Size is output bytes over input bytes.

The seam is a small crate (`scripts/quality/suite/axes/measure/`) built from
the checkout with `src-tauri`'s lock file and target directory. Each document
is measured in its own process, five runs. `scripts/quality/ratchet.py` judges
the run, unchanged. With no floor, the rows are SKIPPED with the numbers on
them, and `scripts/quality/suite/axes/bless.sh` turns a run into the floor.
S6 is in the default `--steps` of a release run. A `--mode ci` run leaves it
out unless `--steps` names it.

Acceptance run on the cloud container (Linux). The 12 public PDFs from
`src-tauri/tests/fixtures/` were copied into `tests/golden/`, with a
`quality/MACHINES.toml`; neither was committed.
`PDFLUENT_AXES_MEASURE=1 bash scripts/quality/release_suite.sh --platform fake --steps s6 ...`:

| Run | open_render | export_docx | export_xlsx | export_pptx | Suite exit |
|---|---|---|---|---|---|
| no floor | SKIPPED, 12/12 completed | SKIPPED, 12/12, all packages valid | SKIPPED, 12/12, all valid | SKIPPED, 12/12, all valid | 3 (INCOMPLETE) |
| after `bless.sh <run> 1023`, same tree | PASS | PASS | PASS | PASS | 0 (PASS) |

These are numbers on public fixtures and a shared machine. They are not a
baseline and nothing was blessed into the repository: `quality/` is internal
(`docs/PUBLIC_TREE.json`). Two findings worth a round each. First, `words_retained`
for `export_xlsx` is 0 on six of the twelve fixtures: for a document with no
detected table the XLSX export writes an empty sheet (`<sheetData/>`, checked on
`paragraph_3_lines`). Second, `nonblank_pages` is 0 for `form_calc`,
`form_scripts` and `sample_acroform`: their only page renders with no pixel
darker than near-white at 1x.

| Check | Result on `claude/cloud-editor-s7` |
|---|---|
| `npx vitest run tests/release-suite/axes.test.ts` | 25/25 pass |
| `npx vitest run tests/release-suite`, with a local `quality/MACHINES.toml` and golden set as above | 11 fail, the **same** 11 as `claude/cloud-editor-s14` under the same stand-ins (they read `RELEASE.md`, the runbook, `AGENTS.md`, the release workflow and committed reports, none of which are in the public tree); the `good` release run still passes, now with four S6 rows |
| `npx vitest run` (public tree, no stand-ins, no `dist/`) | 8,895 pass, 92 fail (8,989 total). `claude/cloud-editor-s14` on the same machine: 8,870 pass, 92 fail (8,964 total). The failing set is the **same**, test for test: no new failure. The 25 new tests are `axes.test.ts`. |
| `npm run typecheck`, `npm run lint` | pass |
| `cargo clippy --release -- -D warnings` and `rustfmt --check` on the seam crate | pass |

**OWNER / private runner**: (1) run S6 on the release Mac with the golden set,
read the four rows, and bless with `scripts/quality/suite/axes/bless.sh
quality/reports/axes/<run_id>.json 1023`. Commit `quality/axes/*.tsv` on its
own. Until then every release run is INCOMPLETE on S6, by design. A release
that cannot wait passes `--steps s1,s2,s3,s4,s5`, and the report says S6 was
out of scope. (2) The Windows release lane drives the build host over ssh, and
S6 says it did not measure. Run `scripts/quality/suite/axes/measure.sh` on the
host and bless that run for `windows`. (3) Not in S6 yet: an SSIM comparison
against `mutool draw`, `soffice` opening each export, and peak RSS as a floor.

### Slices S9 and S11 on `claude/cloud-editor-s9` (2026-12-17)

Cut from `claude/cloud-editor-s14` at `2948939`. S9 first, because both
touch `src-tauri/src/lib.rs`.

- `9551016` (S9) Edit > Copy and Edit > Select All are ordinary menu items
  (`edit_copy`, `edit_select_all`, same accelerators) in place of
  `PredefinedMenuItem::copy`/`select_all`. They reach the webview as
  `menu-event`; `useKeyboardShortcuts` answers them as it answers the keys,
  so Select All marks the whole-document selection and Copy after it calls
  `copyDocumentText`. In a focused field or the inline editor they act on
  the field. Cut and Paste stay predefined.
- `dbc97a2` (S11) `build.rs` reads the `pdf-engine` version from
  `Cargo.lock` into `PDF_ENGINE_VERSION`; the new `get_sdk_version` command
  (`src-tauri/src/sdk_version.rs`, registered in `lib.rs`) returns it, and the
  Tauri capability profile reports it (`unknown` until the backend answers,
  in place of the old hard-coded `1.0.0`).

Tests first: `src/viewer/hooks/__tests__/useKeyboardShortcuts.menuEdit.test.ts`
drives the real hook with menu events (6 behaviour cases, all failing before
the fix, plus one holding the menu ids in `lib.rs` and the hook together);
`src/core/__tests__/engineVersion.test.ts` (3 cases, all failing before)
checks that `engineVersion` comes from the backend and equals the
`pdf-engine` version in `Cargo.lock`. A Rust unit test compares the command's
answer with `Cargo.lock`.

| Check | Result on `claude/cloud-editor-s9` |
|---|---|
| `npm run build`, `npm run typecheck`, `npm run lint` | pass |
| `npx vitest run` | 8,880 pass, 92 fail (8,974 total): the same 92 failures as `claude/cloud-editor-s14` in this container (8,870 pass, 92 fail), no new failure |
| `cargo clippy --all-targets -- -D warnings` | pass |
| `cargo test --no-fail-fast` | lib 290 pass (including the new `sdk_version` test); 76 integration tests in 19 targets fail, every one on a missing private fixture (`tests/golden` is not in this checkout) |

**OWNER**: S9 needs the manual macOS check in section 4 step 6. Also check
Cmd+C and Edit > Copy inside a form field: with the custom item, copying in a
field goes through `document.execCommand('copy')` with a clipboard fallback
instead of the native `copy:` action.

### 1.7.0 prep against the local release tree (2026-12-23)

Branch `claude/editor-170-prep-local`: the integration branch with s15 (and
s14), s2, s6, s7, s8 and s9 merged, then a **temporary** path pin
("chore(deps): TEMP local engine path for 1.7.0 prep") on the local 1.7.0
release tree, engine branch `claude/rel170-master-into-train` at
`3088e22f1`. Engine crate versions move, among others: `pdfluent-forms`
2.0.2 to 2.1.0, `pdfluent-sign` 2.0.1 to 2.1.0, `pdfluent-extract` 1.6.0 to
1.7.0, `xfa-layout-engine` 2.0.3 to 2.2.0, `pdfluent-lopdf` 0.39.9 to 0.39.11.
Run on A8 (WSL Ubuntu 24.04, Node 26).

Merge note: S9 kept the Select All state in a ref of its own, while S10
moved it to `wholeDocumentSelection.ts`. The native Edit menu now uses the
S10 module, so the menu and the keys share one state.

| Check | Result |
|---|---|
| `npm run typecheck`, `npm run lint`, `npm run build` | pass |
| `npx vitest run` | 8,957 pass, 92 fail (9,051 total). The CI, remote and release-report tests that the public tree cannot satisfy fail as before; on top of them `tests/viewer-v3-workflow-regressions.test.ts` (pin regex) and `tests/sdk-pin-guard.test.ts` fail on purpose on the temporary path pin. |
| e2e, all specs (`npx playwright test`, local Chromium) | 100 pass, 19 skipped, 0 fail |
| `cargo clippy --all-targets -- -D warnings` | pass, no API breakage at compile time |
| `cargo test --no-fail-fast`, with the five public fixtures copied into `tests/golden/` (not committed) | 504 pass, 10 fail: the same 10 as on the integration branch. 9 need `baseline.tsv`, `pdfa-baseline.tsv`, `MANIFEST.json` or the full corpus. 1 is S1. |

Behaviour change in 1.7: **search redaction now removes text drawn
through a Form XObject.** Up to now the engine left it, and the editor
refused with `redaction-incomplete`; the test now expects success with the
term gone from the page text (the fail-closed check is unchanged).

**S1 is still open in the 1.7.0 tree:** `xfa_fill_persists_on_a_second_unsigned_xfa_form`
fails on `xfa-bda32eb1_pdf_0008.pdf` at `3088e22f1`. Do not release until
the tagged SDK fixes it.

After the tag: replace every `path = "/home/jasper/dev/builds/rel170/..."`
with `git = "https://github.com/pdfluent/engine", rev = "<v1.7.0 sha>"` (a
`rev`, as the pin regex expects), drop the TEMP and TODO comment blocks,
`cargo update -p pdf-engine`, move `XFA_SDK_REV` in both workflows, then the
goldens on the private corpus.

## 3. Remaining work as independent slices

The slices are file-disjoint unless a note says otherwise, so they can run as
parallel cloud jobs. Sizes: S is under 2 hours, M is half a day, L is one day
or more.

| Slice | Files | Acceptance test | Size |
|---|---|---|---|
| **S1** XFA datasets writeback regression (engine train, not this repo) | engine `crates/pdf-xfa/src/session.rs` and the datasets writeback module | `cargo test --test xfa_fill_release` in the editor on the full corpus: `xfa_fill_persists_on_a_second_unsigned_xfa_form` passes. Add an engine test on `crates/xfa-golden-tests/golden/bda32eb1_pdf_0008.pdf`: `set_value`, then `write_into_document`, reparse, and the value is still there. | M |
| **S2** #1704 split `src/legacy/App.tsx` (**module-level part done** on `claude/cloud-editor-s2`, `1d847ba`, `f4e53ed`, `131e73a`, `6f520e4`: the helpers above the component move to `src/legacy/app/{bytes,paths,dialogDrafts,viewState,layout,shortcuts,inputParsing}.ts`, 9,072 to 8,597 lines. The `App` component body stays: 39 tests outside `src/legacy` read `App.tsx` as text and pin its state lines, callbacks, dialog JSX ids and labels, so moving it means editing those tests, which is outside this slice. Checks: typecheck, lint and build green; `legacy-shell-fenced.mjs` OK; full vitest 92 failed of 8,964 before and after, same set; the `?legacy` page renders an identical DOM and screenshot to `claude/cloud-editor-s14`. `tests/legacy*` matches no file, so that command exits 1 on both branches; the 51 tests that name the legacy shell were run instead) | `src/legacy/**` only | `npm run typecheck && npm run lint && npx vitest run tests/legacy*`, with no change to the `?legacy` journeys | L |
| **S3** #1705 split `pdf_engine.rs` (after the release, because it conflicts with S8) | `src-tauri/src/pdf_engine.rs` into `src-tauri/src/pdf_engine/*.rs` | `cargo test` count unchanged, clippy clean, no public `OpenDocument` signature change | L |
| **S4** #1706 eslint-disable ratchet (**done** on `claude/cloud-editor-s8`, `68d734a`) | new `scripts/quality/eslint-disable-ratchet.mjs`, new `scripts/quality/eslint-disable.baseline.json`, new `tests/eslint-disable-ratchet.test.ts`, `package.json` (`lint` script) | The test fails when an `eslint-disable` is added to `src/` without lowering the baseline, and passes at 73 | S |
| **S5** #1711/#1712 pin `v1.7.0` and rerun goldens (OWNER/private runner) | `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `.github/workflows/axes-nightly.yml`, `.github/workflows/ui-walk.yml`, private `src-tauri/tests/golden/{baseline.tsv,pdfa-baseline.tsv,MANIFEST.json}` | `grep -c 78a52493 src-tauri/Cargo.toml` returns 0. Full `cargo test` on the private corpus is green. `tests/sdk-pin-guard.test.ts` is green in the private tree. | M |
| **S6** #1044 Linux packaging (**done** on `claude/cloud-editor-s6`, `23992d6`; OWNER: updater key for the Linux `.sig`, and whether Linux goes into `latest.json`) | `src-tauri/tauri.conf.json` (`bundle.linux` only), new `packaging/linux/**`, `docs/CI_DESKTOP_PLATFORMS.md` | `npm run tauri build -- --bundles deb,appimage` on Ubuntu 24.04 produces both, and the AppImage opens a PDF | M |
| **S7** #1023 quality suite: measure open/render and Office export (**done** on `claude/cloud-editor-s7`, `2c58c4e` and `652c700`; floor still to be blessed: OWNER) | `scripts/quality/suite/**`, `docs/QUALITY_ROUNDS.md`; also the step list in `scripts/quality/release_suite.sh`, new `tests/release-suite/axes.test.ts` and four probe files in `tests/fixtures/release-suite/good/probes/` | `bash scripts/quality/release_suite.sh` emits open/render and export axes with a baseline | L |
| **S8** name the PKCS#12 failure in the Sign panel (**done** on `claude/cloud-editor-s8`, `9bd132f`; new keys `editorV3.esign.signWrongPassword` and `signCertificateUnusable` in all 27 locales, helper `src/viewer/v3/signFailure.ts`) | `src-tauri/src/pdf_engine.rs` (the `sign` path only), `src/i18n/**` sign strings, the Sign panel component | A new Rust test: a p12 with an unsupported MAC returns the engine's reason, not "Failed to load PKCS#12 certificate". A wrong password still says wrong password. | S |
| **S9** Select All and Copy from the native Edit menu (#4295 follow-up) (**done** on `claude/cloud-editor-s9`, `9551016`; manual macOS check is an **OWNER** step, section 4 step 6) | `src-tauri/src/lib.rs` (menu at line 3625: a custom item that emits an event in place of `PredefinedMenuItem::select_all`/`copy`), `src/viewer/hooks/useKeyboardShortcuts.ts` (listen to that event) | A hook test: the menu event followed by copy calls `copyDocumentText`. A manual macOS check: Edit > Select All followed by Edit > Copy pastes every page. | S |
| **S10** visual whole-document selection and a floating toolbar on any page (#4295/#4296 polish) (**done** on `claude/cloud-editor-s15`, `ec81121`) | `src/viewer/components/TextLayer.tsx`, new `src/viewer/text/wholeDocumentSelection.ts`, `src/viewer/hooks/useKeyboardShortcuts.ts` (the Select All flag moves to the new module, so this touches S9's file), `src/styles/viewer-v3.css`, the e2e harness | After Cmd+A, every mounted page shows the selection highlight. A selection on a non-current page keeps its copy toolbar. | M |
| **S11** report the real SDK version (**done** on `claude/cloud-editor-s9`, `dbc97a2`) | `src/core/capabilities/profiles.ts`, a new tauri command in `src-tauri/src/sdk_version.rs` (register in `lib.rs`, so it conflicts with S9 on `lib.rs`; land S9 first) | A vitest case: the profile's `engineVersion` comes from the backend and equals the `pdf-engine` version in Cargo.lock | S |
| **S12** rustfmt config and format pass | new `src-tauri/rustfmt.toml`, then `cargo fmt` over `src-tauri/**/*.rs` (touches everything, so run it last, after all other slices) | `cargo fmt --check` exits 0 and `cargo test` is unchanged | S |
| **S14** #1046 rest: form fields and links on rotated or cropped pages (**done** on `claude/cloud-editor-s14`, `6da672d` and `08f8563`) | `src-tauri/src/pdf_engine.rs` (`PageInfo`), the page model and its Tauri mapping, new `src/viewer/geometry/pageSpace.ts`, `FormOverlay.tsx`, `LinkOverlay.tsx`, `ViewerApp.tsx` | Overlays sit on the widget on a page with `/Rotate` 90, 180 or 270 and on a page whose CropBox does not start at the origin | M |
| **S15** the other overlays on rotated or cropped pages (**done** on `claude/cloud-editor-s15`, `639db31`) | `TextLayer.tsx`, `AnnotationOverlay.tsx`, `ObjectSelectionOverlay.tsx`, `PageCanvas.tsx` (pointer to user space), `FormOverlay.tsx` (turn the field text), `pageSpace.ts`, `TauriQueryEngine.ts` and `model.ts` (spans turned at ingest), `ViewerApp.tsx`; `textHoverHitTest.ts` needed no change, because the spans are in text space | The pageSpace table extended to text spans, a highlight and a click on a rotated and a cropped page; first check which space the engine's text spans are in | M |
| **S13** version bump and release notes | `package.json`, `src-tauri/Cargo.toml` (`version` only), `src-tauri/tauri.conf.json` (`version`), new `docs/release-notes/<version>.md` | The versions agree, and the release notes list 4295, 4296, 1139, J-77 and the SDK 1.7 changes | S |

## 4. Release checklist

Run these in order. Steps marked **OWNER** need credentials, hardware or a
decision that a cloud job does not have.

0. **OWNER**: review `claude/cloud-editor-integration` merge by merge (table at
   the top) and decide whether it replaces `claude/cloud-editor-170-prep` as
   the release candidate. Nothing has been merged into `main`. Then review
   `claude/cloud-editor-s14` on top of it, and `claude/cloud-editor-s15` on top
   of that.

1. **OWNER**: SDK 1.7.0 is tagged `v1.7.0` on `pdfluent/engine`. The tag is
   reachable from the GitLab mirror, because the CI runner fetches the engine
   through it.
2. Slice S5: replace every `rev = "78a52493..."` in `src-tauri/Cargo.toml`
   with the tag (or the tag's sha), run `cargo update -p pdf-engine`, and move
   `XFA_SDK_REV` in both workflows. Delete the TODO block above the pin.
3. Confirm S1 is fixed in the tagged SDK. `xfa_fill_release` must be green on
   the full corpus. **If it is not, do not release.**
4. **OWNER/private runner**: rerun the goldens (`golden_roundtrip`,
   `golden_pdfa`, `golden_axes`, `perf_text_paths`,
   `signed_documents_are_refused`, `usage_rights_are_invalidated`). Bless
   `baseline.tsv` and `pdfa-baseline.tsv` only for differences that are
   explained.
5. Run the checks: `npm ci && npm run typecheck && npm run lint && npm run build && npx vitest run`,
   then `cargo clippy --all-targets -- -D warnings && cargo test` in
   `src-tauri`, then `npm run test:e2e:smoke` and the journeys.
6. Manual checks on macOS and Windows:
   - Cmd/Ctrl+A then Cmd/Ctrl+C on a 10-page PDF pastes all 10 pages (#4295).
   - Select text, scroll two pages and back, and the selection is still there (#4296).
   - Watermark "CONFIDENTIAL" on A4 and on Letter is centred and complete.
   - Sign with an OpenSSL 3 default `.p12` (#1139).
   - Add PDF, then undo: no `list_page_images` toast (#1290).
   - Organize, select pages, export the selection: the save dialog opens and the file is written (#1143).
   - Open a form in Edit or Review mode: no form bar; back in Read mode the bar and the fields are there (#1046).
   - Drag a selection from one page into the next without visiting the second page first: both pages' text is selected (#4296).
   - S9: Edit > Select All then Edit > Copy on a 10-page PDF pastes all 10 pages; Cmd+C and Edit > Copy inside a form field still copy the field's selected text.
   - S14: open a form whose pages are rotated (90, 180, 270) or cropped; each field's input and each link sits on its widget, and the rotated pages are not stretched.
   - S15: on a rotated and on a cropped page, select text (the selection lies on the rendered text), highlight it from the toolbar (the highlight lands on that text), click an existing annotation, draw a rectangle; type in a form field on a rotated page (the text reads along the field).
   - S10: Cmd/Ctrl+A on a 10-page PDF, scroll to the end: every page shows the selection; a click clears it. Select text, scroll it out of the render window and back: the selection and its toolbar are both there.
   - Fill an XFA form, save, reopen, and the value is still there.
7. Claims: update `docs/SHIPPED.json`, the store listing (`docs/app-store-metadata.md`,
   `tests/store-listing-truth.test.ts`) and any SDK version claim (S11). Do not
   claim anything that a test did not measure.
8. Slice S13: version bump and release notes.
9. **OWNER**: macOS build with Developer ID signing, then notarisation
   (`notarytool submit --wait`), then `stapler staple`. Gatekeeper check on a
   clean machine.
10. **OWNER**: Mac App Store package (`tauri.mas.conf.json`, MAS
    entitlements) submitted for review.
11. **OWNER**: Windows build signed with the code-signing certificate
    (`npm run release:windows`), MSI/NSIS SmartScreen check, Microsoft Store
    submission. 1.1.2 shipped without the Store update.
12. **OWNER**: updater. Sign the update bundles with the updater key, publish
    `latest.json` (1.1.2 shipped without it), and verify that 1.1.2 offers the
    update.
    Linux (S6) is not in it unless the owner decides so; a Linux build needs
    `TAURI_SIGNING_PRIVATE_KEY` set to exit 0 (see `packaging/linux/README.md`).
13. **OWNER**: `npm run publish:release`, then publish the editor source to
    `pdfluent/pdfluent`, as was done for 1.1.1 and 1.1.2.
