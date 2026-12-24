@FunctionalInterface
interface BoltFfiFutureStart {
    long start();
}

@FunctionalInterface
interface BoltFfiFuturePoll {
    void poll(long future, long continuation);
}

@FunctionalInterface
interface BoltFfiFutureComplete<T> {
    T complete(long future);
}

@FunctionalInterface
interface BoltFfiFutureLifecycle {
    void apply(long future);
}

final class BoltFfiAsync {
    private static final byte READY = 0;

    // One atomic publication controls both configuration and the first use of scopes.
    // Only modules which actually use a scope ever read a ThreadLocal on the call path.
    private static final Settings DEFAULT = new Fixed(task -> DefaultExecutorHolder.INSTANCE.execute(task));
    private static final java.util.concurrent.atomic.AtomicReference<Resolver> RESOLVER =
        new java.util.concurrent.atomic.AtomicReference<>();
    private static final java.lang.ThreadLocal<java.util.concurrent.Executor> SCOPED =
        new java.lang.ThreadLocal<>();

    private interface Resolver {
        Settings settings();
        java.util.concurrent.Executor resolve(int index);
    }

    abstract static class Settings implements Resolver {
        @Override public final Settings settings() { return this; }

        static Settings build(java.util.concurrent.Executor fallback,
                              java.util.concurrent.Executor[] groups,
                              java.util.concurrent.Executor[] operations) {
            java.util.concurrent.Executor base = fallback != null ? fallback : DEFAULT.resolve(0);
            java.util.concurrent.Executor[] table = null;
            for (int i = 0; i < operations.length; i++) {
                java.util.concurrent.Executor choice = operations[i] != null ? operations[i] : groups[i];
                if (choice == null || choice == base) continue;
                if (table == null) {
                    table = new java.util.concurrent.Executor[operations.length];
                    java.util.Arrays.fill(table, base);
                }
                table[i] = choice;
            }
            return table == null ? new Fixed(base) : new Indexed(base, table);
        }
    }

    private static final class Fixed extends Settings {
        private final java.util.concurrent.Executor executor;
        Fixed(java.util.concurrent.Executor executor) { this.executor = executor; }
        @Override public java.util.concurrent.Executor resolve(int index) { return executor; }
    }

    private static final class Indexed extends Settings {
        private final java.util.concurrent.Executor fallback;
        private final java.util.concurrent.Executor[] table;

        Indexed(java.util.concurrent.Executor fallback, java.util.concurrent.Executor[] table) {
            this.fallback = fallback;
            this.table = table;
        }

        @Override public java.util.concurrent.Executor resolve(int index) {
            return index < 0 ? fallback : table[index];
        }
    }

    private static final class Scoped implements Resolver {
        private final Settings base;
        // A supplier can run before configuration without starting an async call.
        Scoped(Settings base) { this.base = base; }
        @Override public Settings settings() { return base; }
        @Override public java.util.concurrent.Executor resolve(int index) {
            java.util.concurrent.Executor override = SCOPED.get();
            return override != null ? override : base.resolve(index);
        }
    }

    private static final class DefaultExecutorHolder {
        private static final java.util.concurrent.Executor INSTANCE =
            java.util.concurrent.Executors.newCachedThreadPool(task -> {
                Thread thread = new Thread(task, "boltffi-async-resume");
                thread.setDaemon(true);
                return thread;
            });
    }

    private static final class RecoveryExecutorHolder {
        private static final java.util.concurrent.Executor INSTANCE =
            java.util.concurrent.Executors.newSingleThreadExecutor(task -> {
                Thread thread = new Thread(task, "boltffi-async-recovery");
                thread.setDaemon(true);
                return thread;
            });
    }

    private BoltFfiAsync() {}

    static void configure(Settings settings) {
        install(java.util.Objects.requireNonNull(settings, "settings"), false);
    }

    static void configureExecutor(java.util.concurrent.Executor executor) {
        install(new Fixed(java.util.Objects.requireNonNull(executor, "executor")), true);
    }

    private static void install(Settings settings, boolean byExecutor) {
        while (true) {
            Resolver current = RESOLVER.get();
            Settings selected = current == null ? null : current.settings();
            if (selected != null) {
                if (selected == settings) return;
                if (byExecutor && selected instanceof Fixed && selected.resolve(0) == settings.resolve(0)) return;
                throw new IllegalStateException("Async configuration is already selected");
            }
            Resolver next = current == null ? settings : new Scoped(settings);
            if (RESOLVER.compareAndSet(current, next)) return;
        }
    }

    static <T> T withExecutor(java.util.concurrent.Executor executor, java.util.function.Supplier<T> action) {
        java.util.Objects.requireNonNull(executor, "executor");
        java.util.Objects.requireNonNull(action, "action");
        while (true) {
            Resolver current = RESOLVER.get();
            if (current instanceof Scoped || RESOLVER.compareAndSet(current, new Scoped((Settings) current))) break;
        }
        java.util.concurrent.Executor previous = SCOPED.get();
        SCOPED.set(executor);
        try {
            return action.get();
        } finally {
            // Restore null too. Reuse the entry without retaining an executor on a pooled thread.
            SCOPED.set(previous);
        }
    }

