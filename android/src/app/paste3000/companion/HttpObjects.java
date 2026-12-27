package app.paste3000.companion;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.net.URLConnection;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.time.DateTimeException;
import java.time.Instant;
import java.time.ZoneOffset;
import java.time.format.DateTimeFormatter;
import java.util.Base64;
import java.util.Map;
import java.util.TreeMap;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;
import javax.net.ssl.HttpsURLConnection;

/** Append-only HTTPS WebDAV / S3 SigV4 transport for encrypted Paste3000 deltas. */
final class HttpObjects implements SyncTransport {
    static final byte[] MAGIC = "PASTE3000DELTA1".getBytes(StandardCharsets.US_ASCII);
    static final int MAX_BYTES = 64 * 1024;
    private static final int MAX_URL = 2048;
    private static final int CONNECT_TIMEOUT_MS = 10000;
    private static final int READ_TIMEOUT_MS = 10000;
    private static final String INVALID_TARGET = "Invalid HTTPS sync endpoint, bucket, region, or credentials.";
    private static final String INVALID_NAME = "Invalid encrypted delta object name.";
    private static final String INVALID_PAYLOAD = "Delta upload requires the encrypted Paste3000 delta header within 64 KiB.";
    private static final String SIZE_ERROR = "Remote delta response exceeds the 64 KiB limit.";
    private static final String READ_ERROR = "Remote delta download returned an unexpected status.";
    private static final String CREATE_ERROR = "Remote did not confirm conditional creation of a new delta.";
    private static final DateTimeFormatter AMZ_FORMAT =
            DateTimeFormatter.ofPattern("yyyyMMdd'T'HHmmss'Z'").withZone(ZoneOffset.UTC);

    interface Connector {
        void open(String url, String method) throws IOException;
        void timeout(int connectMs, int readMs);
        void noRedirects();
        void header(String name, String value);
        void fixedLength(int length);
        OutputStream output() throws IOException;
        int status() throws IOException;
        long contentLength();
        InputStream input() throws IOException;
        void close();
    }

    private static final class NetConnector implements Connector {
        private HttpsURLConnection connection;

        public void open(String url, String method) throws IOException {
            HttpsURLConnection https;
            try {
                URL parsed = new URL(url);
                if (!"https".equals(parsed.getProtocol())) throw new IOException(INVALID_TARGET);
                URLConnection raw = parsed.openConnection();
                if (!(raw instanceof HttpsURLConnection)) throw new IOException(INVALID_TARGET);
                https = (HttpsURLConnection) raw;
                https.setRequestMethod(method);
                https.setDoOutput("PUT".equals(method));
            } catch (IOException e) {
                throw new IOException(INVALID_TARGET);
            }
            connection = https;
        }

        public void timeout(int connectMs, int readMs) {
            connection.setConnectTimeout(connectMs);
            connection.setReadTimeout(readMs);
        }

        public void noRedirects() {
            connection.setInstanceFollowRedirects(false);
        }

        public void header(String name, String value) {
            connection.setRequestProperty(name, value);
        }

        public void fixedLength(int length) {
            connection.setFixedLengthStreamingMode(length);
        }

        public OutputStream output() throws IOException {
            return connection.getOutputStream();
        }

        public int status() throws IOException {
            return connection.getResponseCode();
        }

        public long contentLength() {
            return connection.getContentLengthLong();
        }

        public InputStream input() throws IOException {
            return connection.getInputStream();
        }

        public void close() {
            if (connection != null) connection.disconnect();
        }
    }

    static final class Target {
        final String authority;
        final String basePath;
        final String baseUrl;
        String id;

        Target(String authority, String basePath) {
            this.authority = authority;
            this.basePath = basePath;
            this.baseUrl = "https://" + authority + (basePath.isEmpty() ? "/" : basePath);
        }
    }

    private final Target target;
    private final String kind;
    private final String username;
    private final String password;
    private final String bucket;
    private final String region;
    private final String sessionToken;
    private final Connector connector;

    public HttpObjects(String kind, String endpoint, String username, String password,
            String bucket, String region, String sessionToken) throws IOException {
        this(kind, endpoint, username, password, bucket, region, sessionToken, new NetConnector());
    }

