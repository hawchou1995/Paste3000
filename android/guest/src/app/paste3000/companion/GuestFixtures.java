package app.paste3000.companion;

import android.content.Context;
import org.json.JSONArray;
import org.json.JSONObject;
import java.util.Collections;
import java.util.List;

/** Synthetic setup and readback, compiled only into the guest APK. */
public final class GuestFixtures {
    public static final String PEER = "11111111-1111-4111-8111-111111111111";

    private GuestFixtures() {}

    private static SyncQueue queue(Context c) throws Exception {
        SyncQueue q = DeviceSync.load(c);
        if (q == null) throw new IllegalStateException("empty sync vault");
        return q;
    }

    public static String init(Context c, String endpoint, String user, String password,
            String pass, String peer) throws Exception {
        DeviceSync.reset(c);
        DeviceSync.connect(c, "webDav", endpoint, user, password, "", "", "", pass, "");
        DeviceSync.pair(c, peer);
        DeviceSync.setEnabled(c, true);
        return state(c);
    }

    public static String state(Context c) throws Exception {
        SyncQueue q = queue(c);
        SyncQueue.Peer p = q.peers.get(PEER);
        JSONObject o = new JSONObject();
        o.put("device", q.device);
        o.put("enabled", q.enabled);
        o.put("pid", android.os.Process.myPid());
        o.put("lastRun", q.lastRun);
        android.app.job.JobScheduler js = c.getSystemService(android.app.job.JobScheduler.class);
        o.put("periodic", js.getPendingJob(20480) != null);
        o.put("kick", js.getPendingJob(20481) != null);
        o.put("result", q.result);
        o.put("pending", q.pending.size());
        o.put("incoming", q.incoming());
        o.put("next", q.next);
        o.put("peerNext", p == null ? -1 : p.next);
        return o.toString();
    }

    public static String send(Context c, String item) throws Exception {
        DeviceSync.send(c, Collections.singletonList(item));
        return state(c);
    }

    /** Encrypt a synthetic peer delta with production DeltaCodec and upload it via production HttpObjects. */
    public static String seed(Context c, long seq, String item) throws Exception {
        SyncQueue q = queue(c);
        byte[] wire = DeltaCodec.seal(PEER, seq, Collections.singletonList(item), q.pass);
        HttpObjects transport = new HttpObjects("webDav", q.endpoint, q.user, q.password, "", "", "");
        String name = DeltaCodec.name(PEER, seq);
        transport.create(name, wire, null);
        return name;
    }

    public static String review(Context c, long seq) throws Exception {
        List<String> items = DeviceSync.review(c, PEER, seq).texts;
        return new JSONArray(items).toString();
    }

    public static String finish(Context c, long seq) throws Exception {
        SyncQueue.Review claimed = DeviceSync.claim(c, DeviceSync.review(c, PEER, seq), () -> true);
        // Simulate recreation between the durable reservation and the callback.
        SyncQueue reopened = queue(c);
        if (reopened.incoming() != 1 || reopened.peers.get(PEER).next != seq
                || !reopened.review(PEER, seq).texts.equals(claimed.texts)) throw new IllegalStateException();
        SyncQueue.Review recovered = DeviceSync.claim(c, reopened.review(PEER, seq), () -> true);
        try {
            DeviceSync.finish(c, claimed, () -> true);
            throw new IllegalStateException("obsolete receipt advanced the cursor");
        } catch (IllegalArgumentException expected) { /* The new screen owns the same pending batch. */ }
        DeviceSync.finish(c, recovered, () -> true);
        return state(c);
    }

    public static String enabled(Context c, boolean on) throws Exception {
        DeviceSync.setEnabled(c, on);
        return state(c);
    }

}