    private static java.util.concurrent.Executor resolveExecutor(int index) {
        while (true) {
            Resolver current = RESOLVER.get();
            if (current != null && current.settings() != null) return current.resolve(index);
            Resolver next = current == null ? DEFAULT : new Scoped(DEFAULT);
            if (RESOLVER.compareAndSet(current, next)) return next.resolve(index);
        }
    }

    // Each page has one candidate slot per handle. A collision spills into the next
    // page. Pages never move, so a late callback can only remove its exact handle.
    // The registry allocates on growth only and holds no locks across native calls.
    private static final class Page {
        final java.util.concurrent.atomic.AtomicReferenceArray<Continuation> slots;
        final java.util.concurrent.atomic.AtomicReference<Page> next =
            new java.util.concurrent.atomic.AtomicReference<>();

        Page(int size) {
            slots = new java.util.concurrent.atomic.AtomicReferenceArray<>(size);
        }

        int slot(long handle) {
            // Spread periodic long-lived polls across slots even at the page size cap.
            return (int) (handle ^ (handle >>> 16) ^ (handle >>> 32)) & (slots.length() - 1);
        }

        Page overflow() {
            Page page = next.get();
            if (page != null) return page;
            Page created = new Page(java.lang.Math.min(65536, slots.length() * 2));
            return next.compareAndSet(null, created) ? created : next.get();
        }
    }

    private static final Page FIRST = new Page(256);
    private static final java.util.concurrent.atomic.AtomicLong NEXT_CONTINUATION =
        new java.util.concurrent.atomic.AtomicLong(1L);

    abstract static class Continuation {
        final long handle = NEXT_CONTINUATION.getAndIncrement();

        final void register() {
            for (Page page = FIRST; ; page = page.overflow()) {
                if (page.slots.compareAndSet(page.slot(handle), null, this)) return;
            }
        }

        final void discard() { take(handle); }
        abstract void wake(byte result);
    }

    private static Continuation take(long handle) {
        for (Page page = FIRST; page != null; page = page.next.get()) {
            int index = page.slot(handle);
            Continuation entry = page.slots.get(index);
            if (entry != null && entry.handle == handle) {
                return page.slots.compareAndSet(index, entry, null) ? entry : null;
            }
        }
        return null;
    }

    static void resume(long handle, byte result) {
        Continuation continuation = take(handle);
        if (continuation != null) continuation.wake(result);
    }

    static <T> java.util.concurrent.CompletableFuture<T> call(
        int index,
        BoltFfiFutureStart start,
        BoltFfiFuturePoll poll,
        BoltFfiFutureComplete<T> complete,
        BoltFfiFutureLifecycle cancel,
        BoltFfiFutureLifecycle free
    ) {
        java.util.concurrent.Executor executor = resolveExecutor(index);
        long future;
        try {
            future = start.start();
        } catch (Throwable error) {
            java.util.concurrent.CompletableFuture<T> failed =
                new java.util.concurrent.CompletableFuture<>();
            failed.completeExceptionally(error);
            return failed;
        }
        Operation<T> operation = new Operation<>(future, executor, poll, complete, cancel, free);
        operation.drive(new ActivePoll(operation));
        return operation;
    }

    static RuntimeException failure(
        Throwable failure,
        java.util.function.Supplier<byte[]> panic
    ) {
        try {
            byte[] message = panic.get();
            if (message != null && message.length != 0) {
                return new RuntimeException(
                    new String(message, java.nio.charset.StandardCharsets.UTF_8),
                    failure
                );
            }
        } catch (Throwable ignored) {}
        if (failure instanceof RuntimeException) return (RuntimeException) failure;
        return new RuntimeException(failure);
    }

    // A poll is both its registry entry and its executor task. The CAS from
    // POLLING to WAITING hands completion to the waking thread. Before that
    // point a wake only records the result and the polling thread consumes it.
    // A PENDING poll advances exactly once by linking to its successor, so
    // cancellation can follow a repoll without confusing two WAITING states.
    private interface Step {}
    private enum Phase implements Step {
        POLLING, WAITING, READY, PENDING, CANCEL_REQUESTED, CLOSED
    }

    private static final class ActivePoll extends Continuation implements Step, Runnable {
        private static final java.util.concurrent.atomic.AtomicReferenceFieldUpdater<ActivePoll, Step> STATE =
            java.util.concurrent.atomic.AtomicReferenceFieldUpdater.newUpdater(ActivePoll.class, Step.class, "state");
        private volatile Step state = Phase.POLLING;
        private final Operation<?> operation;

        ActivePoll(Operation<?> operation) { this.operation = operation; }

