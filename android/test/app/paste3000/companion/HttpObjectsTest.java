package app.paste3000.companion;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.TreeMap;

/** Offline JVM-only tests for HttpObjects; no network, credentials, GUI or clipboard access. */
public final class HttpObjectsTest {
    private static final String NAME = "p3-550e8400-e29b-41d4-a716-446655440000-7.p3delta";
    private static final String DAV = "https://dav.example.test:8443/remote.php/dav/files/u/deltas";
    private static final String S3 = "https://s3.example.test:9000/prefix";
    private static final String USER = "SENTINEL_USER";
    private static final String PASS = "SENTINEL_PASS";
    private static final String KEY_ID = "TESTKEYID00000001";
    private static final String SECRET = "test-only-secret-key/0123456789+ABCDEFG";
    private static final String TOKEN = "synthetic-session-token-123+/=";
    private static final String AMZ_DATE = "20231226T123456Z";
    private static final String MAGIC_TEXT = "PASTE3000DELTA1";

    interface Check {
        void run() throws Exception;
    }

    static final class Mock implements HttpObjects.Connector {
        String url;
        String method;
        final Map<String, String> headers = new LinkedHashMap<String, String>();
        int connectTimeout;
        int readTimeout;
        int fixedLength = -1;
        boolean followRedirects = true;
        boolean closed;
        int status;
        byte[] response = new byte[0];
        long contentLength = -1;
        final ByteArrayOutputStream sent = new ByteArrayOutputStream();

        public void open(String url, String method) {
            this.url = url;
            this.method = method;
        }

        public void timeout(int connectMs, int readMs) {
            connectTimeout = connectMs;
            readTimeout = readMs;
        }

        public void noRedirects() {
            followRedirects = false;
        }

        public void header(String name, String value) {
            headers.put(name, value);
        }

        public void fixedLength(int length) {
            fixedLength = length;
        }

        public OutputStream output() {
            return sent;
        }

        public int status() {
            return status;
        }

        public long contentLength() {
            return contentLength;
        }

        public InputStream input() {
            return new ByteArrayInputStream(response);
        }

        public void close() {
            closed = true;
        }
    }

    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    private static String header(Map<String, String> headers, String name) {
        for (Map.Entry<String, String> e : headers.entrySet()) {
            if (e.getKey().equalsIgnoreCase(name)) return e.getValue();
        }
        return null;
    }

    private static void expect(Class<? extends IOException> type, Check check) throws Exception {
        try {
            check.run();
        } catch (IOException e) {
            check(type.isInstance(e), "Expected " + type.getSimpleName() + " but got " + e.getClass().getSimpleName());
            return;
        }
        throw new AssertionError("Expected " + type.getSimpleName());
    }

    private static void expectIO(Check check) throws Exception {
        expect(IOException.class, check);
    }

    private static byte[] delta() {
        return (MAGIC_TEXT + "synthetic-ciphertext-bytes").getBytes(StandardCharsets.US_ASCII);
    }

    private static HttpObjects dav(Mock mock, String endpoint) throws IOException {
        return new HttpObjects("webDav", endpoint, USER, PASS, null, null, null, mock);
    }

    private static HttpObjects s3(Mock mock, String endpoint, String token) throws IOException {
        return new HttpObjects("s3", endpoint, KEY_ID, SECRET, "test-bucket", "us-east-1", token, mock);
    }

    private static void assertNoCredentials(String text) {
        for (String secret : new String[] {USER, PASS, KEY_ID, SECRET, TOKEN}) {
            check(!text.contains(secret), "Leaked credential in: " + text);
        }
    }

