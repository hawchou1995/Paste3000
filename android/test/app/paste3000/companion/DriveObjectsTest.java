package app.paste3000.companion;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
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
    }
}
