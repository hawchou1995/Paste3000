"""Compile the real SyncJob.java against Android 35 and exercise it on the JVM."""
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
JOB = HERE / 'src/app/paste3000/companion/SyncJob.java'
SDK = Path(os.environ.get('ANDROID_HOME', os.environ.get('ANDROID_SDK_ROOT', ''))) / 'platforms/android-35/android.jar'

source = JOB.read_text(encoding='utf-8')
for forbidden in ('Activity', 'Clipboard', 'AlarmManager', 'startForeground',
                  'android.util.Log', 'cancelAll', 'setExtras', 'getExtras', 'android.app.Notification'):
    if forbidden in source:
        raise SystemExit('Forbidden dependency in SyncJob.java: ' + forbidden)

STUBS = {
    'android/content/Context.java': '''package android.content;
public class Context {
    public static final String JOB_SCHEDULER_SERVICE = "jobscheduler";
    public Object getSystemService(String name) { return null; }
}
''',
    'android/content/ComponentName.java': '''package android.content;
public final class ComponentName {
    public final String className;
    public ComponentName(Context context, Class<?> cls) { className = cls.getName(); }
}
''',
    'android/os/Looper.java': '''package android.os;
public final class Looper {
    private static final Looper MAIN = new Looper();
    public static Looper getMainLooper() { return MAIN; }
}
''',
    'android/os/Handler.java': '''package android.os;
import java.util.*;
public class Handler {
    static final List<Runnable> MAIN_QUEUE = Collections.synchronizedList(new ArrayList<Runnable>());
    private final Looper looper;
    public Handler(Looper looper) { this.looper = looper; }
    public boolean post(Runnable r) { MAIN_QUEUE.add(r); return true; }
    public static int queued() { return MAIN_QUEUE.size(); }
    public static void drain() {
        while (true) {
            Runnable r;
            synchronized (MAIN_QUEUE) {
                if (MAIN_QUEUE.isEmpty()) return;
                r = MAIN_QUEUE.remove(0);
            }
            r.run();
        }
    }
}
''',
    'android/app/job/JobInfo.java': '''package android.app.job;
import android.content.ComponentName;
public final class JobInfo {
    public static final int NETWORK_TYPE_ANY = 1;
    public static final int BACKOFF_POLICY_LINEAR = 1;
    public static final int BACKOFF_POLICY_EXPONENTIAL = 2;
    public final int id, networkType, backoffPolicy;
    public final boolean persisted;
    public final long periodicMillis, minBackoffMillis;
    public final String component;
    private JobInfo(Builder b) {
        id = b.id;
        component = b.component == null ? null : b.component.className;
        persisted = b.persisted;
        networkType = b.networkType;
        periodicMillis = b.periodicMillis;
        minBackoffMillis = b.minBackoffMillis;
        backoffPolicy = b.backoffPolicy;
    }
    public static JobInfo testJob(int id) { return new Builder(id, null).build(); }
    public static final class Builder {
        final int id;
        final ComponentName component;
        boolean persisted;
        int networkType, backoffPolicy;
        long periodicMillis, minBackoffMillis;
        public Builder(int id, ComponentName service) { this.id = id; component = service; }
        public Builder setPersisted(boolean p) { persisted = p; return this; }
        public Builder setRequiredNetworkType(int t) { networkType = t; return this; }
        public Builder setPeriodic(long ms) { periodicMillis = ms; return this; }
        public Builder setBackoffCriteria(long ms, int policy) { minBackoffMillis = ms; backoffPolicy = policy; return this; }
        public JobInfo build() { return new JobInfo(this); }
    }
}
''',
    'android/app/job/JobScheduler.java': '''package android.app.job;
public abstract class JobScheduler {
    public static final int RESULT_SUCCESS = 1;
    public static final int RESULT_FAILURE = 0;
    public abstract int schedule(JobInfo job);
    public abstract void cancel(int jobId);
    public abstract JobInfo getPendingJob(int jobId);
}
''',
    'android/app/job/JobParameters.java': '''package android.app.job;
public final class JobParameters {
    private final int id;
    public JobParameters(int id) { this.id = id; }
    public int getJobId() { return id; }
}
''',
    'android/app/job/JobService.java': '''package android.app.job;
import android.content.Context;
import java.util.*;
public abstract class JobService extends Context {
    public static Context APP;
    public static Runnable insideFinish;
    public static final List<Finish> FINISHES = Collections.synchronizedList(new ArrayList<Finish>());
    public static final class Finish {
        public final int id;
        public final boolean retry;
        public final Thread thread;
        Finish(int id, boolean retry, Thread thread) { this.id = id; this.retry = retry; this.thread = thread; }
    }
    public Context getApplicationContext() { return APP; }
    public abstract boolean onStartJob(JobParameters params);
    public abstract boolean onStopJob(JobParameters params);
    public void jobFinished(JobParameters params, boolean needsReschedule) {
        if (insideFinish != null) insideFinish.run();
        FINISHES.add(new Finish(params.getJobId(), needsReschedule, Thread.currentThread()));
    }
    public void onDestroy() {}
}
''',
    'app/paste3000/companion/DeviceSync.java': '''package app.paste3000.companion;
import android.content.Context;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
public final class DeviceSync {
    public static final AtomicInteger CALLS = new AtomicInteger();
    public static final AtomicInteger DONE = new AtomicInteger();
    public static final AtomicBoolean CONCURRENT = new AtomicBoolean();
    public static volatile Thread WORKER_THREAD;
    public static volatile Context LAST_APP;
    public static volatile AtomicBoolean LAST_STOPPED;
    public static volatile CountDownLatch ENTERED, RELEASE;
    public static volatile boolean NEXT_RESULT, BLOCK, THROW;
    public static boolean runJob(Context app, AtomicBoolean stopped) {
        CALLS.incrementAndGet();
        if (!CONCURRENT.compareAndSet(false, true)) throw new AssertionError("Concurrent DeviceSync.runJob");
        WORKER_THREAD = Thread.currentThread();
        LAST_APP = app;
        LAST_STOPPED = stopped;
        try {
            CountDownLatch entered = ENTERED;
            if (entered != null) entered.countDown();
            CountDownLatch release = RELEASE;
            if (BLOCK && release != null) {
                try { release.await(); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
            }
            if (THROW) throw new IllegalStateException("synthetic failure");
            return NEXT_RESULT;
        } finally {
            CONCURRENT.set(false);
            DONE.incrementAndGet();
        }
    }
    public static void reset(boolean result, boolean block, boolean throwError) {
        CALLS.set(0);
        DONE.set(0);
        NEXT_RESULT = result;
        BLOCK = block;
        THROW = throwError;
        ENTERED = new CountDownLatch(1);
        RELEASE = new CountDownLatch(1);
        LAST_APP = null;
        LAST_STOPPED = null;
        WORKER_THREAD = null;
    }
}
''',
    'Job27Test.java': '''import android.app.job.JobService;
import android.app.job.*;
import android.content.*;
import android.os.Handler;
import app.paste3000.companion.DeviceSync;
import app.paste3000.companion.SyncJob;
import java.util.*;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

public final class Job27Test {
    static final class FakeContext extends Context {
        final JobScheduler js;
        FakeContext(JobScheduler js) { this.js = js; }
        @Override public Object getSystemService(String name) {
            return JOB_SCHEDULER_SERVICE.equals(name) ? js : null;
        }
    }
    static final class FakeScheduler extends JobScheduler {
        final Map<Integer, JobInfo> pending = new LinkedHashMap<Integer, JobInfo>();
        final List<JobInfo> schedules = new ArrayList<JobInfo>();
        final List<Integer> cancels = new ArrayList<Integer>();
        int overwrites;
        @Override public int schedule(JobInfo job) {
            schedules.add(job);
            if (pending.containsKey(job.id)) overwrites++;
            pending.put(job.id, job);
            return RESULT_SUCCESS;
        }
        @Override public void cancel(int id) { cancels.add(id); pending.remove(id); }
        @Override public JobInfo getPendingJob(int id) { return pending.get(id); }
    }
    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }
    static void await(java.util.concurrent.CountDownLatch latch) {
        try { if (!latch.await(5, TimeUnit.SECONDS)) throw new AssertionError("latch timeout"); }
        catch (InterruptedException e) { throw new AssertionError(e); }
    }
    static void awaitDone(int count) {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        while ((DeviceSync.DONE.get() < count || Handler.queued() < count) && System.nanoTime() < end) {
            try { Thread.sleep(2); } catch (InterruptedException e) { throw new AssertionError(e); }
        }
        check(DeviceSync.DONE.get() >= count && Handler.queued() >= count, "DeviceSync done " + count);
    }
    public static void main(String[] args) throws Exception {
        FakeScheduler js = new FakeScheduler();
        FakeContext ctx = new FakeContext(js);
        JobService.APP = ctx;
        Thread main = Thread.currentThread();

        check(SyncJob.schedule(ctx), "schedule");
        check(js.schedules.size() == 1, "one periodic schedule");
        JobInfo periodic = js.schedules.get(0);
        check(periodic.persisted, "periodic persisted");
        check(periodic.networkType == JobInfo.NETWORK_TYPE_ANY, "periodic network any");
        check(periodic.periodicMillis == 15L * 60 * 1000, "periodic 15 min");
        check(periodic.component != null && periodic.component.endsWith(".SyncJob"), "component SyncJob");
        check(SyncJob.schedule(ctx) && js.schedules.size() == 1 && js.overwrites == 0, "periodic not reset");

        check(SyncJob.kick(ctx), "kick");
        check(js.schedules.size() == 2, "one kick schedule");
        JobInfo kick = js.schedules.get(1);
        check(kick.id != periodic.id, "distinct kick id");
        check(kick.persisted && kick.networkType == JobInfo.NETWORK_TYPE_ANY, "kick persisted + any");
        check(kick.periodicMillis == 0L && kick.minBackoffMillis > 0L && kick.backoffPolicy != 0, "kick backoff");
        check(SyncJob.kick(ctx) && js.schedules.size() == 2 && js.overwrites == 0, "kick dedupe");

        js.pending.put(999, JobInfo.testJob(999));
        SyncJob.cancel(ctx);
        check(js.cancels.size() == 2 && js.cancels.contains(periodic.id) && js.cancels.contains(kick.id), "cancel only two ids");
        check(js.pending.containsKey(999), "foreign job untouched");
        check(SyncJob.schedule(ctx) && SyncJob.kick(ctx), "reschedule after cancel");

        // Normal completion: work on worker thread, jobFinished on main thread.
        JobService.FINISHES.clear();
        DeviceSync.reset(false, false, false);
        JobParameters p1 = new JobParameters(periodic.id);
        long start = System.nanoTime();
        check(new SyncJob().onStartJob(p1), "onStartJob true");
        check(TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start) < 1000, "fast main thread");
        awaitDone(1);
        Handler.drain();
        check(DeviceSync.CALLS.get() == 1 && DeviceSync.LAST_APP == ctx, "runJob with app context");
        check(DeviceSync.WORKER_THREAD != main, "work off main thread");
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).id == periodic.id
                && !JobService.FINISHES.get(0).retry && JobService.FINISHES.get(0).thread == main, "jobFinished main, no retry");

        // Both ids may be active before either completion reaches the main looper.
        JobService.FINISHES.clear();
        DeviceSync.reset(false, true, false);
        SyncJob together = new SyncJob();
        check(together.onStartJob(new JobParameters(periodic.id)), "concurrent periodic");
        await(DeviceSync.ENTERED);
        check(together.onStartJob(new JobParameters(kick.id)), "concurrent kick");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(2);
        Handler.drain();
        check(JobService.FINISHES.size() == 2 && JobService.FINISHES.get(0).id == periodic.id
                && JobService.FINISHES.get(1).id == kick.id, "both jobs must finish");

        // Retry result.
        JobService.FINISHES.clear();
        DeviceSync.reset(true, false, false);
        JobParameters p2 = new JobParameters(kick.id);
        check(new SyncJob().onStartJob(p2), "retry onStartJob");
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).retry, "retry propagated");

        // Stop, no jobFinished after stop, no cancel/overwrite of active job, old generation cannot finish new one.
        JobService.FINISHES.clear();
        DeviceSync.reset(false, true, false);
        JobParameters p3 = new JobParameters(periodic.id);
        SyncJob s3 = new SyncJob();
        check(s3.onStartJob(p3), "stop case start");
        await(DeviceSync.ENTERED);
        check(s3.onStopJob(p3), "onStopJob true");
        AtomicBoolean stopped1 = DeviceSync.LAST_STOPPED;
        check(stopped1 != null && stopped1.get(), "exact instance stopped");
        js.cancel(kick.id);
        int schedulesBefore = js.schedules.size(), cancelsBefore = js.cancels.size();
        check(SyncJob.kick(ctx), "kick while active");
        check(js.schedules.size() == schedulesBefore && js.cancels.size() == cancelsBefore, "active job not cancelled/overwritten");
        DeviceSync.BLOCK = false;
        JobParameters p4 = new JobParameters(periodic.id);
        check(new SyncJob().onStartJob(p4), "next same-id start");
        DeviceSync.RELEASE.countDown();
        awaitDone(2);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).id == periodic.id, "only new generation finished");
        check(DeviceSync.LAST_STOPPED != stopped1 && !DeviceSync.LAST_STOPPED.get(), "new generation not stopped");

        // onDestroy suppresses stale callback.
        JobService.FINISHES.clear();
        DeviceSync.reset(false, true, false);
        JobParameters p5 = new JobParameters(kick.id);
        SyncJob s5 = new SyncJob();
        check(s5.onStartJob(p5), "destroy case start");
        await(DeviceSync.ENTERED);
        s5.onDestroy();
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.isEmpty(), "no jobFinished after onDestroy");

        // Exception becomes retryable.
        JobService.FINISHES.clear();
        DeviceSync.reset(false, false, true);
        check(new SyncJob().onStartJob(new JobParameters(kick.id)), "throw case start");
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).retry, "exception -> retry");

        // Regression: kicks during execution coalesce into one deferred kick schedule,
        // even while getPendingJob(KICK_ID) still reports the old job after jobFinished.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js2 = new FakeScheduler();
        FakeContext ctx2 = new FakeContext(js2);
        JobService.APP = ctx2;
        js2.pending.put(0x5001, JobInfo.testJob(0x5001));
        DeviceSync.reset(false, true, false);
        SyncJob s2 = new SyncJob();
        JobParameters pp = new JobParameters(0x5000);
        check(s2.onStartJob(pp), "deferred start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx2) && SyncJob.kick(ctx2), "kick while periodic active");
        check(js2.schedules.isEmpty(), "no immediate schedule while active");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).id == 0x5000
                && !JobService.FINISHES.get(0).retry, "periodic finishes normally with deferred kick");
        check(js2.schedules.size() == 1 && js2.schedules.get(0).id == 0x5001, "one coalesced deferred kick");
        check(js2.schedules.get(0).persisted && js2.schedules.get(0).networkType == JobInfo.NETWORK_TYPE_ANY
                && js2.schedules.get(0).minBackoffMillis > 0L, "deferred kick params");

        // Regression: the one-shot kick job itself active also defers exactly once.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js3 = new FakeScheduler();
        FakeContext ctx3 = new FakeContext(js3);
        JobService.APP = ctx3;
        DeviceSync.reset(false, true, false);
        SyncJob s3b = new SyncJob();
        JobParameters pk = new JobParameters(0x5001);
        check(s3b.onStartJob(pk), "kick active start");
        await(DeviceSync.ENTERED);
        js3.pending.put(0x5001, JobInfo.testJob(0x5001));
        check(SyncJob.kick(ctx3) && SyncJob.kick(ctx3), "kick while one-shot active");
        check(js3.schedules.isEmpty(), "no schedule while one-shot active");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).id == 0x5001
                && !JobService.FINISHES.get(0).retry, "one-shot finishes normally");
        check(js3.schedules.size() == 1 && js3.schedules.get(0).id == 0x5001, "one-shot deferred schedule once");

        // The scheduler still reports the just-completed id until it processes jobFinished.
        JobService.FINISHES.clear();
        FakeScheduler closing = new FakeScheduler();
        FakeContext closingContext = new FakeContext(closing);
        JobService.APP = closingContext;
        closing.pending.put(0x5001, JobInfo.testJob(0x5001));
        DeviceSync.reset(false, false, false);
        JobService.insideFinish = () -> check(SyncJob.kick(closingContext), "submission during jobFinished");
        check(new SyncJob().onStartJob(new JobParameters(0x5001)), "finishing start");
        awaitDone(1);
        Handler.drain();
        JobService.insideFinish = null;
        check(closing.schedules.size() == 1, "kick swallowed inside jobFinished");

        // Cancel clears a deferred kick.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js4 = new FakeScheduler();
        FakeContext ctx4 = new FakeContext(js4);
        JobService.APP = ctx4;
        DeviceSync.reset(false, true, false);
        SyncJob s4 = new SyncJob();
        JobParameters pc = new JobParameters(0x5000);
        check(s4.onStartJob(pc), "cancel case start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx4), "kick before cancel");
        SyncJob.cancel(ctx4);
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(js4.schedules.isEmpty(), "cancel suppresses deferred kick");
        check(js4.cancels.size() == 2 && js4.cancels.contains(0x5000) && js4.cancels.contains(0x5001), "cancel two ids");

        // onStopJob clears a deferred kick and suppresses jobFinished.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js5 = new FakeScheduler();
        FakeContext ctx5 = new FakeContext(js5);
        JobService.APP = ctx5;
        DeviceSync.reset(false, true, false);
        SyncJob s5b = new SyncJob();
        JobParameters ps = new JobParameters(0x5000);
        check(s5b.onStartJob(ps), "stop-deferred start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx5), "kick before stop");
        check(s5b.onStopJob(ps), "stop returns true");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(js5.schedules.isEmpty(), "stop suppresses deferred kick");
        check(JobService.FINISHES.isEmpty(), "stop suppresses finish");

        // A stale generation must not finish or trigger the deferred kick; the current one does once.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js6 = new FakeScheduler();
        FakeContext ctx6 = new FakeContext(js6);
        JobService.APP = ctx6;
        DeviceSync.reset(false, true, false);
        JobParameters pg = new JobParameters(0x5000);
        SyncJob g1 = new SyncJob();
        check(g1.onStartJob(pg), "old generation start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx6), "kick during old generation");
        check(new SyncJob().onStartJob(pg), "new generation start");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(2);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).id == 0x5000, "only current generation finishes");
        check(js6.schedules.size() == 1 && js6.schedules.get(0).id == 0x5001, "deferred kick once after generation");

        // onDestroy clears a deferred kick.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js7 = new FakeScheduler();
        FakeContext ctx7 = new FakeContext(js7);
        JobService.APP = ctx7;
        DeviceSync.reset(false, true, false);
        SyncJob s7 = new SyncJob();
        JobParameters pd = new JobParameters(0x5000);
        check(s7.onStartJob(pd), "destroy-deferred start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx7), "kick before destroy");
        s7.onDestroy();
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(js7.schedules.isEmpty() && JobService.FINISHES.isEmpty(), "destroy suppresses deferred kick and finish");

        // Retry result is preserved alongside the coalesced schedule.
        Handler.drain();
        JobService.FINISHES.clear();
        FakeScheduler js8 = new FakeScheduler();
        FakeContext ctx8 = new FakeContext(js8);
        JobService.APP = ctx8;
        DeviceSync.reset(true, true, false);
        SyncJob s8 = new SyncJob();
        JobParameters pr = new JobParameters(0x5001);
        check(s8.onStartJob(pr), "retry-deferred start");
        await(DeviceSync.ENTERED);
        check(SyncJob.kick(ctx8), "kick before retry finish");
        DeviceSync.BLOCK = false;
        DeviceSync.RELEASE.countDown();
        awaitDone(1);
        Handler.drain();
        check(JobService.FINISHES.size() == 1 && JobService.FINISHES.get(0).retry, "retry preserved with deferred");
        check(js8.schedules.size() == 1 && js8.schedules.get(0).id == 0x5001, "deferred kick still scheduled on retry");

        System.out.println("PASS job27: schedule, kick, cancel, overlap, retry, stop, generation, destroy, threads");
    }
}
''',
}


