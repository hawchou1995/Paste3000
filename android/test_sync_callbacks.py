"""Run real app callbacks with a deterministic I/O queue and synthetic framework events."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

SRC = Path(__file__).parent / 'src/app/paste3000/companion'


def method(owner, signature):
    source = (SRC / (owner + '.java')).read_text(encoding='utf-8')
    start = source.index('    ' + signature + '(')
    return source[start:source.index('\n    }', start) + 6]


fixture = r'''
package app.paste3000.companion;
import java.io.*;
import java.util.*;
import java.util.concurrent.*;

class SyncCallbacks {
    static int failures;
    static void check(boolean ok, String problem) {
        if (!ok) { ++failures; System.err.println("FAIL " + problem); }
    }
    static String tr(String zh, String en) { return en; }
    static class Intent {}
    static class Context {}
    static class Activity extends Context {
        int other;
        void onActivityResult(int code, int result, Intent data) { ++other; }
    }
    static class ApiException extends Exception {
        final int code;
        ApiException(int n) { code = n; }
        int getStatusCode() { return code; }
    }
    static class Identity {
        static Identity getAuthorizationClient(Context c) { return new Identity(); }
        int authorize(int request) { return request; }
    }
    static class Tasks {
        static int status;
        static String await(int t, int n, TimeUnit u) throws InterruptedException, TimeoutException, ExecutionException {
            if (status == -1) return null;
            if (status == -2) throw new ExecutionException(new IOException());
            if (status == -3) throw new IllegalStateException();
            if (status == -4) throw new TimeoutException();
            if (status != 0) throw new ExecutionException(new ApiException(status));
            return "granted";
        }
    }
    static class DriveLogin {
        static final int REQUEST = 3017;
        static int request() { return 0; }
        static String token(String value) { return value; }
''' + method('DriveLogin', 'static String silent') + r'''
    }
    static class MainActivity extends Activity {
        static final int REQUEST_CREATE_DOCUMENT = 1, REQUEST_OPEN_DOCUMENT = 2;
        SyncPanel syncPanel;
        boolean error, busy;
        String message = "";
        List<String> items = Collections.singletonList("mine");
        void setStatus(String text, boolean failed) { message = text; error = failed; }
        void handleExportResult(int r, Intent d) {}
        void handleImportResult(int r, Intent d) {}
        void setBusy(boolean value) { busy = value; }
        boolean canReplaceItemsFromSync(List<String> texts) { return !busy; }
        boolean replaceItemsFromSync(List<String> texts) {
            if (!canReplaceItemsFromSync(texts)) return false;
            items = new ArrayList<>(texts); return true;
        }
''' + method('MainActivity', 'protected void onActivityResult') + r'''
    }
    static class SyncQueue {
        boolean enabled;
        static class Review { final List<String> texts = Collections.singletonList("theirs"); }
        Review claim(Review preview) { if (DeviceSync.accepted) throw new IllegalArgumentException(); return preview; }
        void commit(SyncQueue.Disk disk) throws IOException { disk.save(new byte[1]); }
        interface Disk { void save(byte[] b) throws IOException; }
        void accept(Review preview) { if (DeviceSync.accepted) throw new IllegalArgumentException(); }
    }
    static class Snapshot {
        final boolean enabled;
        final String device = "phone";
        Snapshot(boolean on) { enabled = on; }
    }
    static class SyncVault {
        SyncVault(Context c) {}
        void save(byte[] b) throws IOException {
            if (DeviceSync.fail) throw new IOException();
            if (DeviceSync.afterWrite != null) DeviceSync.afterWrite.run();
        }
    }
    static class DeviceSync {
        static void interruptExchange() {}
        static SyncQueue queue = new SyncQueue();
        static boolean fail, accepted;
        static Runnable afterWrite;
        static SyncQueue load(Context c) { return queue; }
        static void setEnabled(Context c, boolean enabled) { queue.enabled = enabled; }
        static SyncQueue required(Context c) { return queue; }
        static void save(Context c, SyncQueue q) throws IOException {
            if (fail) throw new IOException();
            accepted = true;
            if (afterWrite != null) afterWrite.run();
        }
''' + method('DeviceSync', 'static synchronized SyncQueue.Review claim') + '\n' + method('DeviceSync', 'static synchronized SyncQueue finish') + r'''
    }
    interface Task { void run() throws Exception; }
    static class SyncPanel {
        final MainActivity activity = new MainActivity();
        Snapshot snapshot = new Snapshot(true);
        final Queue<Task> work = new ArrayDeque<>();
        boolean alive = true, handled, failed, dropUi;
        boolean result(int request, int result, Intent data) { return handled; }
        void postUi(Runnable r) { if (alive && !dropUi) r.run(); }
        boolean alive() { return alive; }
        void setStatus(String text, boolean error) { failed = error; }
        void applySnapshot(Snapshot value) { snapshot = value; }
        Snapshot loadSnapshot() { return new Snapshot(DeviceSync.queue.enabled); }
        Snapshot snapshotOf(SyncQueue queue) { return new Snapshot(queue.enabled); }
        void onIo(Task t) { work.add(t); }
        void onIo(Task t, Runnable failure) {
            work.add(() -> { try { t.run(); } catch (Exception e) { postUi(failure); } });
        }
        void drain() {
            while (!work.isEmpty()) {
                try { work.remove().run(); } catch (Exception e) { failed = true; }
            }
        }
''' + '\n'.join(method('SyncPanel', s) for s in ('private void toggleEnabled', 'private void confirmIncoming', 'private void finishIncoming')) + r'''
    }
    public static void main(String[] args) throws Exception {
        for (int code : new int[]{7, 8, 14, 15, 17, 20, 21, 22, -2, -3, -4, -1, 4, 5, 6, 0}) {
            Tasks.status = code;
            boolean expired = code == -1 || code == 4 || code == 5 || code == 6;
            try { check("granted".equals(DriveLogin.silent(new Context())) && code == 0, "unexpected grant " + code); }
            catch (SyncTransport.Auth auth) { check(expired, "temporary error paused Drive " + code); }
            catch (IOException offline) { check(!expired && code != 0, "lost auth status " + code); }
        }
        for (int status : new int[]{-1, 0}) {
            MainActivity screen = new MainActivity();
            screen.onActivityResult(3017, status, new Intent());
            check(screen.error && screen.message.contains("Google Drive") && screen.other == 0,
                    "Drive result lost after recreation " + status);
        }
        MainActivity screen = new MainActivity();
        screen.syncPanel = new SyncPanel();
        screen.syncPanel.handled = true;
        screen.onActivityResult(3017, -1, new Intent());
        check(!screen.error && screen.other == 0, "active login redirected");
        screen.syncPanel.handled = false;
        screen.onActivityResult(42, 0, null);
        check(!screen.error && screen.other == 1, "unrelated result intercepted");
        for (boolean shown : new boolean[]{true, false}) {
            SyncPanel panel = new SyncPanel();
            panel.snapshot = new Snapshot(shown);
            panel.toggleEnabled();
            panel.snapshot = new Snapshot(!shown);
            DeviceSync.queue.enabled = !shown;
            panel.drain();
            check(DeviceSync.queue.enabled == !shown, "inverted the displayed action for enabled=" + shown);
        }
        for (String scenario : new String[]{"write failure", "busy", "destroyed", "success", "skip", "skip failure"}) {
            SyncPanel panel = new SyncPanel();
            DeviceSync.fail = scenario.endsWith("failure");
            DeviceSync.accepted = false;
            panel.activity.busy = scenario.equals("busy");
            boolean skip = scenario.startsWith("skip");
            panel.confirmIncoming(new SyncQueue.Review(), !skip);
            check(panel.activity.busy != skip, "list reservation on " + scenario);
            if (scenario.equals("destroyed")) panel.alive = false;
            panel.drain();
            boolean success = scenario.equals("success");
            check(DeviceSync.accepted == (success || scenario.equals("skip")), "wrong cursor on " + scenario);
            if (panel.alive) {
                check(panel.activity.busy == scenario.equals("busy"), "list lock leaked on " + scenario);
                check(panel.failed == (DeviceSync.fail || scenario.equals("busy")), "wrong feedback on " + scenario);
            }
            check(panel.activity.items.equals(Collections.singletonList(success ? "theirs" : "mine")),
                    "wrong list on " + scenario);
        }
        for (boolean destroyDuringSave : new boolean[]{true, false}) {
            SyncPanel panel = new SyncPanel();
            DeviceSync.fail = false;
            DeviceSync.accepted = false;
            DeviceSync.afterWrite = () -> {
                if (destroyDuringSave) panel.alive = false;
                else panel.dropUi = true;
            };
            SyncQueue.Review preview = new SyncQueue.Review();
            panel.confirmIncoming(preview, true);
            panel.drain();
            check(!DeviceSync.accepted, "batch lost when UI disappears " + (destroyDuringSave ? "during save" : "before callback"));
            check(panel.activity.items.equals(Collections.singletonList("mine")), "destroyed list changed");
            DeviceSync.afterWrite = null;
            SyncPanel restored = new SyncPanel();
            restored.confirmIncoming(preview, true);
            restored.drain();
            check(DeviceSync.accepted && restored.activity.items.equals(preview.texts), "restart could not recover batch");
        }
        if (failures != 0) throw new AssertionError(failures + " sync callback failures");
        System.out.println("PASS sync callbacks: silent auth, recreation, user intent, inbox commit and lifecycle");
    }
}
'''

with TemporaryDirectory(dir=sys.argv[1]) as temp:
    java = Path(temp) / 'SyncCallbacks.java'
    java.write_text(fixture, encoding='utf-8')
    subprocess.run(['javac', '--release', '8', '-encoding', 'UTF-8', '-d', temp, java,
                    SRC / 'SyncTransport.java'], check=True)
    subprocess.run(['java', '-cp', temp, 'app.paste3000.companion.SyncCallbacks'], check=True)
