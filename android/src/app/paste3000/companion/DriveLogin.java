package app.paste3000.companion;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.IntentSender;
import com.google.android.gms.auth.api.identity.AuthorizationRequest;
import com.google.android.gms.auth.api.identity.AuthorizationResult;
import com.google.android.gms.auth.api.identity.Identity;
import com.google.android.gms.common.api.ApiException;
import com.google.android.gms.common.api.Scope;
import com.google.android.gms.tasks.Tasks;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.util.Collections;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.Consumer;

/** The Activity alone can start consent. A scheduled job must never present a resolution. */
final class DriveLogin {
    static final int REQUEST = 3017;
    private static final String APP_DATA = "https://www.googleapis.com/auth/drive.appdata";
    private final Activity activity;
    private Consumer<String> callback;

    DriveLogin(Activity activity) { this.activity = activity; }

    private static AuthorizationRequest request() {
        return AuthorizationRequest.builder()
                .setRequestedScopes(Collections.singletonList(new Scope(APP_DATA))).build();
    }

    private static String token(AuthorizationResult result) {
        if (result == null || result.hasResolution() || result.getAccessToken() == null
                || result.getAccessToken().isEmpty() || !result.getGrantedScopes().contains(APP_DATA)) return null;
        return result.getAccessToken();
    }

    void start(Consumer<String> onToken) {
        callback = onToken;
        Identity.getAuthorizationClient(activity).authorize(request()).addOnCompleteListener(task -> {
            if (activity.isFinishing() || activity.isDestroyed() || !task.isSuccessful()) {
                complete(null);
                return;
            }
            AuthorizationResult result = task.getResult();
            if (!result.hasResolution()) { complete(token(result)); return; }
            if (result.getPendingIntent() == null) { complete(null); return; }
            try {
                activity.startIntentSenderForResult(result.getPendingIntent().getIntentSender(), REQUEST,
                        null, 0, 0, 0);
            } catch (IntentSender.SendIntentException | RuntimeException failure) { complete(null); }
        });
    }

    boolean result(int code, int status, Intent data) {
        if (code != REQUEST) return false;
        String credential = null;
        if (status == Activity.RESULT_OK && data != null) {
            try { credential = token(Identity.getAuthorizationClient(activity).getAuthorizationResultFromIntent(data)); }
            catch (ApiException | RuntimeException ignored) { /* Reconnect in the Activity. */ }
        }
        complete(credential);
        return true;
    }

    private void complete(String value) {
        Consumer<String> done = callback;
        callback = null;
        if (done != null) done.accept(value);
    }

    static String silent(Context c) throws IOException {
        try {
            String credential = token(Tasks.await(Identity.getAuthorizationClient(c)
                    .authorize(request()), 20, TimeUnit.SECONDS));
            if (credential == null) throw new SyncTransport.Auth();
            return credential;
        } catch (InterruptedException stop) {
            Thread.currentThread().interrupt();
            throw new InterruptedIOException();
        } catch (TimeoutException offline) { throw new IOException(); }
        catch (ExecutionException error) {
            Throwable cause = error.getCause();
            if (cause instanceof ApiException) {
                int code = ((ApiException) cause).getStatusCode();
                // Only sign-in, an invalid account or required user resolution needs the Activity.
                if (code == 4 || code == 5 || code == 6) throw new SyncTransport.Auth();
            }
            throw new IOException();
        } catch (RuntimeException unavailable) { throw new IOException(); }
    }
}