    private static void testValidateTargetAndPaths() throws Exception {
        String davId = HttpObjects.validate("webDav", DAV + "/", USER, PASS, null, null, null);
        check(davId.equals(HttpObjects.validate("webDav", DAV, USER, PASS, null, null, null)),
                "WebDAV target identifier must be canonical and stable");
        check(davId.contains("webDav") && davId.contains("https://dav.example.test:8443/remote.php/dav/files/u/deltas"),
                "WebDAV target should include kind and canonical address");
        check(davId.contains(USER), "WebDAV target should include account");
        assertNoCredentials(davId.replace(USER, ""));

        String s3Id = HttpObjects.validate("s3", S3 + "/", KEY_ID, SECRET, "test-bucket", "us-east-1", TOKEN);
        check(s3Id.equals(HttpObjects.validate("s3", S3, KEY_ID, SECRET, "test-bucket", "us-east-1", TOKEN)),
                "S3 target identifier must be canonical and stable");
        check(s3Id.contains("s3") && s3Id.contains("https://s3.example.test:9000/prefix")
                && s3Id.contains(KEY_ID) && s3Id.contains("test-bucket") && s3Id.contains("us-east-1"),
                "S3 target should include kind, canonical address, account, bucket and region");
        assertNoCredentials(s3Id.replace(KEY_ID, ""));
        check(!s3Id.contains(SECRET) && !s3Id.contains(TOKEN), "S3 target leaked secret or token");
        check(!s3Id.equals(davId), "Different targets must have different identifiers");

        HttpObjects.Target root = HttpObjects.endpointUrl("https://dav.example.test:443/");
        check(root.authority.equals("dav.example.test") && root.basePath.isEmpty()
                && root.baseUrl.equals("https://dav.example.test/"), "Default port must normalize");
        HttpObjects.Target escaped = HttpObjects.endpointUrl("https://dav.example.test/My%20Folder/");
        check(escaped.basePath.equals("/My%20Folder"), "Base path must be canonical percent-encoded");
        HttpObjects.Target v6 = HttpObjects.endpointUrl("https://[::1]:9000/dav");
        check(v6.authority.equals("[::1]:9000") && v6.basePath.equals("/dav"), "IPv6 authority must be canonical");

        check(HttpObjects.objectPath(root, null, NAME).equals("/" + NAME), "WebDAV object path");
        check(HttpObjects.objectPath(escaped, null, NAME).equals("/My%20Folder/" + NAME), "WebDAV nested object path");
        check(HttpObjects.objectPath(v6, "test-bucket", NAME).equals("/dav/test-bucket/" + NAME), "S3 path-style object path");
    }

    private static void testStrictUrlRejections() throws Exception {
        String[] bad = {
            "http://example.test/dav/",
            "HTTPS://example.test/dav/",
            "https://user:pw@example.test/dav/",
            "https://user@example.test/dav/",
            "https://example.test/dav/?token=x",
            "https://example.test/dav/?",
            "https://example.test/dav/#frag",
            "https://example.test:0/dav/",
            "https://example.test:99999/dav/",
            "https://example.test:0443/dav/",
            "https://EXAMPLE.test/dav/",
            "https://example.test/dav/ ",
            "https://example.test/dav\n/",
            "https://example.test/dav\t/",
            "https://example.test/dav\\evil/",
            "https://example.test/../dav/",
            "https://example.test/%2e%2e/dav/",
            "https://example.test/%2E%2E/dav/",
            "https://example.test/a/./b/",
            "https://example.test/a/../b/",
            "https://example.test//double/",
            "https://example.test/a//",
            "https://example.test/a%2fb/",
            "https://example.test/a%2Fb/",
            "https://example.test/a%5Cb/",
            "https://example.test/a%00b/",
            "https://example.test/a%1Fb/",
            "https://example.test/a%7Fb/",
            "https://example.test/a%25b/",
            "https://example.test/a%252Fb/",
            "https://example.test/%2e/b/",
            "https://%65xample.test/dav/",
            "https://127.000.000.001/dav/",
            "https:///dav/",
            "https://example.test/" + repeat("a", 2048),
            "not-a-url",
            ""
        };
        for (String endpoint : bad) {
            expectIO(() -> HttpObjects.endpointUrl(endpoint));
            expectIO(() -> HttpObjects.validate("webDav", endpoint, USER, PASS, null, null, null));
            expectIO(() -> HttpObjects.validate("s3", endpoint, KEY_ID, SECRET, "test-bucket", "us-east-1", null));
        }
        check(HttpObjects.endpointUrl("https://example.test:443/").baseUrl.equals("https://example.test/"),
                "Explicit default port accepted and normalized");
    }

