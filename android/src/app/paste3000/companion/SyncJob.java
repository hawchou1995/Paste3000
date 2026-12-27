package app.paste3000.companion;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/** Framework-only periodic and on-demand sync; no foreground service, alarms, clipboard or stored data. */
public final class SyncJob extends JobService {
    private static final int PERIODIC_ID = 0x5000;
    private static final int KICK_ID = 0x5001;
    private static final long PERIOD_MS = 15L * 60 * 1000L;
    private static final long BACKOFF_MS = 60L * 1000L;
    private static final Object KICK_LOCK = new Object();
    private static boolean kickDeferred;
    // A finished job can still be visible to getPendingJob until Android processes jobFinished.
    private static boolean kickSubmitted;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final ExecutorService WORK = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "paste3000-sync");
        t.setDaemon(true);
        return t;
    });

    // System callbacks run on the main looper. Both ids can be active while the
    // executor serializes exchanges. A stale completion must not finish a later job.
    private static final java.util.concurrent.ConcurrentMap<Integer, Run> active =
            new java.util.concurrent.ConcurrentHashMap<>();

    private static final class Run {
        final int id;
        final AtomicBoolean stopped = new AtomicBoolean();
        boolean cancelled; // Main-looper lifecycle, distinct from invalidating a queue snapshot.

        Run(int id) {
            this.id = id;
        }
    }

    private static JobScheduler scheduler(Context context) {
        return (JobScheduler) context.getSystemService(Context.JOB_SCHEDULER_SERVICE);
    }

    public static boolean schedule(Context context) {
        JobScheduler js = scheduler(context);
        if (js == null) return false;
        if (js.getPendingJob(PERIODIC_ID) != null) return true;
        JobInfo info = new JobInfo.Builder(PERIODIC_ID, new ComponentName(context, SyncJob.class))
                .setPersisted(true)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPeriodic(PERIOD_MS)
                .build();
        return js.schedule(info) == JobScheduler.RESULT_SUCCESS;
    }

    public static boolean kick(Context context) {
        JobScheduler js = scheduler(context);
        if (js == null) return false;
        synchronized (KICK_LOCK) {
            if (!active.isEmpty()) {
                kickDeferred = true;
                return true;
            }
            if (kickSubmitted && js.getPendingJob(KICK_ID) != null) return true;
            return scheduleKick(js, context);
        }
    }

    private static boolean scheduleKick(JobScheduler js, Context context) {
        JobInfo info = new JobInfo.Builder(KICK_ID, new ComponentName(context, SyncJob.class))
                .setPersisted(true)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setBackoffCriteria(BACKOFF_MS, JobInfo.BACKOFF_POLICY_LINEAR)
                .build();
        kickSubmitted = js.schedule(info) == JobScheduler.RESULT_SUCCESS;
        return kickSubmitted;
    }

    public static void cancel(Context context) {
        synchronized (KICK_LOCK) {
            kickDeferred = false;
            kickSubmitted = false;
            JobScheduler js = scheduler(context);
            if (js != null) {
                js.cancel(PERIODIC_ID);
                js.cancel(KICK_ID);
            }
        }
    }

    @Override
    public boolean onStartJob(final JobParameters params) {
        final Run run = new Run(params.getJobId());
        synchronized (KICK_LOCK) {
            if (run.id == KICK_ID) kickSubmitted = false;
            Run previous = active.put(run.id, run);
            if (previous != null) previous.stopped.set(true);
        }
        WORK.execute(() -> {
            final boolean retry = !run.stopped.get() && execute(run);
            MAIN.post(() -> {
                if (active.get(run.id) != run) return;
                if (!run.cancelled) jobFinished(params, retry);
                active.remove(run.id, run);
                scheduleDeferredKick();
            });
        });
        return true;
    }

    private void scheduleDeferredKick() {
        synchronized (KICK_LOCK) {
            if (!kickDeferred || !active.isEmpty()) return;
            kickDeferred = false;
            Context app = getApplicationContext();
            JobScheduler js = scheduler(app);
            if (js != null) scheduleKick(js, app);
        }
    }

    private boolean execute(Run run) {
        try {
            return DeviceSync.runJob(getApplicationContext(), run.stopped);
        } catch (Exception ignored) {
            return true;
        }
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        Run run = active.get(params.getJobId());
        if (run != null) { run.cancelled = true; run.stopped.set(true); }
        synchronized (KICK_LOCK) { kickDeferred = false; }
        return true;
    }

    @Override
    public void onDestroy() {
        synchronized (KICK_LOCK) { kickDeferred = false; }
        for (Run run : active.values()) run.stopped.set(true);
        active.clear();
        super.onDestroy();
    }
}
