package com.boltffi.demo

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

private class NativeCall {
    private val entered = CountDownLatch(1)
    private val closeReturned = CountDownLatch(1)
    private val returned = CountDownLatch(1)
    private val released = CountDownLatch(1)
    val unsubscribed = AtomicInteger()
    private val freed = AtomicInteger()
    @Volatile private var freedDuringCall = false

    fun holdUntilClosed() {
        entered.countDown()
        closeReturned.await(5, TimeUnit.SECONDS)
        freedDuringCall = freed.get() != 0
        returned.countDown()
    }

    fun free() {
        freed.incrementAndGet()
        released.countDown()
    }

    fun close(close: () -> Unit) {
        check(entered.await(5, TimeUnit.SECONDS)) { "native call entered" }
        close()
        closeReturned.countDown()
    }

    fun requireFreedAfterCall(call: String) {
        check(returned.await(5, TimeUnit.SECONDS)) { "$call returned" }
        check(released.await(5, TimeUnit.SECONDS)) { "$call released" }
        check(!freedDuringCall) { "$call freed the handle while in flight" }
        check(freed.get() == 1) { "$call freed once" }
    }
}

private fun batchCloseDuringWait() {
    val call = NativeCall()
    val subscription = PointsSubscription(
        handle = 31L,
        popBatch = { _, _ -> ByteArray(0) },
        wait = { _, _ ->
            call.holdUntilClosed()
            -1
        },
        unsubscribe = { call.unsubscribed.incrementAndGet() },
        free = { call.free() }
    )
    val waited = java.util.concurrent.CompletableFuture.supplyAsync { subscription.wait(100) }
    call.close { subscription.close() }
    call.requireFreedAfterCall("batch wait")
    check(waited.get(5, TimeUnit.SECONDS) == -1) { "batch wait result" }
    check(call.unsubscribed.get() == 1) { "batch close unsubscribes" }
}

private fun batchCallsAfterCloseSkipNative() {
    val nativeCalls = AtomicInteger()
    val subscription = PointsSubscription(
        handle = 32L,
        popBatch = { _, _ -> nativeCalls.incrementAndGet(); ByteArray(0) },
        wait = { _, _ -> nativeCalls.incrementAndGet(); 0 },
        unsubscribe = {},
        free = {}
    )
    subscription.close()
    check(subscription.popBatch().isEmpty()) { "closed batch values" }
    check(subscription.wait(10) == -1) { "closed batch wait" }
    check(nativeCalls.get() == 0) { "closed batch reached native" }
}

private fun callbackCloseDuringPoll() {
    val call = NativeCall()
    val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default)
    val context = BoltFfiStreamContext(
        scope = scope,
        subscription = 33L,
        batchSize = 16L,
        popBatch = { _, _ -> ByteArray(0) },
        poll = { _, _ -> call.holdUntilClosed() },
        unsubscribe = { call.unsubscribed.incrementAndGet() },
        free = { call.free() },
        processItems = {},
        finish = {}
    )
    context.start()
    call.close { context.requestTermination() }
    call.requireFreedAfterCall("callback poll")
}

private fun callbackDrainFailureTerminatesAndFreesHandle() {
    val unsubscribed = AtomicInteger()
    val freed = AtomicInteger()
    val finished = AtomicInteger()
    val released = CountDownLatch(1)
    val caught = java.util.concurrent.atomic.AtomicReference<Throwable?>()
    val failed = CountDownLatch(1)
    val handler = kotlinx.coroutines.CoroutineExceptionHandler { _, error ->
        caught.set(error)
        failed.countDown()
    }
    val scope = kotlinx.coroutines.CoroutineScope(
        kotlinx.coroutines.Dispatchers.Default + kotlinx.coroutines.SupervisorJob() + handler
    )
    val context = BoltFfiStreamContext(
        scope = scope,
        subscription = 34L,
        batchSize = 16L,
        popBatch = { _, _ -> byteArrayOf(1) },
        poll = { _, continuation -> BoltFfiAsync.resume(continuation, 0.toByte()) },
        unsubscribe = { unsubscribed.incrementAndGet() },
        free = {
            freed.incrementAndGet()
            released.countDown()
        },
        processItems = { throw IllegalStateException("callback failure") },
        finish = { finished.incrementAndGet() }
    )
    context.start()
    check(released.await(5, TimeUnit.SECONDS)) { "callback failure freed handle" }
    check(failed.await(5, TimeUnit.SECONDS)) { "callback failure propagated" }
    check(unsubscribed.get() == 1) { "callback failure unsubscribed once" }
    check(freed.get() == 1) { "callback failure freed once" }
    check(finished.get() == 0) { "callback failure did not invoke normal finish" }
    val error = caught.get()
    check(error is IllegalStateException && error.message == "callback failure") {
        "callback failure preserved original exception"
    }
}

private fun callbackPollFailureTerminatesAndFreesHandle() {
    val unsubscribed = AtomicInteger()
    val freed = AtomicInteger()
    val released = CountDownLatch(1)
    val caught = java.util.concurrent.atomic.AtomicReference<Throwable?>()
    val failed = CountDownLatch(1)
    val handler = kotlinx.coroutines.CoroutineExceptionHandler { _, error ->
        caught.set(error)
        failed.countDown()
    }
    val scope = kotlinx.coroutines.CoroutineScope(
        kotlinx.coroutines.Dispatchers.Default + kotlinx.coroutines.SupervisorJob() + handler
    )
    val context = BoltFfiStreamContext(
        scope = scope,
        subscription = 35L,
        batchSize = 16L,
        popBatch = { _, _ -> ByteArray(0) },
        poll = { _, _ -> throw IllegalStateException("poll failure") },
        unsubscribe = { unsubscribed.incrementAndGet() },
        free = {
            freed.incrementAndGet()
            released.countDown()
        },
        processItems = {},
        finish = {}
    )
    context.start()
    check(released.await(5, TimeUnit.SECONDS)) { "poll failure freed handle" }
    check(failed.await(5, TimeUnit.SECONDS)) { "poll failure propagated" }
    check(unsubscribed.get() == 1) { "poll failure unsubscribed once" }
    check(freed.get() == 1) { "poll failure freed once" }
    val error = caught.get()
    check(error is IllegalStateException && error.message == "poll failure") {
        "poll failure preserved original exception"
    }
}

fun main() {
    batchCloseDuringWait()
    batchCallsAfterCloseSkipNative()
    callbackCloseDuringPoll()
    callbackDrainFailureTerminatesAndFreesHandle()
    callbackPollFailureTerminatesAndFreesHandle()
}
