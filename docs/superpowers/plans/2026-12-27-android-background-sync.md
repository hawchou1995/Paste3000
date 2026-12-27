# Paste3000 Android background sync implementation plan

**Goal** Transfer reviewed encrypted batches while the phone UI is closed, including after loss of connectivity and process restart. Keep the existing manual snapshot path.

**Spec** [Device sync](../../encrypted-sync.md). Use persisted Android JobScheduler work for one-off transfers and periodic checks instead of an Activity timer. No continuous foreground service or Android background clipboard reads. Android may defer execution in Doze, under battery restrictions or after a force-stop.

**Platform** Android API 26–35, Java 8, Rust JNI, Android Keystore, HTTPS. Keep the package ID and update certificate. Desktop remains Tauri by default.

## Global constraints

Only exchange explicitly approved plain text. Keep per-batch limits of 8 items and 512 UTF-8 bytes, 64 pending sends and up to 16 paired senders. Use the Core delta name and authenticated envelope. No plaintext jobs, logs, device data in test results or credentials in source. No cloud writes without the user's configuration and opt-in.

## Review focus

A killed process must resume the exact ciphertext and reserved Drive ID. A different destination must not receive the old queue. Stop and pause must not start new requests. No import before review. No transfer when local state cannot be authenticated.

## 1. Protocol and destinations

- [ ] Run the JVM and JNI compatibility tests against the current snapshot-only bridge. Add DeltaCodec and delta.rs and check actual desktop-compatible delta round trips, mismatched device, sequence, secret and tampering.
- [ ] Implement SyncTransport.get, reserve and create in HttpObjects and DriveObjects. Verify conditional creation, exact reads, authenticated Drive identity, conflict rejection and no redirects with offline tests.

## 2. Restart and review

- [ ] Test SyncQueue and DeviceSync on synthetic batches, process recreation, lost receipts, bad data and out-of-order delivery. Seal before enqueue, commit before write and remove only after byte equality. Store the bounded state with SyncVault in private storage.
- [ ] Test persisted one-off and periodic jobs, cancellation, single-flight behavior, activity-independent operation and network constraints. Connect SyncJob to the queue with an Android Keystore key. Add bilingual configuration, pairing, explicit send, review and pause controls in MainActivity.

## 3. Delivery

- [ ] Run android/test_share.py, android/test_job.py, offline Java/Rust contracts and the signed APK verifier. Check the new APK upgrades the previous test build. Keep both desktop and Android artifacts tied to the same reviewed feature commit.
- [ ] Exercise background processing in an isolated Android guest with synthetic data. Run independent code review and tests, Windows CI, offline report and project Wiki update. Document any device-only gaps.