def main():
    if len(sys.argv) != 2:
        raise SystemExit('usage: python test_job.py <temp-dir>')
    if not SDK.is_file():
        raise SystemExit('Missing Android 35 android.jar: ' + str(SDK))
    with TemporaryDirectory(dir=sys.argv[1]) as temp:
        api, run = Path(temp) / 'api', Path(temp) / 'run'
        api.mkdir()
        run.mkdir()
        sources = []
        for rel, text in STUBS.items():
            path = run / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding='utf-8')
            sources.append(str(path))
        if not os.environ.get('PASTE3000_JOB_SKIP_API'):
            # Compile the production source against the real Android 35 API (DeviceSync comes from the app).
            subprocess.run(['javac', '-encoding', 'UTF-8', '-source', '8', '-target', '8',
                            '-bootclasspath', str(SDK), '-classpath', str(SDK.parents[2] / 'build-tools/35.0.0/core-lambda-stubs.jar'),
                            '-d', str(api), str(JOB),
                            str(run / 'app/paste3000/companion/DeviceSync.java')], check=True)
        # Compile the same production source with minimal framework doubles and run it.
        subprocess.run(['javac', '-encoding', 'UTF-8', '--release', '8', '-d', str(run),
                        str(JOB), *sources], check=True)
        subprocess.run(['java', '-cp', str(run), 'Job27Test'], check=True)


if __name__ == '__main__':
    main()
