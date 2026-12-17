{%- if stream.async_delivery() %}
{{ stream.documentation() }}{% if let Some(receiver) = stream.receiver() %}fun {{ receiver }}.{{ stream.name() }}(){% else %}fun {{ stream.name() }}(){% endif %}: kotlinx.coroutines.flow.Flow<{{ stream.item() }}> = kotlinx.coroutines.flow.callbackFlow {
    val subscription = Native.{{ stream.subscribe() }}({% if stream.receiver().is_some() %}boltffiHandle(){% endif %})
    if (subscription == 0L) {
        close()
        return@callbackFlow
    }
    val context = BoltFfiStreamContext(
        scope = this,
        subscription = subscription,
        batchSize = 16L,
        popBatch = Native::{{ stream.pop_batch() }},
        poll = Native::{{ stream.poll() }},
        unsubscribe = Native::{{ stream.unsubscribe() }},
        free = Native::{{ stream.free() }},
        processItems = { bytes ->
{%- for statement in stream.item_setup() %}
            {{ statement }}
{%- endfor %}
            val items = {{ stream.items() }}
            items.forEach { item ->
                send(item)
            }
        },
        finish = { close() }
    )
    context.start()
    awaitClose { context.requestTermination() }
}
{%- endif %}
{%- if let Some(subscription) = stream.batch_subscription() %}
{{ stream.documentation() }}{% if let Some(receiver) = stream.receiver() %}fun {{ receiver }}.{{ stream.name() }}(){% else %}fun {{ stream.name() }}(){% endif %}: {{ subscription }} =
    {{ subscription }}(
        handle = Native.{{ stream.subscribe() }}({% if stream.receiver().is_some() %}boltffiHandle(){% endif %}),
        popBatch = Native::{{ stream.pop_batch() }},
        wait = Native::{{ stream.wait() }},
        unsubscribe = Native::{{ stream.unsubscribe() }},
        free = Native::{{ stream.free() }}
    )

class {{ subscription }}(
    private val handle: Long,
    private val popBatch: (Long, Long) -> ByteArray?,
    private val wait: (Long, Int) -> Int,
    private val unsubscribe: (Long) -> Unit,
    free: (Long) -> Unit
) : AutoCloseable {
    private val closed = java.util.concurrent.atomic.AtomicBoolean(false)
    private val lease = BoltFfiStreamHandle(handle, free)

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        if (handle == 0L) return
        try {
            unsubscribe(handle)
        } finally {
            lease.release()
        }
    }

    fun popBatch(maxCount: Long = 16L): List<{{ stream.item() }}> {
        if (handle == 0L || closed.get() || !lease.acquire()) return emptyList()
        val bytes = try {
            popBatch(handle, maxCount)
        } finally {
            lease.release()
        } ?: throw IllegalStateException("BoltFFI stream pop_batch returned null")
        if (bytes.isEmpty()) return emptyList()
{%- for statement in stream.item_setup() %}
        {{ statement }}
{%- endfor %}
        val items = {{ stream.items() }}
        return items
    }

    fun wait(timeout: Int): Int {
        if (handle == 0L || closed.get() || !lease.acquire()) return -1
        return try {
            wait(handle, timeout)
        } finally {
            lease.release()
        }
    }

    fun unsubscribe() {
        if (handle == 0L || closed.get() || !lease.acquire()) return
        try {
            unsubscribe(handle)
        } finally {
            lease.release()
        }
    }
}
{%- endif %}
{%- if let Some(cancellable) = stream.callback_cancellable() %}
{{ stream.documentation() }}{% if let Some(receiver) = stream.receiver() %}fun {{ receiver }}.{{ stream.name() }}(callback: ({{ stream.item() }}) -> Unit){% else %}fun {{ stream.name() }}(callback: ({{ stream.item() }}) -> Unit){% endif %}: {{ cancellable }} {
    val subscription = Native.{{ stream.subscribe() }}({% if stream.receiver().is_some() %}boltffiHandle(){% endif %})
    if (subscription == 0L) return {{ cancellable }} {}
    val context = BoltFfiStreamContext(
        scope = boltffiCallbackScope,
        subscription = subscription,
        batchSize = 16L,
        popBatch = Native::{{ stream.pop_batch() }},
        poll = Native::{{ stream.poll() }},
        unsubscribe = Native::{{ stream.unsubscribe() }},
        free = Native::{{ stream.free() }},
        processItems = { bytes ->
{%- for statement in stream.item_setup() %}
            {{ statement }}
{%- endfor %}
            val items = {{ stream.items() }}
            items.forEach { item ->
                callback(item)
            }
        },
        finish = {}
    )
    context.start()
    return {{ cancellable }} { context.requestTermination() }
}

class {{ cancellable }}(
    private val onCancel: () -> Unit = {}
) : AutoCloseable {
    private val cancelled = java.util.concurrent.atomic.AtomicBoolean(false)

    fun cancel() {
        if (!cancelled.compareAndSet(false, true)) return
        onCancel()
    }

    override fun close() {
        cancel()
    }
}
{%- endif %}
