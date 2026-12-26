# Google Drive for Paste3000

## Device sync

Use **Device sync → Google Drive** with a registered Google Desktop OAuth client in a project with Drive API access. Use the same client and account on both devices. Enter the desktop client ID and its client secret if required. Approve access through the system browser. Paste3000 requests only the drive.appdata scope. The client validates the loopback callback, state and PKCE exchange. It uses the application-specific Drive area and reads only the permission ID from the account metadata to isolate local queues.

Access and refresh tokens are held in memory until disconnect or exit. The client refreshes shortly before expiry. If consent is revoked, disconnect and authorize again. Disconnecting locally does not revoke the grant on Google's site. Credentials should never be pasted into issue reports, logs or chat.

Each incremental transfer has a separate marker and device sequence. Before the first create, Paste3000 saves a reserved Google file ID in the encrypted journal. When a request is interrupted, it checks the remote data and reuses the same ID. Ambiguous names and incomplete searches never select an arbitrary file.

## Manual snapshots

The original one-shot form accepts only a current, explicitly authorized token for drive.appdata. It never starts a background transfer.
The adapter cannot independently verify the scope or client that issued a
manually supplied bearer token; its own requests are restricted to the hidden
application data space. A token issued to a different registered client cannot
access the same hidden app data. No token or refresh token is persisted.

- The native adapter accepts only a canonical UUID snapshot ID, not URLs, Drive
  file IDs, or paths. It creates a new encrypted object in `appDataFolder` with
  a fixed MIME type and private application marker.
- The exact-name lookup is restricted to the app-data space, marker and
  immutable name. Download accepts the file ID only from that lookup; rejects
  ambiguous or paginated results, objects outside the space, missing marker,
  invalid metadata and objects exceeding the envelope limit.
- No update, overwrite, delete, broad listing, arbitrary provider path, retries,
  or background network activity. Drive permits duplicate names; the preflight
  absence check and create operation are not atomic across devices. After
  creating, the adapter repeats the exact lookup and requires one complete,
  unambiguous result with the newly returned file ID and expected size.
  Incomplete searches, duplicate/paginated results, missing objects and
  mismatched IDs are conflicts/uncertain outcomes; do not retry automatically,
  and never delete either remote object. A competing create may occur after
  this check, so future imports still reject ambiguous results. The lookup's
  `'appDataFolder' in parents` syntax is explicitly documented in the Drive
  search guide linked below; live authorization and provider behavior remain
  unverified. Syntax/metadata checks are not decryption; authentication and
  import review are enforced by the shared snapshot core.
- For these one-shot snapshots the only Google endpoints are `www.googleapis.com` official Drive v3 file
  and upload resources, used by the shared HTTPS/no-proxy/no-redirect client.
  The Authorization header is marked sensitive, and failures do not include
  the response body or access token. The UI must never persist the credential.

## Official references

- [Pre-generated file IDs](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/generateIds)
- [Application-specific data](https://developers.google.com/workspace/drive/api/guides/appdata)
- [Multipart uploads](https://developers.google.com/workspace/drive/api/guides/manage-uploads)
- [Drive file searches](https://developers.google.com/workspace/drive/api/guides/search-files)
- [Native app OAuth](https://developers.google.com/identity/protocols/oauth2/native-app)
