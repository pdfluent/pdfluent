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

## 1. Inventory

Classes:

- **blocker**: the editor cannot be released with this open.
- **should-fix**: fix it before the release if there is time, or put it in the
  release notes as a known issue.
- **later**: not tied to this release.

| Item | Class | Status | Commit | Reason |
|---|---|---|---|---|
| #4295 Select All selects only the current page | blocker | fixed (keyboard path) | `8a5fe65` | The basic edit command was visibly wrong. Cmd/Ctrl+A followed by Cmd/Ctrl+C now copies every page through the engine. The native menu path is still open (slice S9). |
| #4296 text selection disappears when scrolling | blocker | fixed | `7686aa1` | The basic edit interaction was visibly broken. Spans are now cached per page, per document and per page revision, and a page change no longer clears the selection. |
| SDK 1.7: XFA script ids are now qualified SOM paths | blocker | adapted | `370bad0` | Users would have seen `order[0].lines[0].total[0]` in the notice. It now shows `total`. |
| SDK 1.7: `time` crate below 0.3.48 fails to compile | blocker | adapted | `370bad0` | `pdfluent-lopdf` uses format-description v3. Cargo.lock now has `time` 0.3.55. |
| SDK 1.7: XFA fill does not persist on `xfa-bda32eb1_pdf_0008.pdf` | **blocker** | **open (engine)** | none | Data loss. `commit_xfa_field_value` reports `persisted_to_datasets = true`, but the value is empty in the model straight after the commit and after save and reopen. This happens on plain fields too (`incident.Page1.ncaReportNo`). It passes at the old pin `bd658c93d` and fails at `78a52493f`. The other two forms in `tests/xfa_fill_release.rs` pass. Suspects on the train are the datasets writeback commits `b7c46a851`, `a84542d14`, `6948e87da`, `065e8aa50` and `f9618e8ad`. Slice S1. |
| J-77 watermark runs off the page | should-fix | fixed | `eb2390d` | This was already wrong in 1.1.2 (identical bytes at both pins): `Position::Center` puts the start of the text at the page centre. SDK 1.7 text extraction clips at the page edge and reads `CONFIDENTI`, so the J-77 test failed. The text is now centred and fits on each page. |
| #1139 PKCS#12 from OpenSSL 3 defaults rejected | blocker | fixed by the SDK pin, test added | `39e1b25` | At the old pin the `p12` crate **panics** on the SHA-256 MAC. At rolling the file signs and the signature verifies (engine `cdd732e43` and `ca55e7809`). |
| #3686 content editor backwards removal bounds | should-fix | fixed by the SDK pin | `370bad0` | Engine `e3109b8c9` is in the pin. Nothing in the editor changes. |
| #725 typed signature font | later | already shipped | none | `signature_fonts.rs`, journey J-62. |
| #723 edit existing page images | later | already shipped | none | `page_images.rs`, journey J-45. |
| #1704 split `src/legacy/App.tsx` (9,072 lines) | later | open | none | The legacy shell sits behind `?legacy`. Shipping it costs no user-facing risk. Slice S2. |
| #1705 split `src-tauri/src/pdf_engine.rs` (about 9,550 lines) | later | open | none | A refactor right before a release only adds risk. It touches the same file as S1-adjacent and S8 work, so run it after the release. Slice S3. |
| #1706 eslint-disable ratchet (73 today: 69 exhaustive-deps, 2 no-explicit-any, 1 rules-of-hooks, 1 no-constant-condition) | later | open | none | No ratchet exists yet, and adding one changes no behaviour. Slice S4. |
| #1711 / #1712 SDK pin and goldens | blocker | prepared: pinned to rolling with a TODO | `370bad0` | The pin has to become `v1.7.0`, and the goldens have to be rerun on the full private corpus. Slice S5 (OWNER/private runner). |
| #1044 Linux packaging | later | open | none | The beta.6 platform scope says Linux is not release-gating. `latest.json` has no Linux entry. Slice S6. |
| #1023 quality suite | should-fix | open | none | Open/render and Office export are not measured (`docs/QUALITY_ROUNDS.md`, #451). Slice S7. |
| Signing error names no cause | should-fix | open | none | SDK 1.7 now names an unsupported PKCS#12 MAC. The editor still says "Failed to load PKCS#12 certificate". Slice S8. |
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

## 3. Remaining work as independent slices

The slices are file-disjoint unless a note says otherwise, so they can run as
parallel cloud jobs. Sizes: S is under 2 hours, M is half a day, L is one day
or more.

