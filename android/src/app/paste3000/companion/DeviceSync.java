package app.paste3000.companion;

import android.content.Context;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/** All entry points run off the UI thread, in the same process as the scheduled service. */
final class DeviceSync {
    private DeviceSync() {}
    private static AtomicBoolean exchange;

    static synchronized SyncQueue load(Context c) throws IOException {
        byte[] bytes = new SyncVault(c).load();
        if (bytes == null) return null;
        try { return SyncQueue.decode(bytes); }
        finally { Arrays.fill(bytes, (byte)0); }
    }

    private static SyncQueue required(Context c) throws IOException {
        SyncQueue q = load(c);
        if (q == null) throw new IOException();
        return q;
    }

    private static void interruptExchange() {
        if (exchange != null) exchange.set(true);
    }

    // Register first. A new job cannot read the queue until this synchronized mutation returns.
    private static void save(Context c, SyncQueue q) throws IOException {
        interruptExchange();
        if (q.enabled && !SyncJob.schedule(c)) throw new IOException();
        q.commit(new SyncVault(c)::save);
        if (q.enabled) SyncJob.kick(c);
        else SyncJob.cancel(c);
    }

    static void connect(Context c, String kind, String endpoint, String user, String password,
                        String bucket, String region, String sessionToken, String key,
                        String accessToken) throws IOException {
        boolean drive = "drive".equals(kind);
        String target = drive ? DriveObjects.authorized(accessToken, "").account()
                : HttpObjects.validate(kind, endpoint, user, password, bucket, region, sessionToken);
        synchronized (DeviceSync.class) {
            SyncQueue q = load(c);
            if (q == null) q = new SyncQueue();
            if (key.isEmpty()) key = q.pass;
            if (drive) q.configure(kind, "", "", "", "", "", "", key, target);
            else q.configure(kind, endpoint, user, password, bucket, region, sessionToken, key, target);
            q.enabled = true;
            save(c, q);
        }
    }

    static synchronized void setEnabled(Context c, boolean on) throws IOException {
        SyncQueue q = required(c);
        q.enabled = on;
        if (on) q.result = SyncQueue.IDLE;
        save(c, q);
    }

    static synchronized void reset(Context c) throws IOException {
        interruptExchange();
        SyncJob.cancel(c);
        new SyncVault(c).clear();
    }

    static synchronized void syncNow(Context c) throws IOException {
        if (!required(c).enabled || !SyncJob.schedule(c) || !SyncJob.kick(c)) throw new IOException();
    }

    static synchronized void pair(Context c, String id) throws IOException {
        SyncQueue q = required(c);
        q.pair(id);
        save(c, q);
    }

    static synchronized void revoke(Context c, String id) throws IOException {
        SyncQueue q = required(c);
        q.revoke(id);
        save(c, q);
    }

    static synchronized void send(Context c, List<String> items) throws IOException {
        SyncQueue q = required(c);
        q.enqueue(items);
        save(c, q);
    }

    static synchronized SyncQueue.Review review(Context c, String sender, long seq) throws IOException {
        return required(c).review(sender, seq);
    }

    static synchronized SyncQueue.Review claim(Context c, SyncQueue.Review preview,
                                               java.util.function.BooleanSupplier live) throws IOException {
        SyncQueue q = required(c);
        SyncQueue.Review claimed = q.claim(preview);
        if (!live.getAsBoolean() || Thread.currentThread().isInterrupted()) throw new InterruptedIOException();
        // This only reserves an existing inbox entry. It must not launch an exchange.
        interruptExchange();
        q.commit(new SyncVault(c)::save);
        return claimed;
    }

    static synchronized SyncQueue finish(Context c, SyncQueue.Review preview,
                                         java.util.function.BooleanSupplier live) throws IOException {
        SyncQueue q = required(c);
        q.accept(preview);
        if (!live.getAsBoolean() || Thread.currentThread().isInterrupted()) throw new InterruptedIOException();
        save(c, q);
        return q;
    }

    private static SyncTransport open(Context c, SyncQueue q, AtomicBoolean stop) throws IOException {
        if ("drive".equals(q.kind)) {
            String token = DriveLogin.silent(c);
            if (stop.get()) throw new InterruptedIOException();
            return DriveObjects.authorized(token, q.scope, stop);
        }
        if (!q.scope.equals(HttpObjects.validate(q.kind, q.endpoint, q.user, q.password, q.bucket, q.region, q.token)))
            throw new SyncTransport.Conflict();
        return new HttpObjects(q.kind, q.endpoint, q.user, q.password, q.bucket, q.region, q.token);
    }

    /** Stop callbacks, UI changes and stale results cannot commit over a more recent queue. */
    private static synchronized void checkpoint(Context c, AtomicBoolean stop, byte[] bytes) throws IOException {
        if (exchange != stop || stop.get()) throw new InterruptedIOException();
        new SyncVault(c).save(bytes);
    }

    static boolean runJob(Context c, AtomicBoolean stop) throws IOException {
        SyncQueue q;
        synchronized (DeviceSync.class) {
            if (stop.get()) return false;
            q = load(c);
            if (q == null || !q.enabled) return false;
            if (exchange != null) return true;
            exchange = stop;
        }
        try {
            int status;
            try {
                if (stop.get()) return false;
                q.exchange(open(c, q, stop), bytes -> checkpoint(c, stop, bytes), stop);
                status = SyncQueue.OK;
            } catch (SyncTransport.Auth expired) { status = SyncQueue.AUTH; }
            catch (SyncTransport.Conflict conflict) { status = SyncQueue.CONFLICT; }
            catch (IOException transientError) { status = SyncQueue.OFFLINE; }
            catch (IllegalArgumentException invalid) { status = SyncQueue.BLOCKED; }
            synchronized (DeviceSync.class) {
                if (stop.get()) {
                    SyncQueue latest = load(c);
                    return latest != null && latest.enabled;
                }
                // A failed durable checkpoint invalidates the working copy, including tentative ACKs.
                SyncQueue current = required(c);
                current.lastRun = System.currentTimeMillis();
                current.result = status;
                if (status == SyncQueue.AUTH || status == SyncQueue.CONFLICT || status == SyncQueue.BLOCKED)
                    current.enabled = false;
                current.commit(new SyncVault(c)::save);
                if (!current.enabled) SyncJob.cancel(c);
                return current.enabled && (status == SyncQueue.OFFLINE || !current.pending.isEmpty());
            }
        } finally {
            synchronized (DeviceSync.class) { if (exchange == stop) exchange = null; }
        }
    }
}