    private static String repeat(String s, int n) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < n; i++) b.append(s);
        return b.toString();
    }

    private static void testNamesPayloadsAndCredentials() throws Exception {
        check(HttpObjects.objectNameValid(NAME), "Canonical v4 name accepted");
        check(HttpObjects.objectNameValid("p3-00000000-0000-4000-8000-000000000001-1.p3delta"), "Minimum seq");
        check(HttpObjects.objectNameValid(
                "p3-ffffffff-ffff-4fff-bfff-ffffffffffff-18446744073709551615.p3delta"), "Max u64 seq");
        String[] badNames = {
            "", "p3-", ".p3delta",
            "p3-550e8400-e29b-11d4-a716-446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-0716-446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-c716-446655440000-1.p3delta",
            "p3-550E8400-E29B-41D4-A716-446655440000-1.p3delta",
            "p3-550e8400e29b41d4a716446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-0.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-01.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-18446744073709551616.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta.bak",
            "../" + NAME, NAME + "?acl=public", NAME + "#frag"
        };
        for (String name : badNames) check(!HttpObjects.objectNameValid(name), "Accepted invalid name " + name);

        check(HttpObjects.payloadValid(delta()), "Delta payload accepted");
        check(HttpObjects.payloadValid(concat(HttpObjects.MAGIC, new byte[1])), "Minimum ciphertext accepted");
        check(HttpObjects.payloadValid(concat(HttpObjects.MAGIC, new byte[HttpObjects.MAX_BYTES - HttpObjects.MAGIC.length])),
                "Maximum payload accepted");
        check(!HttpObjects.payloadValid(HttpObjects.MAGIC), "Magic alone rejected");
        check(!HttpObjects.payloadValid("plain clipboard text".getBytes(StandardCharsets.UTF_8)), "Plaintext rejected");
        check(!HttpObjects.payloadValid(concat(HttpObjects.MAGIC,
                new byte[HttpObjects.MAX_BYTES - HttpObjects.MAGIC.length + 1])), "Oversize payload rejected");
        check(!HttpObjects.payloadValid(null), "Null payload rejected");

        expectIO(() -> HttpObjects.validate("webDav", DAV, "", PASS, null, null, null));
        expectIO(() -> HttpObjects.validate("webDav", DAV, "user:name", PASS, null, null, null));
        expectIO(() -> HttpObjects.validate("webDav", DAV, USER, "", null, null, null));
        expectIO(() -> HttpObjects.validate("webDav", DAV, USER, PASS, "extra", null, null));
        expectIO(() -> HttpObjects.validate("s3", S3, KEY_ID, SECRET, "192.168.0.1", "us-east-1", null));
        expectIO(() -> HttpObjects.validate("s3", S3, KEY_ID, SECRET, "test-bucket", "US-EAST-1", null));
        check(HttpObjects.validate("s3", S3, KEY_ID, SECRET, "test-bucket", "us-east-1", "")
                .equals(HttpObjects.validate("s3", S3, KEY_ID, SECRET, "test-bucket", "us-east-1", null)),
                "Empty session token must be equivalent to no token");
        Mock emptyToken = new Mock();
        emptyToken.status = 200;
        s3(emptyToken, S3, "").create(NAME, delta(), null);
        check(header(emptyToken.headers, "x-amz-security-token") == null,
                "Empty session token must not be sent");
        expectIO(() -> HttpObjects.validate("s3", S3, "bad key", SECRET, "test-bucket", "us-east-1", null));
        expectIO(() -> HttpObjects.validate("drive", DAV, USER, PASS, null, null, null));
        check(HttpObjects.basicAuth(USER, PASS).startsWith("Basic "), "Basic auth prefix");
    }

    private static byte[] concat(byte[] a, byte[] b) {
        byte[] out = Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, out, a.length, b.length);
        return out;
    }

    private static void testSigV4PublishedVectors() throws Exception {
        String uri = "/prefix/test-bucket/" + NAME;
        byte[] body = delta();
        String plain = "https://s3.example.test:9000/prefix";
        String credential = "AWS4-HMAC-SHA256 Credential=" + KEY_ID + "/20231226/us-east-1/s3/aws4_request";

        TreeMap<String, String> getPlain = HttpObjects.s3Headers(
                "s3.example.test:9000", "us-east-1", KEY_ID, SECRET, null, uri, "GET", null, AMZ_DATE);
        check(getPlain.toString().indexOf(SECRET) < 0, "Headers must not contain secret");
        check(getPlain.get("authorization").equals(credential
                + ", SignedHeaders=host;x-amz-content-sha256;x-amz-date"
                + ", Signature=a59aefa5157bcbd0cd78c4645f755ba6c11d2f836688967eeb107016cfcc2856"),
                "GET plain signature vector mismatch: " + getPlain.get("authorization"));
        check(getPlain.get("host").equals("s3.example.test:9000"), "Canonical host header");

        TreeMap<String, String> putPlain = HttpObjects.s3Headers(
                "s3.example.test:9000", "us-east-1", KEY_ID, SECRET, null, uri, "PUT", body, AMZ_DATE);
        check(putPlain.get("authorization").equals(credential
                + ", SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date"
                + ", Signature=d73d663d65294d823b991809939dcf9618c495bafcd3b718c26c4786e45bd78b"),
                "PUT plain signature vector mismatch: " + putPlain.get("authorization"));
        check(putPlain.get("if-none-match").equals("*"), "Conditional create header missing");
        check(putPlain.get("content-type").equals("application/octet-stream"), "Content type header");

        TreeMap<String, String> putToken = HttpObjects.s3Headers(
                "s3.example.test:9000", "us-east-1", KEY_ID, SECRET, TOKEN, uri, "PUT", body, AMZ_DATE);
        check(putToken.get("authorization").equals(credential
                + ", SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date;x-amz-security-token"
                + ", Signature=5aa065930da4bc317d2ef29fab035a16e94353cd5677da3bc9abf6ccecb2e140"),
                "PUT token signature vector mismatch: " + putToken.get("authorization"));
        check(putToken.get("x-amz-security-token").equals(TOKEN), "Session token header");

        TreeMap<String, String> getToken = HttpObjects.s3Headers(
                "s3.example.test:9000", "us-east-1", KEY_ID, SECRET, TOKEN, uri, "GET", null, AMZ_DATE);
        check(getToken.get("authorization").equals(credential
                + ", SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token"
                + ", Signature=9646336181e8b4e1d438d6cc196d66be2f5551bf320f9b3f89cc8a6c81a6603a"),
                "GET token signature vector mismatch: " + getToken.get("authorization"));

        String otherSig = HttpObjects.s3Headers(
                "s3.example.test:9000", "eu-west-1", KEY_ID, SECRET, null, uri, "GET", null, AMZ_DATE)
                .get("authorization");
        check(!otherSig.equals(getPlain.get("authorization")), "Region must bind signature");
        expectIO(() -> HttpObjects.s3Headers(
                "s3.example.test:9000", "us-east-1", KEY_ID, SECRET, null, uri, "GET", null, "bad-date"));
        check(HttpObjects.endpointUrl(plain).authority.equals("s3.example.test:9000"), "S3 authority");
    }

    private static void testWebDavConditionalCreateAndGet() throws Exception {
        Mock mock = new Mock();
        HttpObjects transport = dav(mock, DAV);
        check(transport.reserve() == null, "Non-Drive reserve returns null");
        byte[] body = delta();

        mock.status = 201;
        transport.create(NAME, body, null);
        check(mock.method.equals("PUT"), "WebDAV create method");
        check(mock.url.equals("https://dav.example.test:8443/remote.php/dav/files/u/deltas/" + NAME),
                "WebDAV create URL: " + mock.url);
        check(header(mock.headers, "If-None-Match").equals("*"), "WebDAV conditional create header");
        check(header(mock.headers, "Content-Type").equals("application/octet-stream"), "WebDAV content type");
        check(header(mock.headers, "Authorization").equals(
                "Basic " + java.util.Base64.getEncoder().encodeToString((USER + ":" + PASS).getBytes(StandardCharsets.UTF_8))),
                "WebDAV Basic auth");
        check(Arrays.equals(mock.sent.toByteArray(), body), "WebDAV body mismatch");
        check(mock.fixedLength == body.length, "Fixed length streaming mode");
        check(!mock.followRedirects && mock.connectTimeout > 0 && mock.readTimeout > 0 && mock.closed,
                "Timeouts, no redirects and close required");

        for (int conflict : new int[] {412, 409}) {
            Mock conflictMock = new Mock();
            conflictMock.status = conflict;
            try {
                dav(conflictMock, DAV).create(NAME, body, null);
                throw new AssertionError("Expected Conflict for " + conflict);
            } catch (SyncTransport.Conflict expected) {
                check(conflictMock.closed, "Conflict closes connection");
            }
        }

        Mock get = new Mock();
        get.status = 200;
        get.response = body;
        get.contentLength = body.length;
        check(Arrays.equals(dav(get, DAV).get(NAME), body), "WebDAV GET roundtrip");
        check(get.method.equals("GET") && header(get.headers, "If-None-Match") == null, "GET must not be conditional");
        check(get.closed, "GET closes connection");

        Mock missing = new Mock();
        missing.status = 404;
        check(dav(missing, DAV).get(NAME) == null, "GET 404 returns null");
        check(missing.closed, "404 closes connection");
    }

    private static void testS3ConditionalCreateAndGet() throws Exception {
        Mock mock = new Mock();
        HttpObjects transport = s3(mock, S3, TOKEN);
        byte[] body = delta();
        mock.status = 200;
        transport.create(NAME, body, null);
        check(mock.method.equals("PUT"), "S3 create method");
        check(mock.url.equals("https://s3.example.test:9000/prefix/test-bucket/" + NAME), "S3 path-style URL: " + mock.url);
        check(header(mock.headers, "If-None-Match").equals("*"), "S3 conditional create header");
        check(header(mock.headers, "x-amz-security-token").equals(TOKEN), "S3 session token header");
        check(header(mock.headers, "Authorization").contains(
                "SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date;x-amz-security-token"),
                "S3 SigV4 signed headers must bind every condition");
        check(!header(mock.headers, "Authorization").contains(TOKEN)
                && !header(mock.headers, "Authorization").contains(SECRET), "Authorization header leaked secret");
        check(Arrays.equals(mock.sent.toByteArray(), body), "S3 body mismatch");
        check(!mock.followRedirects && mock.closed, "No redirects and close required");

        for (int conflict : new int[] {412, 409}) {
            Mock conflictMock = new Mock();
            conflictMock.status = conflict;
            expect(SyncTransport.Conflict.class, () -> s3(conflictMock, S3, null).create(NAME, body, null));
        }
        Mock get = new Mock();
        get.status = 200;
        get.response = body;
        check(Arrays.equals(s3(get, S3, null).get(NAME), body), "S3 GET roundtrip");
        check(get.url.equals("https://s3.example.test:9000/prefix/test-bucket/" + NAME), "S3 GET path");
        check(header(get.headers, "If-None-Match") == null, "S3 GET must not be conditional");

        Mock missing = new Mock();
        missing.status = 404;
        check(s3(missing, S3, TOKEN).get(NAME) == null, "S3 GET 404 returns null");
    }

    private static void testStatusAuthenticationAndLimits() throws Exception {
        byte[] body = delta();
        for (int status : new int[] {200, 204, 301, 302, 307, 308, 400, 404, 500}) {
            Mock put = new Mock();
            put.status = status;
            boolean rejected = false;
            try {
                dav(put, DAV).create(NAME, body, null);
            } catch (IOException expected) {
                rejected = true;
            }
            check(rejected, "WebDAV create must reject status " + status);
            check(put.closed, "Failed create closes connection");
        }
        Mock s3Created = new Mock();
        s3Created.status = 201;
        expectIO(() -> s3(s3Created, S3, null).create(NAME, body, null));
        Mock webDavOk = new Mock();
        webDavOk.status = 200;
        expectIO(() -> dav(webDavOk, DAV).create(NAME, body, null));

        for (int status : new int[] {401, 403}) {
            Mock put = new Mock();
            put.status = status;
            expect(SyncTransport.Auth.class, () -> dav(put, DAV).create(NAME, body, null));
            check(put.closed, "Auth create closes connection");
            Mock get = new Mock();
            get.status = status;
            expect(SyncTransport.Auth.class, () -> s3(get, S3, TOKEN).get(NAME));
            check(get.closed, "Auth get closes connection");
        }
        for (int status : new int[] {201, 204, 301, 302, 400, 412, 429, 500}) {
            Mock get = new Mock();
            get.status = status;
            expectIO(() -> dav(get, DAV).get(NAME));
        }

        Mock oversizeHeader = new Mock();
        oversizeHeader.status = 200;
        oversizeHeader.contentLength = HttpObjects.MAX_BYTES + 1;
        expectIO(() -> dav(oversizeHeader, DAV).get(NAME));
        check(oversizeHeader.closed, "Oversize header closes connection");

        Mock oversizeBody = new Mock();
        oversizeBody.status = 200;
        oversizeBody.response = new byte[HttpObjects.MAX_BYTES + 1];
        expectIO(() -> dav(oversizeBody, DAV).get(NAME));
        check(oversizeBody.closed, "Oversize body closes connection");

        Mock exact = new Mock();
        exact.status = 200;
        exact.response = new byte[HttpObjects.MAX_BYTES];
        check(dav(exact, DAV).get(NAME).length == HttpObjects.MAX_BYTES, "Exact limit accepted");

        Mock badName = new Mock();
        expectIO(() -> dav(badName, DAV).create("../escape.p3delta", body, null));
        expectIO(() -> dav(badName, DAV).create(NAME, "plaintext clipboard content".getBytes(StandardCharsets.UTF_8), null));
        expectIO(() -> s3(badName, S3, null).create(NAME,
                concat(HttpObjects.MAGIC, new byte[HttpObjects.MAX_BYTES - HttpObjects.MAGIC.length + 1]), null));
        check(badName.url == null, "Invalid pre-send requests must not open a connection");
    }

    public static void main(String[] args) throws Exception {
        testValidateTargetAndPaths();
        testStrictUrlRejections();
        testNamesPayloadsAndCredentials();
        testSigV4PublishedVectors();
        testWebDavConditionalCreateAndGet();
        testS3ConditionalCreateAndGet();
        testStatusAuthenticationAndLimits();
        System.out.println("PASS HttpObjects: canonical target, strict URLs, names/payloads, SigV4 vectors, "
                + "WebDAV/S3 conditional create, status mapping, auth/conflict, 64 KiB bound, resource close");
    }
}