| Slice | Files | Acceptance test | Size |
|---|---|---|---|
| **S1** XFA datasets writeback regression (engine train, not this repo) | engine `crates/pdf-xfa/src/session.rs` and the datasets writeback module | `cargo test --test xfa_fill_release` in the editor on the full corpus: `xfa_fill_persists_on_a_second_unsigned_xfa_form` passes. Add an engine test on `crates/xfa-golden-tests/golden/bda32eb1_pdf_0008.pdf`: `set_value`, then `write_into_document`, reparse, and the value is still there. | M |
| **S2** #1704 split `src/legacy/App.tsx` | `src/legacy/**` only | `npm run typecheck && npm run lint && npx vitest run tests/legacy*`, with no change to the `?legacy` journeys | L |
| **S3** #1705 split `pdf_engine.rs` (after the release, because it conflicts with S8) | `src-tauri/src/pdf_engine.rs` into `src-tauri/src/pdf_engine/*.rs` | `cargo test` count unchanged, clippy clean, no public `OpenDocument` signature change | L |
| **S4** #1706 eslint-disable ratchet | new `scripts/quality/eslint-disable-ratchet.mjs`, new `scripts/quality/eslint-disable.baseline.json`, new `tests/eslint-disable-ratchet.test.ts`, `package.json` (`lint` script) | The test fails when an `eslint-disable` is added to `src/` without lowering the baseline, and passes at 73 | S |
| **S5** #1711/#1712 pin `v1.7.0` and rerun goldens (OWNER/private runner) | `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `.github/workflows/axes-nightly.yml`, `.github/workflows/ui-walk.yml`, private `src-tauri/tests/golden/{baseline.tsv,pdfa-baseline.tsv,MANIFEST.json}` | `grep -c 78a52493 src-tauri/Cargo.toml` returns 0. Full `cargo test` on the private corpus is green. `tests/sdk-pin-guard.test.ts` is green in the private tree. | M |
| **S6** #1044 Linux packaging | `src-tauri/tauri.conf.json` (`bundle.linux` only), new `packaging/linux/**`, `docs/CI_DESKTOP_PLATFORMS.md` | `npm run tauri build -- --bundles deb,appimage` on Ubuntu 24.04 produces both, and the AppImage opens a PDF | M |
| **S7** #1023 quality suite: measure open/render and Office export | `scripts/quality/suite/**`, `docs/QUALITY_ROUNDS.md` | `bash scripts/quality/release_suite.sh` emits open/render and export axes with a baseline | L |
| **S8** name the PKCS#12 failure in the Sign panel | `src-tauri/src/pdf_engine.rs` (the `sign` path only), `src/i18n/**` sign strings, the Sign panel component | A new Rust test: a p12 with an unsupported MAC returns the engine's reason, not "Failed to load PKCS#12 certificate". A wrong password still says wrong password. | S |
| **S9** Select All and Copy from the native Edit menu (#4295 follow-up) | `src-tauri/src/lib.rs` (menu at line 3625: a custom item that emits an event in place of `PredefinedMenuItem::select_all`/`copy`), `src/viewer/hooks/useKeyboardShortcuts.ts` (listen to that event) | A hook test: the menu event followed by copy calls `copyDocumentText`. A manual macOS check: Edit > Select All followed by Edit > Copy pastes every page. | S |
| **S10** visual whole-document selection and a floating toolbar on any page (#4295/#4296 polish) | `src/viewer/components/PageCanvas.tsx`, `src/viewer/components/TextLayer.tsx` | After Cmd+A, every mounted page shows the selection highlight. A selection on a non-current page keeps its copy toolbar. | M |
| **S11** report the real SDK version | `src/core/capabilities/profiles.ts`, a new tauri command in `src-tauri/src/sdk_version.rs` (register in `lib.rs`, so it conflicts with S9 on `lib.rs`; land S9 first) | A vitest case: the profile's `engineVersion` comes from the backend and equals the `pdf-engine` version in Cargo.lock | S |
| **S12** rustfmt config and format pass | new `src-tauri/rustfmt.toml`, then `cargo fmt` over `src-tauri/**/*.rs` (touches everything, so run it last, after all other slices) | `cargo fmt --check` exits 0 and `cargo test` is unchanged | S |
| **S13** version bump and release notes | `package.json`, `src-tauri/Cargo.toml` (`version` only), `src-tauri/tauri.conf.json` (`version`), new `docs/release-notes/<version>.md` | The versions agree, and the release notes list 4295, 4296, 1139, J-77 and the SDK 1.7 changes | S |

## 4. Release checklist

Run these in order. Steps marked **OWNER** need credentials, hardware or a
decision that a cloud job does not have.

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
13. **OWNER**: `npm run publish:release`, then publish the editor source to
    `pdfluent/pdfluent`, as was done for 1.1.1 and 1.1.2.