    HttpObjects(String kind, String endpoint, String username, String password,
            String bucket, String region, String sessionToken, Connector connector) throws IOException {
        Target parsed = parse(kind, endpoint, username, password, bucket, region, sessionToken);
        this.target = parsed;
        this.kind = kind;
        this.username = username;
        this.password = password;
        this.bucket = bucket;
        this.region = region;
        this.sessionToken = sessionToken == null || sessionToken.isEmpty() ? null : sessionToken;
        this.connector = connector;
    }

    /** Stable encrypted-config binding identifier covering kind, canonical address, account, bucket and region. */
    public static String validate(String kind, String endpoint, String username, String password,
            String bucket, String region, String sessionToken) throws IOException {
        return parse(kind, endpoint, username, password, bucket, region, sessionToken).id;
    }

    private static Target parse(String kind, String endpoint, String username, String password,
            String bucket, String region, String sessionToken) throws IOException {
        Target target = endpointUrl(endpoint);
        if ("webDav".equals(kind)) {
            if (username == null || username.isEmpty() || username.length() > 256
                    || username.trim().isEmpty() || username.indexOf(':') >= 0 || hasControl(username)
                    || password == null || password.isEmpty() || password.length() > 1024 || hasControl(password)
                    || isPresent(bucket) || isPresent(region) || isPresent(sessionToken)) {
                throw new IOException(INVALID_TARGET);
            }
            target.id = "webDav|" + target.baseUrl + "|" + percentEncode(username) + "||";
            return target;
        }
        if ("s3".equals(kind)) {
            if (!bucketValid(bucket) || !regionValid(region)
                    || username == null || username.isEmpty() || username.length() > 128 || !keyIdValid(username)
                    || password == null || password.isEmpty() || password.length() > 1024 || hasControl(password)
                    || !sessionTokenValid(sessionToken)) {
                throw new IOException(INVALID_TARGET);
            }
            target.id = "s3|" + target.baseUrl + "|" + percentEncode(username) + "|" + bucket + "|" + region;
            return target;
        }
        throw new IOException(INVALID_TARGET);
    }

    private static boolean isPresent(String s) {
        return s != null && !s.isEmpty();
    }

    private static boolean hasControl(String s) {
        for (int i = 0; i < s.length(); i++) {
            if (Character.isISOControl(s.charAt(i))) return true;
        }
        return false;
    }

    private static boolean bucketValid(String bucket) {
        if (bucket == null || bucket.length() < 3 || bucket.length() > 63) return false;
        String[] labels = bucket.split("\\.", -1);
        boolean ipv4 = labels.length == 4;
        for (String label : labels) {
            if (label.isEmpty()) return false;
            char first = label.charAt(0);
            char last = label.charAt(label.length() - 1);
            if (!(asciiLower(first) || asciiDigit(first)) || !(asciiLower(last) || asciiDigit(last))) return false;
            for (int i = 0; i < label.length(); i++) {
                char c = label.charAt(i);
                if (!(asciiLower(c) || asciiDigit(c) || c == '-')) return false;
            }
            if (ipv4 && (label.length() > 3 || (label.length() > 1 && first == '0')
                    || Integer.parseInt(label) > 255)) {
                ipv4 = false;
            }
        }
        return !ipv4;
    }

    private static boolean regionValid(String region) {
        if (region == null || region.isEmpty() || region.length() > 64) return false;
        char first = region.charAt(0);
        char last = region.charAt(region.length() - 1);
        if (!(asciiLower(first) || asciiDigit(first)) || !(asciiLower(last) || asciiDigit(last))) return false;
        for (int i = 0; i < region.length(); i++) {
            char c = region.charAt(i);
            if (!(asciiLower(c) || asciiDigit(c) || c == '-')) return false;
        }
        return true;
    }

    private static boolean keyIdValid(String keyId) {
        for (int i = 0; i < keyId.length(); i++) {
            char c = keyId.charAt(i);
            if (!((c >= 'A' && c <= 'Z') || asciiLower(c) || asciiDigit(c) || c == '-' || c == '_' || c == '.')) {
                return false;
            }
        }
        return true;
    }

