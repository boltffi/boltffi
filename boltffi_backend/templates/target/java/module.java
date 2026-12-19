package {{ package }};
{%- for import in imports %}

{{ import }}
{%- endfor %}

final class {{ native_owner }} {
    static void ensureInitialized() {}
{{ loader }}

    private {{ native_owner }}() {}
{%- for method in native_methods %}

{{ method }}
{%- endfor %}
}
{%- for helper in helpers %}

{{ helper }}
{%- endfor %}

public final class {{ file }} {
    private {{ file }}() {}
{%- if let Some(api) = async_api %}

    /** A generated asynchronous operation identifier. */
    public static final class {{ api.operation }} {
        private final int index;
        {{ api.operation }}(int index) { this.index = index; }
    }

    /** A generated group of asynchronous operations belonging to one owner. */
    public static final class {{ api.group }} {
        private final int[] indices;
        {{ api.group }}(int[] indices) { this.indices = indices.clone(); }
    }

    /**
     * Immutable executor selection for this module. Operation settings override
     * group settings, which override the default executor. A scoped executor
     * overrides all three.
     */
    public static final class {{ api.config }} {
        private final BoltFfiAsync.Settings settings;

        private {{ api.config }}(BoltFfiAsync.Settings settings) { this.settings = settings; }

        public static {{ api.builder }} builder() { return new {{ api.builder }}(); }

        /** Builds a configuration. Builders may be reused after building. */
        public static final class {{ api.builder }} {
            private java.util.concurrent.Executor fallback;
            private final java.util.concurrent.Executor[] groups = new java.util.concurrent.Executor[{{ api.operation_count }}];
            private final java.util.concurrent.Executor[] operations = new java.util.concurrent.Executor[{{ api.operation_count }}];

            private {{ api.builder }}() {}

            /** Selects the fallback for calls with no matching group or operation. */
            public {{ api.builder }} defaultExecutor(java.util.concurrent.Executor executor) {
                fallback = java.util.Objects.requireNonNull(executor, "executor");
                return this;
            }

            /** Configures an owner's operations without replacing individual overrides. */
            public {{ api.builder }} executor({{ api.group }} group, java.util.concurrent.Executor executor) {
                java.util.Objects.requireNonNull(group, "group");
                java.util.Objects.requireNonNull(executor, "executor");
                for (int index : group.indices) groups[index] = executor;
                return this;
            }

            /** Configures one operation, regardless of the order of builder calls. */
            public {{ api.builder }} executor({{ api.operation }} operation, java.util.concurrent.Executor executor) {
                java.util.Objects.requireNonNull(operation, "operation");
                operations[operation.index] = java.util.Objects.requireNonNull(executor, "executor");
                return this;
            }

            public {{ api.config }} build() {
                return new {{ api.config }}(BoltFfiAsync.Settings.build(fallback, groups, operations));
            }
        }
    }

    /**
     * Selects the module configuration before the first asynchronous call.
     * Repeating the same configuration instance is allowed. Executors remain
     * owned by the caller. Keep them alive until calls finish. They must dispatch
     * off the calling thread and throw on rejection. Silent task drops can
     * leave futures pending indefinitely.
     */
    public static void {{ api.configure }}({{ api.config }} config) {
        BoltFfiAsync.configure(java.util.Objects.requireNonNull(config, "config").settings);
    }

    /**
     * Runs an action with an executor override on the current thread.
     * The previous override is restored even if the action throws. Calls
     * capture their executor at creation. Overrides do not propagate to other
     * threads. The action itself runs synchronously. Return a future to leave
     * the scope without waiting for completion. The first asynchronous call,
     * even inside a scope, fixes the module configuration.
     *
     * <p>Keep the executor available until all calls finish. It must submit work
     * off the calling thread and throw on rejection.
     */
    public static <T> T {{ api.with_executor }}(
        java.util.concurrent.Executor executor, java.util.function.Supplier<T> action
    ) {
        return BoltFfiAsync.withExecutor(executor, action);
    }

    /**
     * Selects the executor that resumes pending native futures in this module.
     * Call {@code {{ file }}.{{ api.configure_executor }}(executor)} before starting any
     * asynchronous call, including one that completes immediately. Passing the
     * same executor again is allowed. The default is a cached daemon thread pool.
     * This setting does not move the initial poll, Rust workers or stream delivery.
     *
     * <p>The caller owns the executor and must keep it available while calls
     * are active. Executors must dispatch work off the calling thread and
     * must report rejection by throwing. A rejected dispatch fails its future
     * and releases native resources on a recovery thread. Never silently discard
     * tasks or remove queued work during shutdown. A dropped resume can leave
     * a future pending indefinitely. Use an explicit executor for blocking
     * dependent stages.
     *
     * @param executor executor for asynchronous resumes
     * @throws NullPointerException if executor is null
     * @throws IllegalStateException if a different executor or the default was already selected
     */
    public static void {{ api.configure_executor }}(java.util.concurrent.Executor executor) {
        BoltFfiAsync.configureExecutor(executor);
    }
{%- if let Some(namespace) = api.namespace %}

{{ namespace }}
{%- endif %}
{%- endif %}
{%- for declaration in declarations %}

{{ declaration }}
{%- endfor %}
}
