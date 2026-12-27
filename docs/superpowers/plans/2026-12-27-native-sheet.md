# Paste3000 alpha.28 Implementation Plan

> **For agentic workers:** Use subagent-driven-development for assigned tasks. Integration and CI are coordinated in one worktree.

**Goal:** Validate a separately installed Windows Slint host and preserve spreadsheet structure when copying a ruled table from a local image.

**Architecture:** Retain the Tauri default. Use Rust Core for geometry and safe serialization, the existing verified local image and OCR services for recognition, and the same clipboard writer for the application and the Windows acceptance runner.

**Tech Stack:** Rust, Slint, WinRT OCR, Tauri, NSIS, PowerShell and LibreOffice Calc.

**Spec:** [Native roadmap](../../native-convergence-roadmap.md) and [image selection plan](2026-12-25-image-text-selection.md).

## Global Constraints

Only disposable Windows runners use the clipboard, installers, real input and OCR fixtures. No personal profile, credential, cloud quota, default host change or publishing. Preserve the 0.5.2 upgrade and recovery tests. Keep native and fallback profiles separate.

## Review Focus

- The previous capture generation must not write after a pause.
- Focus loss during composition must not send a paste to an unrelated window.
- Missing separators or ambiguous geometry must not be presented as verified table structure.
- Blank cells, a three-column heading, formula-like strings and stale images must be handled without shifting data or changing the source.
- An installer must never overwrite the fallback host or delete unrelated files during uninstall.

### Desktop and installer

- [ ] Add regression tests for queued capture and focus transitions under experiments/native-slint-readonly/src/desktop, then implement and run locked native tests.
- [ ] In scripts/native-installer build and verify a separate user installation and shortcut with --desktop. Exercise install, upgrade, hash check and safe removal in the Windows guest.
- [ ] Drive the installed search box with scripts/slint-desktop-acceptance. Report preedit, candidates, commit and refocus separately. Missing evidence is not a pass.

### Image selection and spreadsheet export

- [ ] Test ruled_table(&Recognition, &[u8]) -> Option<Table> in crates/paste-core/tests/ocr_table_contract.rs with a three-column invoice. Require explicit empty cells and a colspan of three, or fall back to approximate text. Run locked core contracts.
- [ ] Test the explicit native-only command and refuse stale images. Provide HTML table and protected plain text together. Keep standalone positioned HTML, user-selected copying, annotations, and approximate text separate.
- [ ] Run scripts/ocr-sheet-guest against the actual application using an isolated PNG and a real Calc paste. Record source digest, recognition and placement independently, including blank cells and the merged heading.

### Acceptance

- [ ] Run targeted independent review and tests, then both CI workflows on one commit. Verify package metadata and hashes. Keep the fallback install and synthetic 0.5.2 upgrade cycle, report any gaps in the HTML and project Wiki.
