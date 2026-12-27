package app.paste3000.companion;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Base64;
import java.util.UUID;
import javax.net.ssl.HttpsURLConnection;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Drive v3 app data. Only accepted operation on existing files is a bounded read. */
final class DriveObjects implements SyncTransport {
    interface Server {
        byte[] call(String path, String type, byte[] body, int limit) throws IOException;
    }
    private static final int META = 16 * 1024;
    private static final int ERROR_BYTES = 8 * 1024;
    private static final java.util.Set<String> RATE_LIMITS = new java.util.HashSet<>(java.util.Arrays.asList(
            "rateLimitExceeded", "userRateLimitExceeded", "dailyLimitExceeded",
            "sharingRateLimitExceeded", "dailyLimitExceededUnreg"));
    private static final java.util.Set<String> TEMP_QUOTAS = new java.util.HashSet<>(java.util.Arrays.asList(
            "quotaExceeded", "domainQuotaExceeded", "projectQuotaExceeded", "userQuotaExceeded"));
    private static final String FILES = "/drive/v3/files";
    private static final String FIELDS = "id,name,mimeType,size,spaces,appProperties,capabilities(canDownload)";
    private static final String MIME = "application/octet-stream";
    private final Server server;
    private final String account;

    static DriveObjects authorized(String token, String expected) throws IOException {
        return authorized(token, expected, new java.util.concurrent.atomic.AtomicBoolean(), null);
    }

    static DriveObjects authorized(String token, String expected, java.util.concurrent.atomic.AtomicBoolean stop) throws IOException {
        return authorized(token, expected, stop, null);
    }

    static DriveObjects authorized(String token, String expected, java.util.concurrent.atomic.AtomicBoolean stop,
            java.net.URLStreamHandler handler) throws IOException {
        if (token == null || !token.matches("[a-zA-Z0-9._~+/=-]{1,2048}")) throw new Auth();
        return new DriveObjects((path, type, body, limit) -> {
            if (stop.get()) throw new java.io.InterruptedIOException();
            URL url = handler == null ? new URL("https://www.googleapis.com" + path)
                    : new URL(null, "https://www.googleapis.com" + path, handler);
            HttpsURLConnection c = (HttpsURLConnection) url.openConnection();
            try {
                c.setInstanceFollowRedirects(false);
                c.setUseCaches(false);
                c.setConnectTimeout(10000);
                c.setReadTimeout(10000);
                c.setRequestProperty("Authorization", "Bearer " + token);
                if (body != null) {
                    c.setDoOutput(true);
                    c.setRequestMethod("POST");
                    c.setRequestProperty("Content-Type", type);
                    c.setFixedLengthStreamingMode(body.length);
                    try (OutputStream out = c.getOutputStream()) { out.write(body); }
                }
                int code = c.getResponseCode();
                if (code == 401) throw new Auth();
                if (code == 403) { if (transient403(c)) throw new IOException(); throw new Auth(); }
                if (code == 409 || code == 412) throw new Conflict();
                if (code != 200 && !(body != null && code == 201)) throw new IOException();
                if (c.getContentLengthLong() > limit) throw new Conflict();
                try (InputStream in = c.getInputStream()) {
                    ByteArrayOutputStream out = new ByteArrayOutputStream();
                    byte[] chunk = new byte[4096];
                    for (int n; (n = in.read(chunk)) != -1;) {
                        if (n > limit - out.size()) throw new Conflict();
                        out.write(chunk, 0, n);
                    }
                    return out.toByteArray();
                }
            } finally { c.disconnect(); }
        }, expected);
    }

