import dev.boltffi.scope.WorkerScope;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

// From this fixture, run boltffi pack java --deny-skipped and compile
// Smoke.java with the generated sources. Run java -Xcheck:jni with the
// classes and dist/java on the classpath. Pass true for JNI glue compiled
// with BOLTFFI_JNI_WORKER_SCOPES and false for the default build.
public final class Smoke {
    public static void main(String[] args) throws Exception {
        boolean enabled = Boolean.parseBoolean(args[0]);
        int count = enabled ? 10000 : 20;
        Thread caller = Thread.currentThread();
        int same = WorkerScope.onCaller((i, s) ->
            i == -1 && s.equals("caller") && Thread.currentThread() == caller ? 1 : 0);
        if (same != 1) throw new AssertionError("caller attachment");

        Thread[] first = new Thread[1];
        int hits = WorkerScope.onWorker((i, s) -> {
            Thread current = Thread.currentThread();
            if (i == 0) first[0] = current;
            if (i == count) return s.equals("after") && current != first[0] ? 1 : 0;
            boolean reused = current == first[0];
            return s.equals("worker") && current.isDaemon() == enabled
                && reused == (enabled || i == 0) ? 1 : 0;
        }, count);
        if (hits != count + 1 || first[0].isAlive()) throw new AssertionError("worker scope " + hits);
        int recovered = WorkerScope.onWorker((i, s) -> {
            if (i == 1) throw new IllegalArgumentException("expected callback failure");
            return WorkerScope.onCaller((nested, text) -> nested == -1 ? 1 : 0);
        }, 3);
        if (recovered != 3) throw new AssertionError("nested callback after failure " + recovered);
        var gate = new CountDownLatch(1);
        var released = new CountDownLatch(1);
        var wakeThread = new AtomicReference<Thread>();
        var beforeWake = new AtomicReference<Thread>();
        var afterWake = new AtomicReference<Thread>();
        WorkerScope.configureAsyncExecutor(task -> {
            wakeThread.set(Thread.currentThread());
            task.run();
        });
        var future = WorkerScope.onWake((step, payload) -> {
            if (step == 0) {
                beforeWake.set(Thread.currentThread());
                try {
                    if (!gate.await(5, TimeUnit.SECONDS)) return 0;
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                }
            } else {
                afterWake.set(Thread.currentThread());
                released.countDown();
            }
            return 1;
        });
        gate.countDown();
        if (future.get(5, TimeUnit.SECONDS) != 42 || !released.await(5, TimeUnit.SECONDS))
            throw new AssertionError("missing wake");
        if (wakeThread.get() == null || (beforeWake.get() == wakeThread.get()) != enabled ||
            (afterWake.get() == wakeThread.get()) != enabled)
            throw new AssertionError("async attachment");
        afterWake.get().join(5000);
        if (afterWake.get().isAlive()) throw new AssertionError("worker did not exit");
        System.out.println("WorkerScope enabled=" + enabled + " passed");
    }
}
