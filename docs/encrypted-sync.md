# Paste3000 encrypted sync

Preferences → Sync offers **Snapshots** for one-time transfers and **Device sync** for a reviewed, append-only stream. Tauri is the default application. The Slint guest uses a synthetic journal without cloud access.

## Pair two devices

1. Choose the same service, location and a separate passphrase of 12–128 UTF-8 bytes on both devices. Use a long random passphrase. If you lose it, queued data cannot be decrypted. Opening a local queue does not establish successful connectivity.
2. For WebDAV, enter a canonical HTTPS folder URL and a dedicated username and app password. Create the folder first. For S3, use an HTTPS path-style endpoint, bucket, region and scoped access keys. Temporary access may also require a session token. Use a server that honors If-None-Match on object creation. For Google Drive, follow [desktop authorization](cloud-sync-drive.md).
3. Enter the other device's ID on each side and approve it. Pairing selects streams to receive. It does not issue or revoke service access. Removing a peer clears its local inbox and retains its position. Anyone with both the cloud credentials and passphrase can read the corresponding objects. To cut off a former user, change service access and start with a new location and passphrase.
4. Load a visible group, preview eligible text and choose up to eight rows of 512 bytes each. Confirm the destination and exact text before queuing. No automatic history scan runs. **Sync now** attempts one queued send and checks the next object for each paired peer. **Scheduled sync** repeats after a minute while connected. The timer starts disabled. Closing the settings window does not stop an enabled timer. Disconnecting, switching storage, importing a backup or exiting stops the session. Use **Refresh status** to see the latest counts.
5. Review incoming batches and explicitly confirm import. The native confirmation shows each text and the destination group. Imports append and skip duplicates. Existing items, edits, images, files and deletions are not replicated.

## Offline and conflict behavior

- The encrypted journal in the active profile's state directory holds at most 64 outgoing batches and one review per trusted sender. Up to 16 peer identities are retained. Reconnect with the same destination, account and passphrase after restarting. A changed WebDAV username, S3 key ID or Google client/account selects a separate journal. Credentials and the passphrase are never written to that journal.
- Wire objects are named p3-DEVICE-SEQUENCE.p3delta. The service can see the device ID, sequence, size and request timing. Each encrypted object authenticates its identity. WebDAV and S3 use conditional creation. Drive uses a reserved ID. Receipts require an exact readback, including after an interrupted write. A mismatch stops the timer without replacing remote data. Discard applies to an unsent head, including after a failed lookup or a rejected privacy check before its first upload. Once a write has been attempted the batch must first be reconciled with that destination.
- The client revalidates selected rows and privacy filters before upload. Ineligible items stop transfer. No new sequence is assigned to an unprepared discarded item. Restoring connectivity retries the same prepared ciphertext. No cloud service is contacted at startup.
- The stream format uses an authenticated PASTE3000DELTA1 envelope and a separate PASTE3000QUEUE1 journal with destination binding. Both use Argon2id and XChaCha20-Poly1305 with fresh nonces. Snapshot files retain their original format.

## Manual snapshots

### Snapshot scope and privacy

- The Preferences sync dialog requires an explicit group and reviewed text selection before export. The native command re-reads current rows and rejects changes, hidden groups, known sensitive sources, recognized secrets, and rich content. At most eight plain-text items, 512 UTF-8 bytes each; no images, OCR, attachments, files, note metadata, source IDs, settings, API keys or browser session credentials.
- Each native transfer prompts for the exact reviewed texts and destination. The passphrase is separate from a provider credential (12–128 UTF-8 bytes, prefer a randomly generated long passphrase), and repeated for uploads; no passphrase or provider credentials are persisted to settings. Encryption/decryption belongs to a blocking worker, only on request; no client or timer at application startup.
- Envelope: ASCII magic PASTE3000SYNC1, 16-byte random salt, 24-byte random nonce, authenticated XChaCha20-Poly1305 ciphertext. Argon2id v19 uses 64 MiB, 3 iterations, parallelism 1; header authenticated as associated data. Limit is 64 KiB including header and tag. Plain, unsupported, tampered, oversized and wrong-passphrase snapshots fail closed.
- Restore decrypts locally, displays the exact texts and requires a separate native approval before appending to the user's selected visible group (or ungrouped). Deduplication and append run in a single transaction; duplicate rows are skipped unchanged including timestamps, counters, notes and flags. No overwrite, deletion, remote merge or OS clipboard change. Decrypted text is reviewed in the native confirmation; the frontend receives only counts and approval state.
- Secret detection is conservative, not a guarantee; do not select confidential work material, credentials or any information you must not transfer. Network services see ciphertext plus ordinary request metadata, never a decryption key.

### Snapshot transports

**Local encrypted file**: choose the destination with the native file dialog; new .paste3000sync file only, no overwrite. You can transfer this file with your existing approved cloud storage client. Restore only reads a regular, explicitly selected file of that extension. On the destination device, enter the same passphrase to review and append.

**WebDAV**: one-shot HTTPS only, dedicated app credential entered each time. Use a pre-existing folder and a unique object name paste3000-<UUID>.paste3000sync. The UI can append a new random filename to a valid folder URL. Upload uses PUT with If-None-Match: * and accepts only explicit new-object status 201. Download GET only. A standards-compliant server must honor the conditional header; don't reuse an existing path. No directory listing, DELETE, redirect, automatic retry, system proxy or browser authentication. Connect timeout 10 seconds; overall request timeout 30 seconds, response at most 64 KiB. Valid certificate required; never disable certificate verification. Private WebDAV deployments may require their own trusted certificate setup.

**AWS S3**: use an operation-specific, short-lived (maximum 15 minutes) presigned HTTPS object URL on official AWS S3 endpoints. The upload URL must sign the conditional creation header; download requires its own URL. The app does not issue URLs, store credentials, accept S3-compatible arbitrary endpoints, or retry automatically.

**Google Drive**: use a separately registered application-specific OAuth client and an explicit short-lived `drive.appdata` authorization. Same app and UUID on both devices. The direct transport is limited to appDataFolder and marked encrypted snapshots; the manual form takes a short-lived token. Device sync has a separate consent and refresh flow. Drive names are not atomically unique across devices; conflicting listings fail closed and the app never deletes remote files. See [provider details](cloud-sync-drive.md).



## References

- [WebDAV RFC 4918](https://www.rfc-editor.org/rfc/rfc4918)
- [Amazon S3 conditional writes](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html)
- [Google Drive application data folder](https://developers.google.com/workspace/drive/api/guides/appdata)
- [Google native OAuth authorization](https://developers.google.com/identity/protocols/oauth2/native-app)
- [ScriptCat cloud sync](https://github.com/scriptscat/scriptcat): GPLv3; design reference only, no code imported. Its provider race/conflict discussion informed append-only behavior.
- [Tampermonkey help, sync](https://www.tampermonkey.net/faq.php?ext=gcal&q=Q105&version=5.3.6216): design reference only.

## Verification

Native unit tests cover encryption roundtrip, tampering, wrong passphrase, unique ciphertext, size/secret rejection, file no-overwrite, URL restrictions, synthetic conditional PUT request preparation (no actual network), atomic append/deduplication. No actual cloud accounts or production clipboard data are used. Before enabling a direct integration for actual accounts, test the provider's immutable-write semantics with synthetic data in a disposable guest and verify consent, expiry, conflict and cancellation.
