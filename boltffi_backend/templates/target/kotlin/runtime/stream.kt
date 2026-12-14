private const val BOLTFFI_STREAM_POLL_CLOSED: Byte = 1

/** Frees the native handle once the owner and every in-flight native call have released it. */
internal class BoltFfiStreamHandle(private val handle: Long, private val free: (Long) -> Unit) {
    private val leases = java.util.concurrent.atomic.AtomicInteger(1)

    fun acquire(): Boolean {
        while (true) {
            val current = leases.get()
            if (current == 0) return false
            if (leases.compareAndSet(current, current + 1)) return true
        }
    }

    fun release() {
        if (leases.decrementAndGet() == 0) free(handle)
    }
}

internal class BoltFfiStreamContext(
    private val scope: kotlinx.coroutines.CoroutineScope,
    private val subscription: Long,
    private val batchSize: Long,
    private val popBatch: (Long, Long) -> ByteArray?,
    private val poll: (Long, Long) -> Unit,
    private val unsubscribe: (Long) -> Unit,
    free: (Long) -> Unit,
    private val processItems: suspend (ByteArray) -> Unit,
    private val finish: () -> Unit
) {
    private val lifecycle = java.util.concurrent.atomic.AtomicInteger(0)
    private val processing = java.util.concurrent.atomic.AtomicInteger(0)
    private val handle = BoltFfiStreamHandle(subscription, free)

    fun start() {
        registerPoll()
    }

    fun requestTermination() {
        terminate(invokeFinish = true)
    }

    private fun terminate(invokeFinish: Boolean) {
        var failure: Throwable? = null
        if (lifecycle.compareAndSet(0, 1)) {
            try {
                unsubscribe(subscription)
            } catch (error: Throwable) {
                failure = error
            } finally {
                lifecycle.compareAndSet(1, 2)
            }
        }
        try {
            finalizeIfIdle(invokeFinish)
        } catch (error: Throwable) {
            val existing = failure
            if (existing == null) {
                failure = error
            } else {
                existing.addSuppressed(error)
            }
        }
        val currentFailure = failure
        if (currentFailure != null) {
            throw currentFailure
        }
    }

    private fun registerPoll() {
        if (!lifecycle.compareAndSet(0, 0)) {
            finalizeIfIdle()
            return
        }
        scope.launch {
            val pollResult = try {
                kotlinx.coroutines.suspendCancellableCoroutine { continuation ->
                    if (!handle.acquire()) {
                        continuation.resumeWith(Result.success(BOLTFFI_STREAM_POLL_CLOSED))
                        return@suspendCancellableCoroutine
                    }
                    val continuationHandle = boltffiContinuationMap.insert(continuation)
                    continuation.invokeOnCancellation {
                        boltffiContinuationMap.remove(continuationHandle)
                    }
                    try {
                        poll(subscription, continuationHandle)
                    } catch (error: Throwable) {
                        boltffiContinuationMap.remove(continuationHandle)
                        throw error
                    } finally {
                        handle.release()
                    }
                }
            } catch (error: Throwable) {
                try {
                    terminate(invokeFinish = false)
                } catch (terminationFailure: Throwable) {
                    error.addSuppressed(terminationFailure)
                }
                throw error
            }
            handlePoll(pollResult)
        }
    }

    private suspend fun handlePoll(pollResult: Byte) {
        val closed = pollResult == BOLTFFI_STREAM_POLL_CLOSED
        if (!processing.compareAndSet(0, 1)) {
            finalizeIfIdle()
            return
        }
        var failure: Throwable? = null
        try {
            if (lifecycle.compareAndSet(0, 0)) {
                drain()
            }
        } catch (error: Throwable) {
            failure = error
        } finally {
            processing.compareAndSet(1, 0)
            try {
                finalizeIfIdle(invokeFinish = failure == null)
            } catch (releaseFailure: Throwable) {
                val existing = failure
                if (existing == null) {
                    failure = releaseFailure
                } else {
                    existing.addSuppressed(releaseFailure)
                }
            }
        }
        val activeFailure = failure
        if (activeFailure != null) {
            try {
                terminate(invokeFinish = false)
            } catch (terminationFailure: Throwable) {
                activeFailure.addSuppressed(terminationFailure)
            }
            throw activeFailure
        }
        if (closed) {
            requestTermination()
            return
        }
        if (lifecycle.compareAndSet(0, 0)) {
            registerPoll()
        }
    }

    private suspend fun drain() {
        while (lifecycle.compareAndSet(0, 0)) {
            val bytes = popBatch(subscription, batchSize)
                ?: throw IllegalStateException("BoltFFI stream pop_batch returned null")
            if (bytes.isEmpty()) return
            processItems(bytes)
        }
    }

    private fun finalizeIfIdle(invokeFinish: Boolean = true) {
        if (!processing.compareAndSet(0, 0)) return
        if (!lifecycle.compareAndSet(2, 3)) return
        var failure: Throwable? = null
        try {
            handle.release()
        } catch (error: Throwable) {
            failure = error
        }
        if (invokeFinish) {
            try {
                finish()
            } catch (error: Throwable) {
                val existing = failure
                if (existing == null) {
                    failure = error
                } else {
                    existing.addSuppressed(error)
                }
            }
        }
        val currentFailure = failure
        if (currentFailure != null) {
            throw currentFailure
        }
    }
}
