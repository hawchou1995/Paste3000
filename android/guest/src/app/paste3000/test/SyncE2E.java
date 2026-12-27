package app.paste3000.test;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Base64;
import app.paste3000.companion.GuestFixtures;
import java.nio.charset.StandardCharsets;

/** Debug variant only, invoked by the shell on an isolated emulator. Never runs a job itself. */
public final class SyncE2E extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        final Context c = context.getApplicationContext();
        final PendingResult pending = goAsync();
        new Thread(() -> {
            try {
                String item = intent.getStringExtra("item");
                int seq = intent.getIntExtra("seq", 0);
                String value;
                switch (intent.getStringExtra("op")) {
                    case "init":
                        int port = intent.getIntExtra("port", 0);
                        if (port <= 0 || port > 65535) throw new IllegalArgumentException();
                        value = GuestFixtures.init(c, "https://localhost:" + port + "/dav", "ci",
                                "ci-webdav-secret", "p3-e2e-passphrase-0123456789", GuestFixtures.PEER);
                        break;
                    case "send": value = GuestFixtures.send(c, item); break;
                    case "seed": value = GuestFixtures.seed(c, seq, item); break;
                    case "review": value = GuestFixtures.review(c, seq); break;
                    case "finish": value = GuestFixtures.finish(c, seq); break;
                    case "pause": value = GuestFixtures.enabled(c, false); break;
                    case "resume": value = GuestFixtures.enabled(c, true); break;
                    case "state": value = GuestFixtures.state(c); break;
                    default: throw new IllegalArgumentException();
                }
                pending.setResultCode(27);
                pending.setResultData(Base64.encodeToString(value.getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP));
            } catch (Throwable failure) {
                pending.setResultCode(1);
                pending.setResultData(failure.getClass().getSimpleName());
            } finally { pending.finish(); }
        }, "guest-setup").start();
    }
}