    /** 403 stays Auth unless a bounded error body identifies a recoverable rate limit or temporary quota. */
    private static boolean transient403(HttpsURLConnection c) {
        InputStream in = c.getErrorStream();
        if (in == null) return false;
        try (InputStream src = in) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] chunk = new byte[4096];
            for (int n; (n = src.read(chunk)) != -1 && out.size() < ERROR_BYTES;) {
                out.write(chunk, 0, Math.min(n, ERROR_BYTES - out.size()));
            }
            JSONObject error = new JSONObject(new String(out.toByteArray(), StandardCharsets.UTF_8))
                    .optJSONObject("error");
            JSONArray errors = error == null ? null : error.optJSONArray("errors");
            if (errors == null) return false;
            for (int i = 0; i < errors.length(); i++) {
                JSONObject item = errors.optJSONObject(i);
                if (item == null) continue;
                String reason = item.optString("reason", "");
                if (RATE_LIMITS.contains(reason)) return true;
                if ("usageLimits".equals(item.optString("domain", "")) && TEMP_QUOTAS.contains(reason)) return true;
            }
            return false;
        } catch (IOException | JSONException ignored) { return false; }
    }

    DriveObjects(Server server, String expected) throws IOException {
        this.server = server;
        try {
            String id = json("/drive/v3/about?fields=user(permissionId)").getJSONObject("user").getString("permissionId");
            validId(id);
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(id.getBytes(StandardCharsets.UTF_8));
            account = "drive|" + Base64.getUrlEncoder().withoutPadding().encodeToString(digest);
            if (!expected.isEmpty() && !account.equals(expected)) throw new Auth();
        } catch (JSONException | java.security.NoSuchAlgorithmException invalid) { throw new Auth(); }
    }

    String account() { return account; }

    private static String validId(String id) throws IOException {
        if (id == null || !id.matches("[A-Za-z0-9_-]{1,256}")) throw new Conflict();
        return id;
    }

    private JSONObject json(String path) throws IOException, JSONException {
        return new JSONObject(new String(server.call(path, null, null, META), StandardCharsets.UTF_8));
    }

    public String reserve() throws IOException {
        try {
            JSONArray ids = json(FILES + "/generateIds?count=1&space=appDataFolder&type=files").getJSONArray("ids");
            if (ids.length() != 1) throw new Conflict();
            return validId(ids.getString(0));
        } catch (JSONException invalid) { throw new Conflict(); }
    }

    public byte[] get(String name) throws IOException {
        if (!HttpObjects.objectNameValid(name)) throw new Conflict();
        String query = "'appDataFolder' in parents and trashed = false and name = '" + name
                + "' and appProperties has { key='paste3000Format' and value='delta-v1' }";
        try {
            JSONObject listing = json(FILES + "?spaces=appDataFolder&pageSize=2&q=" + URLEncoder.encode(query, "UTF-8")
                    + "&fields=nextPageToken,incompleteSearch,files(" + FIELDS + ")");
            JSONArray files = listing.getJSONArray("files");
            if (listing.has("nextPageToken") || (listing.has("incompleteSearch") && listing.getBoolean("incompleteSearch"))
                    || files.length() > 1) throw new Conflict();
            if (files.length() == 0) return null;
            JSONObject file = files.getJSONObject(0);
            String id = validId(file.getString("id"));
            JSONArray spaces = file.getJSONArray("spaces");
            long size = Long.parseLong(file.getString("size"));
            if (!name.equals(file.getString("name")) || !MIME.equals(file.getString("mimeType"))
                    || spaces.length() != 1 || !"appDataFolder".equals(spaces.getString(0))
                    || !"delta-v1".equals(file.getJSONObject("appProperties").getString("paste3000Format"))
                    || !file.getJSONObject("capabilities").getBoolean("canDownload")
                    || size <= 0 || size > HttpObjects.MAX_BYTES) throw new Conflict();
            byte[] wire = server.call(FILES + "/" + id + "?alt=media", null, null, (int)size);
            if (wire.length != size || !HttpObjects.payloadValid(wire)) throw new Conflict();
            return wire;
        } catch (JSONException | NumberFormatException invalid) { throw new Conflict(); }
    }

    public void create(String name, byte[] data, String id) throws IOException {
        validId(id);
        if (!HttpObjects.objectNameValid(name) || !HttpObjects.payloadValid(data)) throw new Conflict();
        String boundary = "paste3000-" + UUID.randomUUID();
        try {
            JSONObject meta = new JSONObject().put("id", id).put("name", name).put("mimeType", MIME)
                    .put("parents", new JSONArray().put("appDataFolder"))
                    .put("appProperties", new JSONObject().put("paste3000Format", "delta-v1"));
            String prefix = "--" + boundary + "\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n" + meta
                    + "\r\n--" + boundary + "\r\nContent-Type: " + MIME + "\r\n\r\n";
            ByteArrayOutputStream body = new ByteArrayOutputStream();
            body.write(prefix.getBytes(StandardCharsets.UTF_8));
            body.write(data);
            body.write(("\r\n--" + boundary + "--\r\n").getBytes(StandardCharsets.US_ASCII));
            byte[] response = server.call("/upload" + FILES + "?uploadType=multipart&fields=id",
                    "multipart/related; boundary=" + boundary, body.toByteArray(), META);
            if (!id.equals(new JSONObject(new String(response, StandardCharsets.UTF_8)).getString("id"))) throw new Conflict();
        } catch (JSONException invalid) { throw new Conflict(); }
    }
}
