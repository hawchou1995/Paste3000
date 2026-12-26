# Paste3000 alpha.26 Implementation Plan

> **For agentic workers:** Use subagent-driven-development or executing-plans for the assigned scope.

**Goal**  Deliver an explicit Windows Slint resident host, preserve the Tauri default and exchange portable text snapshots with an Android companion.

**Architecture**  Keep the disposable guest opt-in and isolated. Use one exclusive, dedicated store for the Windows native process. Reuse the Rust Core history, settings policy and authenticated snapshot format. Android delegates file location to the user through the system picker.

**Tech Stack**  Rust 1.96, SQLite, Slint 1.19, Java 17, Android SDK 35 and NDK 27.

**Spec**  [Native convergence roadmap](../../native-convergence-roadmap.md)

## Global Constraints

Keep existing migrations byte-identical. No automatic launch or application profile fallback. Run clipboard, hotkey and GUI tests only on disposable hosted Windows. Keep real accounts and private data out of tests and logs. Compile Android for API 26 or later. Do not publish.

## Review Focus

- A second process must fail before opening a writable pool.
- Loss of focus cancels the pending target.
- Startup timing includes the full seed and the first hotkey.
- An unreadable store or bad settings file must stop startup.
- Invalid or oversize snapshots must not become visible.

### 1. Cold start and first activation

- [ ] In `native_seed.rs` compare 10,000 records with the reference query cases, including FTS. Batch inserts in `native_fixture.rs` without changing transactions or indices.
- [ ] In `interaction/resident.rs` test the first foreground transition and lost focus, then reuse prepared hidden resources. Run the 30-round Windows contract plus one cancellation. Compare first wake with 100 ms and seeded frame with 500 ms.

### 2. Explicit native process

- [ ] Test exclusive storage, restart, preference reload, invalid paths, private content and stale choices in `src/desktop`. Connect the Slint panel to Core and the platform worker. No capture until explicitly enabled.
- [ ] Run locked offline tests and a disposable Windows synthetic integration check including shutdown and reopening. Confirm the default app remains Tauri.

### 3. Android interoperability

- [ ] Save a synthetic legacy snapshot and test it via the JNI bridge in both directions. Check rejected password, corrupted input, oversize and sensitive content. Move the transport-independent codec to Core without changing its header.
- [ ] Use `android/build.py` to package three architectures. Verify signers, application ID, API level, ABI, shared library alignment and no network permission.

### 4. Acceptance

- [ ] Run an independent review, offline test runner and both Windows workflows for the precise feature commit. Recompute metrics from artifacts. Publish only the local HTML and update the project Wiki with limitations and evidence.
