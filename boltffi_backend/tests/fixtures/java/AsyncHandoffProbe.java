package com.boltffi.demo;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

public final class AsyncHandoffProbe {
    private static final AtomicInteger submissions = new AtomicInteger();

    public static void main(String[] args) throws Exception {
        // Entering a scope alone must not freeze the module configuration.
        BoltFfiAsync.withExecutor(task -> { throw new AssertionError("scope leaked"); }, () -> 1);
        BoltFfiAsync.configureExecutor(task -> {
            submissions.incrementAndGet();
            task.run();
            task.run(); // Even a broken executor cannot advance the same poll twice.
        });
        inlineAndFailedPolls();
        ExecutorService workers = Executors.newFixedThreadPool(8);
        try {
            concurrentRegistrations(workers);
            cancelDuringRepoll(workers);
            enqueueThenThrow();
        } finally {
            workers.shutdownNow();
        }
    }

    private static void inlineAndFailedPolls() throws Exception {
        AtomicInteger polls = new AtomicInteger();
        AtomicInteger frees = new AtomicInteger();
        AtomicInteger cancels = new AtomicInteger();
        CompletableFuture<Integer> result = BoltFfiAsync.call(-1, () -> 1L,
            (f, h) -> BoltFfiAsync.resume(h, (byte) (polls.incrementAndGet() <= 20000 ? 1 : 0)),
            f -> 42, f -> cancels.incrementAndGet(), f -> frees.incrementAndGet());
        check(result.get(5, TimeUnit.SECONDS) == 42 && polls.get() == 20001, "inline loop");
        check(submissions.get() == 0 && frees.get() == 1 && cancels.get() == 0, "inline lifecycle");

        for (boolean wake : new boolean[] {false, true}) {
            AtomicLong handle = new AtomicLong();
            RuntimeException error = new RuntimeException();
            CompletableFuture<Integer> failed = BoltFfiAsync.call(-1, () -> 2L, (f, h) -> {
                handle.set(h);
                if (wake) BoltFfiAsync.resume(h, (byte) 0);
                throw error;
            }, f -> 0, f -> cancels.incrementAndGet(), f -> frees.incrementAndGet());
            expectFailure(failed, error);
            checkRemoved(handle.get());
            BoltFfiAsync.resume(handle.get(), (byte) 0);
        }
        check(cancels.get() == 2 && frees.get() == 3 && submissions.get() == 0, "poll failure");
    }

    private static final class Pending {
        long handle;
        final AtomicInteger cancels = new AtomicInteger();
        final AtomicInteger completes = new AtomicInteger();
        final AtomicInteger frees = new AtomicInteger();
        final CompletableFuture<Long> result;

        Pending(long id) {
            result = BoltFfiAsync.call(-1, () -> id, (f, h) -> handle = h, f -> {
                completes.incrementAndGet();
                return f;
            }, f -> cancels.incrementAndGet(), f -> frees.incrementAndGet());
        }

        void wake() { BoltFfiAsync.resume(handle, (byte) 0); }
    }

    private static void concurrentRegistrations(ExecutorService workers) throws Exception {
        // Keep several pages live, reuse the slots, then race stale and current wakes.
        List<Pending> previous = new ArrayList<>();
        for (int round = 0; round < 3; round++) {
            List<Future<Pending>> starts = new ArrayList<>();
            for (int i = 0; i < 4096; i++) {
                final long id = i;
                starts.add(workers.submit(() -> new Pending(id)));
            }
            List<Pending> current = new ArrayList<>();
            for (Future<Pending> start : starts) current.add(start.get(10, TimeUnit.SECONDS));
            for (Pending old : previous) old.wake();
            List<Future<?>> tasks = new ArrayList<>();
            for (Pending p : current) {
                check(!p.result.isDone(), "stale wake");
                tasks.add(workers.submit(() -> p.result.cancel(false)));
                tasks.add(workers.submit(p::wake));
                tasks.add(workers.submit(p::wake));
            }
            for (Future<?> task : tasks) task.get(10, TimeUnit.SECONDS);
            for (int i = 0; i < current.size(); i++) {
                Pending p = current.get(i);
                if (!p.result.isCancelled()) check(p.result.get(5, TimeUnit.SECONDS) == i, "wrong future");
                check(p.frees.get() == 1 && p.cancels.get() + p.completes.get() == 1, "cleanup");
                check(p.result.isCancelled() == (p.cancels.get() == 1), "cancel outcome");
                checkRemoved(p.handle);
            }
            previous = current;
        }
    }

    private static void cancelDuringRepoll(ExecutorService workers) throws Exception {
        CountDownLatch entered = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        AtomicLong handle = new AtomicLong();
        AtomicInteger cancels = new AtomicInteger();
        AtomicInteger frees = new AtomicInteger();
        CompletableFuture<Integer> result = BoltFfiAsync.call(-1, () -> 1L, (f, h) -> {
            if (handle.getAndSet(h) != 0) {
                entered.countDown();
                try {
                    check(release.await(5, TimeUnit.SECONDS), "blocked poll");
                } catch (InterruptedException e) { throw new AssertionError(e); }
            }
        }, f -> 42, f -> cancels.incrementAndGet(), f -> frees.incrementAndGet());
        Future<?> wake = workers.submit(() -> BoltFfiAsync.resume(handle.get(), (byte) 1));
        try {
            check(entered.await(5, TimeUnit.SECONDS), "repoll");
            check(result.cancel(false), "cancel during poll");
            check(cancels.get() == 0 && frees.get() == 0, "early release");
        } finally {
            release.countDown();
        }
        wake.get(5, TimeUnit.SECONDS);
        checkRemoved(handle.get());
        check(cancels.get() == 1 && frees.get() == 1, "deferred release");
    }

    private static void enqueueThenThrow() throws Exception {
        AtomicReference<Runnable> stale = new AtomicReference<>();
        RejectedExecutionException error = new RejectedExecutionException();
        for (byte status : new byte[] {0, 1}) {
            Pending p = BoltFfiAsync.withExecutor(task -> {
                stale.set(task);
                throw error;
            }, () -> new Pending(1));
            BoltFfiAsync.resume(p.handle, status);
            expectFailure(p.result, error);
            stale.getAndSet(null).run();
            check(p.frees.get() == 1 && p.cancels.get() == status && p.completes.get() == 0, "rejection");
        }
    }

    private static void checkRemoved(long handle) throws Exception {
        java.lang.reflect.Method take = BoltFfiAsync.class.getDeclaredMethod("take", long.class);
        take.setAccessible(true);
        check(take.invoke(null, handle) == null, "leaked continuation");
    }

    private static void expectFailure(CompletableFuture<?> result, Throwable expected) throws Exception {
        try {
            result.get(5, TimeUnit.SECONDS);
            throw new AssertionError("expected failure");
        } catch (ExecutionException e) {
            check(e.getCause() == expected, "wrong failure");
        }
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
