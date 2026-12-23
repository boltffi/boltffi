package com.boltffi.demo

import kotlin.time.Duration
import kotlinx.coroutines.runBlocking

private val poolClass = Class.forName("com.boltffi.demo.WireWriterPool")
private val pool = poolClass.getDeclaredField("INSTANCE").apply { isAccessible = true }.get(null)
private val acquire = poolClass.getDeclaredMethod("acquire", Int::class.javaPrimitiveType).apply { isAccessible = true }

private fun borrow(): AutoCloseable = acquire.invoke(pool, 8) as AutoCloseable

private fun writerOf(borrowed: AutoCloseable): WireWriter =
    borrowed.javaClass.getDeclaredMethod("getWriter").apply { isAccessible = true }.invoke(borrowed) as WireWriter

private fun checkRejectedDurations() {
    // Simulate a reentrant call while the outer call still owns its writer.
    borrow().use { outer ->
        val cached = borrow().use { writerOf(it) }
        check(cached !== writerOf(outer))
        repeat(4) {
            check(runCatching { echoDuration(Duration.INFINITE) }.exceptionOrNull() is IllegalArgumentException)
        }
        check(borrow().use { writerOf(it) } === cached) { "Rejected duration leaked a writer" }

        val invalid = listOf(null, Duration.ZERO, Duration.INFINITE)
        val failure = runCatching { runBlocking { sendDurations(Duration.ZERO, invalid) } }
        check(failure.exceptionOrNull() is IllegalArgumentException)
        check(borrow().use { writerOf(it) } === cached) { "Failed to release all argument writers" }

        val handle = TimerBridge.create(Timer { Duration.INFINITE })
        try {
            check(runCatching { TimerCallbacks.delay(handle) }.exceptionOrNull() is IllegalArgumentException)
            check(borrow().use { writerOf(it) } === cached) { "Rejected callback result leaked a writer" }
        } finally {
            TimerCallbacks.free(handle)
        }
    }
}

fun main() {
    checkRejectedDurations()
    val small = borrow()
    val smallWriter = writerOf(small)
    small.close()
    val reused = borrow()
    check(writerOf(reused) === smallWriter)
    writerOf(reused).writeBytes(ByteArray(1024 * 1024 + 1))
    check(writerOf(reused).directBuffer().capacity() > 1024 * 1024)
    reused.close()
    val next = borrow()
    check(writerOf(next) !== smallWriter)
    check(writerOf(next).directBuffer().capacity() <= 1024 * 1024)
    next.close()
}