        @Override void wake(byte result) {
            Phase delivered = result == READY ? Phase.READY : Phase.PENDING;
            if (STATE.compareAndSet(this, Phase.POLLING, delivered)) return;
            if (!STATE.compareAndSet(this, Phase.WAITING, delivered)) return;
            try {
                operation.executor.execute(this);
            } catch (Throwable rejected) {
                // A submitter may enqueue or even run the task before throwing.
                // Only the winner of this same transition may clean up the handle.
                if (STATE.compareAndSet(this, delivered, Phase.CLOSED)) {
                    RecoveryExecutorHolder.INSTANCE.execute(
                        () -> operation.fail(rejected, delivered != Phase.READY)
                    );
                } else if (claimCancellation()) {
                    RecoveryExecutorHolder.INSTANCE.execute(operation::finishCancelled);
                }
            }
        }

        @Override public void run() {
            ActivePoll next = advance();
            if (next != null) operation.drive(next);
        }

        boolean handOff() {
            return STATE.compareAndSet(this, Phase.POLLING, Phase.WAITING);
        }

        private boolean claimCancellation() {
            return state == Phase.CANCEL_REQUESTED
                && STATE.compareAndSet(this, Phase.CANCEL_REQUESTED, Phase.CLOSED);
        }

        void pollFailed(Throwable failure) {
            discard();
            Step prior = STATE.getAndSet(this, Phase.CLOSED);
            if (prior == Phase.CANCEL_REQUESTED) operation.finishCancelled();
            else operation.fail(failure, true);
        }

        ActivePoll advance() {
            Step delivered = state;
            if (delivered == Phase.READY && STATE.compareAndSet(this, Phase.READY, Phase.CLOSED)) {
                operation.finishReady();
                return null;
            } else if (delivered == Phase.PENDING) {
                ActivePoll next = new ActivePoll(operation);
                if (STATE.compareAndSet(this, Phase.PENDING, next)) return next;
            }
            if (claimCancellation()) {
                // Cancellation during native poll can leave a registered, unwoken handle.
                discard();
                operation.finishCancelled();
            }
            return null;
        }

        boolean cancel() {
            ActivePoll current = this;
            while (true) {
                Step step = current.state;
                if (step instanceof ActivePoll) {
                    current = (ActivePoll) step;
                    continue;
                }
                if (step == Phase.READY || step == Phase.CLOSED) return false;
                if (step == Phase.CANCEL_REQUESTED) return true;
                if (step == Phase.WAITING) {
                    if (!STATE.compareAndSet(current, step, Phase.CLOSED)) continue;
                    current.discard();
                    operation.cancelAndFree();
                    return true;
                }
                // Polling still owns native access, or a pending wake is queued.
                // The driver/task performs cleanup once it is safe to release.
                if (STATE.compareAndSet(current, step, Phase.CANCEL_REQUESTED)) return true;
            }
        }
    }

    private static final class Operation<T> extends java.util.concurrent.CompletableFuture<T> {
        private final long future;
        private final java.util.concurrent.Executor executor;
        private final BoltFfiFuturePoll poll;
        private final BoltFfiFutureComplete<T> complete;
        private final BoltFfiFutureLifecycle cancel;
        private final BoltFfiFutureLifecycle free;
        private volatile ActivePoll active;

        Operation(
            long future,
            java.util.concurrent.Executor executor,
            BoltFfiFuturePoll poll,
            BoltFfiFutureComplete<T> complete,
            BoltFfiFutureLifecycle cancel,
            BoltFfiFutureLifecycle free
        ) {
            this.future = future;
            this.executor = executor;
            this.poll = poll;
            this.complete = complete;
            this.cancel = cancel;
            this.free = free;
        }

        void drive(ActivePoll current) {
            while (current != null) {
                active = current;
                if (current.claimCancellation()) {
                    finishCancelled();
                    return;
                }
                current.register();
                try {
                    poll.poll(future, current.handle);
                } catch (Throwable failure) {
                    current.pollFailed(failure);
                    return;
                }
                if (current.handOff()) return;
                current = current.advance();
            }
        }

        @Override public boolean cancel(boolean mayInterruptIfRunning) {
            ActivePoll current = active;
            return current != null && current.cancel() && super.cancel(mayInterruptIfRunning);
        }

        private void finishCancelled() {
            cancelAndFree();
            super.cancel(false);
        }

        private void fail(Throwable failure, boolean cancelNative) {
            if (cancelNative) cancelAndFree();
            else releaseFuture();
            completeExceptionally(failure);
        }

        private void finishReady() {
            try {
                complete(complete.complete(future));
            } catch (Throwable error) {
                completeExceptionally(error);
            } finally {
                releaseFuture();
            }
        }

        private void cancelAndFree() {
            try {
                cancel.apply(future);
            } catch (Throwable ignored) {}
            releaseFuture();
        }

        private void releaseFuture() {
            active = null;
            try {
                free.apply(future);
            } catch (Throwable ignored) {}
        }
    }
}