    private static boolean sessionTokenValid(String token) {
        return token == null || token.isEmpty() || (token.length() <= 4096 && asciiVisible(token));
    }

    private static boolean asciiVisible(String s) {
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c < 0x21 || c > 0x7e) return false;
        }
        return true;
    }

    private static boolean asciiLower(char c) {
        return c >= 'a' && c <= 'z';
    }

    private static boolean asciiDigit(char c) {
        return c >= '0' && c <= '9';
    }

    private static boolean lowerHex(char c) {
        return asciiDigit(c) || (c >= 'a' && c <= 'f');
    }

    private static boolean unreserved(byte b) {
        return (b >= 'A' && b <= 'Z') || (b >= 'a' && b <= 'z') || asciiDigit((char) b)
                || b == '-' || b == '.' || b == '_' || b == '~';
    }

    /** Strict canonical HTTPS base URL with no userinfo, query, fragment, dot tricks or percent confusion. */
    static Target endpointUrl(String raw) throws IOException {
        if (raw == null || raw.isEmpty() || raw.length() > MAX_URL || !raw.startsWith("https://")) {
            throw new IOException(INVALID_TARGET);
        }
        for (int i = 0; i < raw.length(); i++) {
            char c = raw.charAt(i);
            if (c > 0x7f || Character.isWhitespace(c) || Character.isISOControl(c)
                    || c == '\\' || c == '?' || c == '#') {
                throw new IOException(INVALID_TARGET);
            }
        }
        String rest = raw.substring("https://".length());
        int slash = rest.indexOf('/');
        String rawAuthority = slash < 0 ? rest : rest.substring(0, slash);
        String rawPath = slash < 0 ? "/" : rest.substring(slash);
        if (rawAuthority.isEmpty() || rawAuthority.indexOf('@') >= 0) throw new IOException(INVALID_TARGET);

        String host;
        int port = -1;
        if (rawAuthority.charAt(0) == '[') {
            int close = rawAuthority.indexOf(']');
            if (close < 0 || !validIpv6(rawAuthority.substring(1, close))) throw new IOException(INVALID_TARGET);
            host = rawAuthority.substring(0, close + 1);
            String suffix = rawAuthority.substring(close + 1);
            if (!suffix.isEmpty()) {
                if (suffix.charAt(0) != ':') throw new IOException(INVALID_TARGET);
                port = parsePort(suffix.substring(1));
            }
        } else {
            int colon = rawAuthority.indexOf(':');
            host = colon < 0 ? rawAuthority : rawAuthority.substring(0, colon);
            if (colon >= 0) port = parsePort(rawAuthority.substring(colon + 1));
            if (!validHost(host)) throw new IOException(INVALID_TARGET);
        }
        String canonicalAuthority = host + (port > 0 && port != 443 ? ":" + port : "");
        if (!rawAuthority.equals(canonicalAuthority) && !rawAuthority.equals(host + ":443")) {
            throw new IOException(INVALID_TARGET);
        }
        return new Target(canonicalAuthority, canonicalBasePath(rawPath));
    }

    private static int parsePort(String text) throws IOException {
        if (text.isEmpty() || text.length() > 5 || text.charAt(0) == '0') throw new IOException(INVALID_TARGET);
        int port = 0;
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (!asciiDigit(c)) throw new IOException(INVALID_TARGET);
            port = port * 10 + (c - '0');
        }
        if (port < 1 || port > 65535) throw new IOException(INVALID_TARGET);
        return port;
    }

    private static boolean validHost(String host) {
        if (host.isEmpty() || host.length() > 253 || host.charAt(0) == '.'
                || host.charAt(host.length() - 1) == '.' || host.contains("..")) {
            return false;
        }
        boolean numeric = true;
        for (int i = 0; i < host.length(); i++) {
            char c = host.charAt(i);
            if (c == '.') continue;
            if (asciiDigit(c)) continue;
            numeric = false;
            if (!asciiLower(c) && c != '-') return false;
        }
        if (!numeric) return true;
        String[] parts = host.split("\\.", -1);
        if (parts.length != 4) return false;
        for (String part : parts) {
            if (part.isEmpty() || part.length() > 3 || (part.length() > 1 && part.charAt(0) == '0')
                    || Integer.parseInt(part) > 255) {
                return false;
            }
        }
        return true;
    }

    private static boolean validIpv6(String s) {
        if (s.length() < 2 || s.length() > 45 || !s.contains(":")) return false;
        int mark = s.indexOf("::");
        if (mark >= 0 && (s.contains(":::") || s.indexOf("::", mark + 2) >= 0)) return false;
        String[] halves = mark < 0 ? new String[] {s}
                : new String[] {s.substring(0, mark), s.substring(mark + 2)};
        int groups = 0;
        for (String half : halves) {
            if (half.isEmpty()) continue;
            for (String part : half.split(":", -1)) {
                if (part.isEmpty() || part.length() > 4) return false;
                for (int i = 0; i < part.length(); i++) {
                    if (!lowerHex(part.charAt(i))) return false;
                }
                groups++;
            }
        }
        return mark >= 0 ? groups < 8 : groups == 8;
    }

    private static String canonicalBasePath(String rawPath) throws IOException {
        if (!rawPath.startsWith("/") || rawPath.length() > 1024) throw new IOException(INVALID_TARGET);
        if (rawPath.equals("/")) return "";
        String trimmed = rawPath.endsWith("/") ? rawPath.substring(0, rawPath.length() - 1) : rawPath;
        StringBuilder base = new StringBuilder();
        for (String segment : trimmed.substring(1).split("/", -1)) {
            base.append('/').append(encodeSegment(decodeSegment(segment)));
        }
        return base.toString();
    }

    private static byte[] decodeSegment(String segment) throws IOException {
        if (segment.isEmpty()) throw new IOException(INVALID_TARGET);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        for (int i = 0; i < segment.length();) {
            byte b = (byte) segment.charAt(i);
            if (b == '%') {
                if (i + 2 >= segment.length()) throw new IOException(INVALID_TARGET);
                int hi = hexDigit(segment.charAt(i + 1));
                int lo = hexDigit(segment.charAt(i + 2));
                if (hi < 0 || lo < 0) throw new IOException(INVALID_TARGET);
                out.write((hi << 4) | lo);
                i += 3;
            } else if (unreserved(b)) {
                out.write(b);
                i++;
            } else {
                throw new IOException(INVALID_TARGET);
            }
        }
        return out.toByteArray();
    }

    private static int hexDigit(char c) {
        if (asciiDigit(c)) return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return -1;
    }

    private static String encodeSegment(byte[] bytes) throws IOException {
        if (bytes.length == 0 || (bytes.length == 1 && bytes[0] == '.')
                || (bytes.length == 2 && bytes[0] == '.' && bytes[1] == '.')) {
            throw new IOException(INVALID_TARGET);
        }
        final char[] hex = "0123456789ABCDEF".toCharArray();
        StringBuilder out = new StringBuilder();
        for (byte b : bytes) {
            int v = b & 0xff;
            if (v < 0x20 || v == 0x7f || v == '/' || v == '\\' || v == '%') throw new IOException(INVALID_TARGET);
            if (unreserved(b)) {
                out.append((char) b);
            } else {
                out.append('%').append(hex[v >> 4]).append(hex[v & 0x0f]);
            }
        }
        return out.toString();
    }

    private static String percentEncode(String s) {
        final char[] hex = "0123456789ABCDEF".toCharArray();
        byte[] bytes = s.getBytes(StandardCharsets.UTF_8);
        StringBuilder out = new StringBuilder();
        for (byte b : bytes) {
            if (unreserved(b)) {
                out.append((char) b);
            } else {
                int v = b & 0xff;
                out.append('%').append(hex[v >> 4]).append(hex[v & 0x0f]);
            }
        }
        return out.toString();
    }

    static String objectPath(Target target, String bucket, String name) throws IOException {
        if (!objectNameValid(name)) throw new IOException(INVALID_NAME);
        return target.basePath + "/" + (bucket == null ? "" : bucket + "/") + name;
    }

    static boolean objectNameValid(String name) {
        if (name == null || name.length() < 49 || name.length() > 68
                || !name.startsWith("p3-") || !name.endsWith(".p3delta")) {
            return false;
        }
        String rest = name.substring(3, name.length() - ".p3delta".length());
        int dash = rest.lastIndexOf('-');
        if (dash < 0) return false;
        String id = rest.substring(0, dash);
        String seq = rest.substring(dash + 1);
        if (id.length() != 36 || id.charAt(14) != '4') return false;
        char variant = id.charAt(19);
        if (variant != '8' && variant != '9' && variant != 'a' && variant != 'b') return false;
        for (int i = 0; i < 36; i++) {
            char c = id.charAt(i);
            if (i == 8 || i == 13 || i == 18 || i == 23) {
                if (c != '-') return false;
            } else if (!lowerHex(c)) {
                return false;
            }
        }
        if (seq.isEmpty() || seq.length() > 20 || seq.charAt(0) < '1' || seq.charAt(0) > '9') return false;
        for (int i = 0; i < seq.length(); i++) {
            if (!asciiDigit(seq.charAt(i))) return false;
        }
        return seq.length() < 20 || seq.compareTo("18446744073709551615") <= 0;
    }

    static boolean payloadValid(byte[] data) {
        if (data == null || data.length <= MAGIC.length || data.length > MAX_BYTES) return false;
        for (int i = 0; i < MAGIC.length; i++) {
            if (data[i] != MAGIC[i]) return false;
        }
        return true;
    }

    static String basicAuth(String username, String password) {
        return "Basic " + Base64.getEncoder().encodeToString(
                (username + ":" + password).getBytes(StandardCharsets.UTF_8));
    }

    static TreeMap<String, String> s3Headers(String authority, String region, String keyId, String secret,
            String token, String canonicalUri, String method, byte[] body, String amzDate) throws IOException {
        if (amzDate == null || amzDate.length() != 16 || !asciiVisible(amzDate)
                || canonicalUri == null || !canonicalUri.startsWith("/")) {
            throw new IOException(INVALID_TARGET);
        }
        String payloadHash = sha256Hex(body == null ? new byte[0] : body);
        TreeMap<String, String> headers = new TreeMap<String, String>();
        if (body != null) {
            headers.put("content-type", "application/octet-stream");
            headers.put("if-none-match", "*");
        }
        headers.put("host", authority);
        headers.put("x-amz-content-sha256", payloadHash);
        headers.put("x-amz-date", amzDate);
        if (token != null && !token.isEmpty()) headers.put("x-amz-security-token", token);

        StringBuilder signedHeaders = new StringBuilder();
        StringBuilder canonicalHeaders = new StringBuilder();
        for (Map.Entry<String, String> e : headers.entrySet()) {
            if (signedHeaders.length() > 0) signedHeaders.append(';');
            signedHeaders.append(e.getKey());
            canonicalHeaders.append(e.getKey()).append(':').append(e.getValue()).append('\n');
        }
        String canonicalRequest = method + "\n" + canonicalUri + "\n\n" + canonicalHeaders
                + "\n" + signedHeaders + "\n" + payloadHash;
        String date = amzDate.substring(0, 8);
        String scope = date + "/" + region + "/s3/aws4_request";
        String stringToSign = "AWS4-HMAC-SHA256\n" + amzDate + "\n" + scope + "\n"
                + sha256Hex(canonicalRequest.getBytes(StandardCharsets.UTF_8));
        byte[] signing = hmac(hmac(hmac(hmac(
                ("AWS4" + secret).getBytes(StandardCharsets.UTF_8), date), region), "s3"), "aws4_request");
        headers.put("authorization", "AWS4-HMAC-SHA256 Credential=" + keyId + "/" + scope
                + ", SignedHeaders=" + signedHeaders + ", Signature=" + hex(hmac(signing, stringToSign)));
        return headers;
    }

    private static byte[] hmac(byte[] key, String data) throws IOException {
        try {
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(key, "HmacSHA256"));
            return mac.doFinal(data.getBytes(StandardCharsets.UTF_8));
        } catch (GeneralSecurityException e) {
            throw new IOException(INVALID_TARGET);
        }
    }

    private static String sha256Hex(byte[] data) throws IOException {
        try {
            return hex(MessageDigest.getInstance("SHA-256").digest(data));
        } catch (GeneralSecurityException e) {
            throw new IOException(INVALID_TARGET);
        }
    }

    private static String hex(byte[] bytes) {
        final char[] digits = "0123456789abcdef".toCharArray();
        char[] out = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            int v = bytes[i] & 0xff;
            out[i * 2] = digits[v >> 4];
            out[i * 2 + 1] = digits[v & 0x0f];
        }
        return new String(out);
    }

    private Map<String, String> requestHeaders(String method, String canonicalUri, byte[] body) throws IOException {
        if (!"webDav".equals(kind)) {
            String amzDate;
            try {
                amzDate = AMZ_FORMAT.format(Instant.now());
            } catch (DateTimeException e) {
                throw new IOException(INVALID_TARGET);
            }
            return s3Headers(target.authority, region, username, password, sessionToken,
                    canonicalUri, method, body, amzDate);
        }
        TreeMap<String, String> headers = new TreeMap<String, String>();
        headers.put("Authorization", basicAuth(username, password));
        if (body != null) {
            headers.put("If-None-Match", "*");
            headers.put("Content-Type", "application/octet-stream");
        }
        return headers;
    }

    private void prepare(Connector c, String method, String path, Map<String, String> headers) throws IOException {
        c.open("https://" + target.authority + path, method);
        c.noRedirects();
        c.timeout(CONNECT_TIMEOUT_MS, READ_TIMEOUT_MS);
        for (Map.Entry<String, String> e : headers.entrySet()) {
            c.header(e.getKey(), e.getValue());
        }
    }

    public byte[] get(String name) throws IOException {
        String path = objectPath(target, "s3".equals(kind) ? bucket : null, name);
        Map<String, String> headers = requestHeaders("GET", path, null);
        Connector c = connector;
        try {
            prepare(c, "GET", path, headers);
            int status = c.status();
            if (status == 404) return null;
            if (status == 401 || status == 403) throw new Auth();
            if (status != 200) throw new IOException(READ_ERROR);
            return readBounded(c);
        } finally {
            c.close();
        }
    }

    public String reserve() throws IOException {
        return null;
    }

    public void create(String name, byte[] data, String id) throws IOException {
        if (id != null) throw new IOException(INVALID_TARGET);
        String path = objectPath(target, "s3".equals(kind) ? bucket : null, name);
        if (!payloadValid(data)) throw new IOException(INVALID_PAYLOAD);
        Map<String, String> headers = requestHeaders("PUT", path, data);
        Connector c = connector;
        try {
            prepare(c, "PUT", path, headers);
            c.fixedLength(data.length);
            OutputStream out = c.output();
            try {
                out.write(data);
            } finally {
                closeQuietly(out);
            }
            int status = c.status();
            if (status == 401 || status == 403) throw new Auth();
            if (status == 412 || status == 409) throw new Conflict();
            boolean created = "webDav".equals(kind) ? status == 201 : status == 200;
            if (!created) throw new IOException(CREATE_ERROR);
        } finally {
            c.close();
        }
    }

    private static byte[] readBounded(Connector c) throws IOException {
        if (c.contentLength() > MAX_BYTES) throw new IOException(SIZE_ERROR);
        InputStream in = c.input();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] chunk = new byte[8192];
        try {
            int count;
            while ((count = in.read(chunk)) >= 0) {
                if (count > MAX_BYTES - out.size()) throw new IOException(SIZE_ERROR);
                out.write(chunk, 0, count);
            }
        } finally {
            closeQuietly(in);
        }
        return out.toByteArray();
    }

    private static void closeQuietly(OutputStream out) {
        try {
            out.close();
        } catch (IOException ignored) {
            // Closing a request body must not replace the request's own result.
        }
    }

    private static void closeQuietly(InputStream in) {
        try {
            in.close();
        } catch (IOException ignored) {
            // Closing a response body must not replace the request's own result.
        }
    }
}
