package com.boltffi.demo

import com.boltffi.legacy.Countdown as JavaCountdown
import com.boltffi.legacy.Timing as JavaTiming
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.time.Duration.Companion.nanoseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant

// Compile these calls without loading a native library.
fun checkCountdownConstructors() {
    Countdown(1.seconds).close()
    Countdown(null).close()
    Countdown.fromSeconds(1uL).close()
    JavaCountdown(java.time.Duration.ofSeconds(1)).close()
    JavaCountdown(1uL).close()
}

private fun encoded(durationNanos: Int = 25, epochSeconds: Long = -1, instantNanos: Int = 500_000_001) =
    ByteBuffer.allocate(24).order(ByteOrder.LITTLE_ENDIAN)
        .putLong(3).putInt(durationNanos).putLong(epochSeconds).putInt(instantNanos).array()

fun main() {
    val legacy = JavaTiming(
        java.time.Duration.ofSeconds(3, 25),
        java.time.Instant.ofEpochSecond(-1, 500_000_001),
    )
    val timing = Timing(3.seconds + 25.nanoseconds, Instant.fromEpochSeconds(-1, 500_000_001))
    check(timing.toByteArray().contentEquals(encoded()))
    check(Timing.fromByteArray(legacy.toByteArray()) == timing)
    check(JavaTiming.fromByteArray(timing.toByteArray()) == legacy)

    // Kotlin would otherwise normalize the extra nanoseconds or clamp the timestamp.
    val invalid = listOf(
        encoded(durationNanos = 1_000_000_000),
        encoded(instantNanos = 1_000_000_000),
        encoded(epochSeconds = Long.MAX_VALUE),
    )
    for (bytes in invalid) {
        check(runCatching { Timing.fromByteArray(bytes) }.exceptionOrNull() is IllegalArgumentException)
    }
}
