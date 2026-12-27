package app.paste3000.companion;

import java.io.IOException;
import java.util.*;
import java.util.concurrent.atomic.AtomicBoolean;

/** Offline exchange against the same JNI delta codec used by the installed app. */
public final class SyncQueueTest {
    private static final String KEY = "synthetic sync only";
    private static void check(boolean condition) { if (!condition) throw new AssertionError(); }
    private static final class Cloud implements SyncTransport {
        final Map<String,byte[]> files = new HashMap<>();
        int writes, reservations, reads;
        boolean drop, offline;
        String id;
        public byte[] get(String name) throws IOException {
            reads++;
            if (offline) throw new IOException();
            return files.get(name);
        }
        public String reserve() { return "reserved-" + (++reservations); }
        public void create(String name, byte[] data, String reserved) throws IOException {
            writes++;
            id = reserved;
            check(!files.containsKey(name));
            files.put(name, data.clone());
            if (drop) { drop=false; throw new IOException(); }
        }
    }
    private static final class Disk implements SyncQueue.Disk {
        byte[] bytes;
        boolean fail;
        public void save(byte[] value) throws IOException {
            if (fail) throw new IOException();
            bytes = value.clone();
        }
        SyncQueue restart() throws IOException { return SyncQueue.decode(bytes); }
    }
    static SyncQueue init() throws Exception {
        SyncQueue q = new SyncQueue();
        q.configure("webDav", "https://example.invalid/dir/", "demo", "dummy", "", "", "", KEY, "scope-a");
        q.enabled = true;
        return q;
    }
    public static void main(String[] args) throws Exception {
        Cloud cloud = new Cloud();
        Disk save = new Disk(), other = new Disk();
        AtomicBoolean stop = new AtomicBoolean();
        SyncQueue a = init(), b = init();
        List<String> sample = Arrays.asList("Paste3000 signal 中文 🧭", "two\nlines");
        a.pair(b.device); b.pair(a.device);
        a.enqueue(sample); save.save(a.encode()); other.save(b.encode());
        String object = DeltaCodec.name(a.device,1);
        byte[] wire = a.pending.peek().wire.clone();
        check(!new String(wire,"UTF-8").contains("Paste3000 signal"));
        stop.set(true);
        try { a.exchange(cloud,save,stop); } catch (IOException expected) {}
        check(cloud.reads == 0 && cloud.writes == 0);
        stop.set(false); cloud.offline=true;
        try { a.exchange(cloud,save,stop); throw new AssertionError(); } catch (IOException expected) {}
        cloud.offline=false; cloud.drop=true;
        a=save.restart();
        try { a.exchange(cloud,save,stop); throw new AssertionError(); } catch (IOException expected) {}
        check(cloud.writes==1 && Arrays.equals(wire,cloud.files.get(object)));
        a=save.restart(); check(a.pending.size()==1 && a.pending.peek().id.equals(cloud.id));
        a.exchange(cloud,save,stop); a=save.restart();
        check(a.pending.isEmpty() && cloud.writes==1 && cloud.reservations==1);
        b=other.restart(); b.exchange(cloud,other,stop); b=other.restart();
        SyncQueue.Review preview = b.review(a.device,1);
        check(preview.texts.equals(sample));
        int count = cloud.reads; b.exchange(cloud,other,stop); check(count==cloud.reads);
        // A delivery claim must be recoverable after process death and superseded on retry.
        SyncQueue first = other.restart();
        SyncQueue.Review firstClaim = first.claim(preview);
        Disk staged = new Disk(); first.commit(staged);
        SyncQueue restarted = staged.restart();
        check(restarted.incoming()==1 && restarted.peers.get(a.device).next==1);
        SyncQueue.Review again = restarted.review(a.device,1);
        check(again.texts.equals(sample));
        SyncQueue.Review newest = restarted.claim(again);
        restarted.commit(staged); restarted=staged.restart();
        try { restarted.accept(firstClaim); throw new AssertionError("old UI completed newer delivery"); }
        catch (IllegalArgumentException expected) {}
        restarted.accept(newest); restarted.commit(staged);
        check(staged.restart().incoming()==0 && staged.restart().peers.get(a.device).next==2);
        check(staged.bytes[3]==1 && other.bytes[3]==1);
        first.revoke(a.device); first.commit(staged);
        check(staged.restart().incoming()==0 && staged.bytes[3]==1);
        SyncQueue replaced = other.restart();
        replaced.revoke(a.device);
        replaced.pair(a.device);
        replaced.peers.get(a.device).waiting = DeltaCodec.seal(a.device,1,Collections.singletonList("different"),KEY);
        try {
            replaced.accept(preview);
            throw new AssertionError("old preview accepted a different batch after re-pairing");
        } catch (IllegalArgumentException expected) {}
        check(replaced.incoming()==1 && replaced.peers.get(a.device).next==1);
        SyncQueue reset = init(); reset.pair(a.device); reset.peers.get(a.device).waiting = wire;
        try { reset.accept(preview); throw new AssertionError("preview crossed a reset"); }
        catch (IllegalArgumentException expected) {}
        other.fail=true;
        b.accept(preview);
        try { b.commit(other); throw new AssertionError("expected a disk failure"); } catch (IOException expected) {}
        b=other.restart(); other.fail=false;
        check(b.incoming()==1 && b.peers.get(a.device).next==1);
        b.accept(preview); b.commit(other); b=other.restart();
        try { b.accept(preview); throw new AssertionError("preview applied twice"); }
        catch (IllegalArgumentException expected) {}
        b.revoke(a.device); b.pair(a.device); b.exchange(cloud,other,stop);
        check(b.incoming()==0 && b.peers.get(a.device).next==2);
        b.enqueue(Collections.singletonList("back to desktop")); other.save(b.encode());
        b.exchange(cloud,other,stop); a.exchange(cloud,save,stop);
        check(a.review(b.device,1).texts.equals(Collections.singletonList("back to desktop")));
        a.enqueue(sample); save.save(a.encode());
        cloud.files.put(DeltaCodec.name(a.device,2),wire);
        try { a.exchange(cloud,save,stop); throw new AssertionError(); } catch (SyncTransport.Conflict good) {}
        check(save.restart().pending.size()==1 && cloud.writes==2);
        try { a.configure("s3","https://example.invalid", "demo", "dummy", "bucket", "us-east-1", "", KEY,"scope-b"); throw new AssertionError(); } catch (IllegalArgumentException good) {}
        try { a.enqueue(Collections.singletonList("验证码")); throw new AssertionError(); } catch (IllegalArgumentException good) {}
        try { SyncQueue.decode(Arrays.copyOf(save.bytes,save.bytes.length-1)); throw new AssertionError(); } catch (IOException good) {}
        cloud.files.remove(DeltaCodec.name(a.device,2)); save.fail=true;
        try { a.exchange(cloud,save,stop); throw new AssertionError(); } catch (IOException good) {}
        check(cloud.writes==2);
        System.out.println("PASS sync queue: restart, offline, exact retry, lost receipt, durable reservation, bidirectional review, revoke, conflict, private input, disk failure");
    }
}
