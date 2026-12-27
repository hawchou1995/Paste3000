package app.paste3000.companion;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.security.Principal;
import java.security.cert.Certificate;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLSocketFactory;
import org.json.JSONObject;

/** No network. The server is only given a request method, path and encrypted body. */
public final class DriveObjectsTest {
    static final String NAME="p3-00000000-0000-4000-8000-000000000001-1.p3delta";
    static final byte[] WIRE="PASTE3000DELTA1sample-encrypted-batch".getBytes(StandardCharsets.US_ASCII);
    static void check(boolean flag) { if (!flag) throw new AssertionError(); }
    interface Call { void run() throws Exception; }
    static void rejects(Call action) throws Exception {
        try { action.run(); } catch (IOException | IllegalArgumentException expected) { return; }
        throw new AssertionError("Invalid response accepted");
    }
    static final class Server implements DriveObjects.Server {
        int creates;
        String reply="{\"files\":[],\"incompleteSearch\":false}";
        public byte[] call(String path,String type,byte[] data,int limit) throws IOException {
            String result;
            if (path.startsWith("/drive/v3/about?")) result="{\"user\":{\"permissionId\":\"account-a\"}}";
            else if (path.startsWith("/drive/v3/files/generateIds?")) result="{\"ids\":[\"reserved-id\"]}";
            else if (path.startsWith("/drive/v3/files?")) {
                check(path.contains("appDataFolder") && path.contains("paste3000Format") && path.contains("delta-v1"));
                check(limit<=16384); result=reply;
            } else if (path.startsWith("/upload/drive/v3/files?")) {
                String body=new String(data,StandardCharsets.UTF_8);
                check(type.startsWith("multipart/related") && body.contains("reserved-id") && body.contains(NAME));
                check(body.contains("delta-v1") && body.contains("appDataFolder") && body.contains("PASTE3000DELTA1"));
                creates++; result="{\"id\":\"reserved-id\"}";
            } else if (path.equals("/drive/v3/files/reserved-id?alt=media")) return WIRE;
            else throw new AssertionError("Unexpected path");
            return result.getBytes(StandardCharsets.UTF_8);
        }
    }
    public static void main(String[] args) throws Exception {
        Server server=new Server();
        DriveObjects drive=new DriveObjects(server, "");
        check(!drive.account().isEmpty());
        rejects(()->new DriveObjects(server,"other-account"));
        check(drive.get(NAME)==null);
        String id=drive.reserve(); check(id.equals("reserved-id"));
        rejects(()->drive.create(NAME,WIRE,null));
        rejects(()->drive.create(NAME,new byte[16],id));
        rejects(()->drive.get("../anything"));
        drive.create(NAME,WIRE,id); check(server.creates==1);
        JSONObject f=new JSONObject().put("id",id).put("name",NAME).put("size",String.valueOf(WIRE.length))
            .put("mimeType","application/octet-stream").put("spaces",new org.json.JSONArray().put("appDataFolder"))
            .put("capabilities",new JSONObject().put("canDownload",true))
            .put("appProperties",new JSONObject().put("paste3000Format","delta-v1"));
        server.reply="{\"incompleteSearch\":false,\"files\":["+f+"]}";
        check(Arrays.equals(WIRE,drive.get(NAME)));
        for(String bad:new String[]{"{\"files\":[],\"nextPageToken\":\"x\"}","{\"incompleteSearch\":true,\"files\":[]}",
            "{\"files\":["+f+","+f+"]}",server.reply.replace("delta-v1","encrypted-v1"),
            server.reply.replace("reserved-id","../other"),server.reply.replace("appDataFolder","drive"),
            server.reply.replace("false","true"),server.reply.replace(NAME,"other"),"{}"}) {
            server.reply=bad; rejects(()->drive.get(NAME));
        }
        System.out.println("PASS Drive account binding, app data scope, reservation, upload, readback and rejection cases");
        httpStatusTests();
    }
    static final byte[] ABOUT="{\"user\":{\"permissionId\":\"account-a\"}}".getBytes(StandardCharsets.UTF_8);
    static byte[] err(String reason,String domain,String message) {
        return ("{\"error\":{\"errors\":[{\"domain\":\""+domain+"\",\"reason\":\""+reason
            +"\",\"message\":\""+message+"\"}],\"code\":403,\"message\":\""+message+"\"}}")
            .getBytes(StandardCharsets.UTF_8);
    }
    static final class FakeConn extends HttpsURLConnection {
        final int status;
        final byte[] body;
        final byte[] error;
        final InputStream errorStream;
        final ByteArrayOutputStream sent=new ByteArrayOutputStream();
        boolean closed;
        FakeConn(URL url,int status,byte[] body,byte[] error,InputStream errorStream) {
            super(url); this.status=status; this.body=body; this.error=error; this.errorStream=errorStream;
        }
        @Override public void connect() {}
        @Override public void disconnect() { closed=true; }
        @Override public boolean usingProxy() { return false; }
        @Override public InputStream getInputStream() throws IOException {
            if (status>=400) throw new IOException();
            return new ByteArrayInputStream(body);
        }
        @Override public InputStream getErrorStream() {
            if (status<400) return null;
            if (errorStream!=null) return errorStream;
            return error==null?null:new ByteArrayInputStream(error);
        }
        @Override public OutputStream getOutputStream() { return sent; }
        @Override public String getHeaderField(int n) { return null; }
        @Override public String getHeaderFieldKey(int n) { return null; }
        @Override public String getCipherSuite() { return null; }
        @Override public Certificate[] getLocalCertificates() { return null; }
        @Override public Certificate[] getServerCertificates() { return null; }
        @Override public Principal getPeerPrincipal() { return null; }
        @Override public Principal getLocalPrincipal() { return null; }
        @Override public void setSSLSocketFactory(SSLSocketFactory sf) {}
        @Override public SSLSocketFactory getSSLSocketFactory() { return null; }
        @Override public void setHostnameVerifier(HostnameVerifier v) {}
        @Override public HostnameVerifier getHostnameVerifier() { return null; }
        @Override public int getResponseCode() { return status; }
    }
    static final class Reply {
        final int status; final byte[] body; final byte[] error; final InputStream errorStream;
        Reply(int status,byte[] body,byte[] error,InputStream errorStream) {
            this.status=status; this.body=body; this.error=error; this.errorStream=errorStream;
        }
    }
    static final class HttpQueue {
        final ArrayDeque<Reply> pending=new ArrayDeque<>();
        final ArrayList<FakeConn> seen=new ArrayList<>();
        void add(int status,byte[] body,byte[] error) { pending.add(new Reply(status,body,error,null)); }
        void add(int status,InputStream errorStream) { pending.add(new Reply(status,null,null,errorStream)); }
        URLStreamHandler handler() {
            return new URLStreamHandler() {
                @Override protected URLConnection openConnection(URL u) {
                    if (pending.isEmpty()) throw new AssertionError("Unexpected request "+u);
                    Reply r=pending.removeFirst();
                    FakeConn c=new FakeConn(u,r.status,r.body,r.error,r.errorStream);
                    seen.add(c); return c;
                }
            };
        }
    }
    static final class CountingStream extends InputStream {
        int read;
        final int limit;
        CountingStream(int limit) { this.limit=limit; }
        @Override public int read() throws IOException {
            if (read>=limit) throw new AssertionError("Error body read exceeded bound");
            read++; return ' ';
        }
    }
    static DriveObjects open(HttpQueue q) throws IOException {
        DriveObjects d=DriveObjects.authorized("test-token","",new AtomicBoolean(),q.handler());
        check(q.seen.size()==1 && q.seen.get(0).closed);
        check("Bearer test-token".equals(q.seen.get(0).getRequestProperty("Authorization")));
        return d;
    }
    static void expectRetryable(String label,int status,byte[] error) throws Exception {
        HttpQueue q=new HttpQueue(); q.add(200,ABOUT,null); q.add(status,null,error);
        DriveObjects d=open(q);
        try { d.get(NAME); throw new AssertionError("Expected retryable IOException: "+label); }
        catch (SyncTransport.Auth wrong) { throw new AssertionError("Auth cancels sync job: "+label); }
        catch (SyncTransport.Conflict wrong) { throw new AssertionError("Conflict cancels sync job: "+label); }
        catch (IOException expected) {
            check(expected.getMessage()==null);
            check(q.seen.size()==2 && q.seen.get(1).closed);
        }
    }
    static void expectAuth(String label,int status,byte[] error) throws Exception {
        HttpQueue q=new HttpQueue(); q.add(200,ABOUT,null); q.add(status,null,error);
        DriveObjects d=open(q);
        try { d.get(NAME); throw new AssertionError("Expected Auth: "+label); }
        catch (SyncTransport.Auth expected) {
            check(expected.getMessage()==null);
            check(q.seen.size()==2 && q.seen.get(1).closed);
        }
    }
    static void httpStatusTests() throws Exception {
        expectAuth("401 empty",401,null);
        expectAuth("401 rate limit body",401,err("rateLimitExceeded","usageLimits","Rate Limit Exceeded"));
        expectRetryable("403 rateLimitExceeded",403,err("rateLimitExceeded","usageLimits","Rate Limit Exceeded"));
        expectRetryable("403 userRateLimitExceeded",403,err("userRateLimitExceeded","usageLimits","User Rate Limit Exceeded"));
        expectRetryable("403 dailyLimitExceeded",403,err("dailyLimitExceeded","usageLimits","Daily Limit Exceeded"));
        expectRetryable("403 sharingRateLimitExceeded",403,err("sharingRateLimitExceeded","usageLimits","Sharing Rate Limit Exceeded"));
        expectRetryable("403 temporary usage quota",403,err("quotaExceeded","usageLimits","Temporary quota exceeded"));
        expectAuth("403 insufficientFilePermissions",403,err("insufficientFilePermissions","global","No permission"));
        expectAuth("403 storage quota",403,err("quotaExceeded","global","Drive storage quota exceeded"));
        expectAuth("403 empty body",403,null);
        expectAuth("403 non-json body",403,"<html>Forbidden</html>".getBytes(StandardCharsets.UTF_8));
        expectRetryable("429",429,null);
        expectRetryable("500",500,null);
        expectRetryable("503",503,null);
        HttpQueue bound=new HttpQueue(); bound.add(200,ABOUT,null);
        CountingStream huge=new CountingStream(65536); bound.add(403,huge);
        DriveObjects d=open(bound);
        try { d.get(NAME); throw new AssertionError("Expected Auth for unbounded error body"); }
        catch (SyncTransport.Auth expected) {}
        check(huge.read>0 && huge.read<=65536);
        System.out.println("PASS Drive HTTP status classification, bounded error body and no plaintext leak");
    }
}
