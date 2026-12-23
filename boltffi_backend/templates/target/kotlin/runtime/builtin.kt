{% if duration -%}
{% if kotlin_time -%}
private fun WireReader.readDuration(): kotlin.time.Duration {
    val seconds = readI64()
    val nanos = readI32()
    require(seconds >= 0L && nanos in 0..999_999_999) { "Duration out of range" }
    val duration = with(kotlin.time.Duration.Companion) { seconds.seconds + nanos.nanoseconds }
    // Large Kotlin durations have millisecond precision or saturate to infinity.
    require(duration.isFinite() && duration.toComponents { s, ns -> s == seconds && ns == nanos }) {
        "Duration cannot be represented exactly by kotlin.time.Duration"
    }
    return duration
}

private fun WireWriter.writeDuration(value: kotlin.time.Duration) {
    require(value.isFinite() && !value.isNegative()) { "Duration must be finite and non-negative" }
    value.toComponents { seconds, nanos ->
        writeI64(seconds)
        writeI32(nanos)
    }
}
{% else -%}
private fun WireReader.readDuration(): java.time.Duration {
    val seconds = readI64()
    val nanos = readI32().toLong()
    require(seconds >= 0L) { "Duration out of range" }
    require(nanos >= 0L) { "Duration nanos out of range" }
    return java.time.Duration.ofSeconds(seconds, nanos)
}

private fun WireWriter.writeDuration(value: java.time.Duration) {
    require(value.seconds >= 0L) { "Invalid duration, must be non-negative" }
    require(value.nano >= 0) { "Invalid duration nanos" }
    writeI64(value.seconds)
    writeI32(value.nano)
}
{% endif %}
{% endif -%}
{% if instant -%}
{% if kotlin_time -%}
private fun WireReader.readInstant(): kotlin.time.Instant {
    val seconds = readI64()
    val nanos = readI32()
    val instant = kotlin.time.Instant.fromEpochSeconds(seconds, nanos)
    // fromEpochSeconds normalizes nanos and clamps timestamps outside its range.
    require(instant.epochSeconds == seconds && instant.nanosecondsOfSecond == nanos) {
        "Instant out of range"
    }
    return instant
}

private fun WireWriter.writeInstant(value: kotlin.time.Instant) {
    writeI64(value.epochSeconds)
    writeI32(value.nanosecondsOfSecond)
}
{% else -%}
private fun WireReader.readInstant(): java.time.Instant {
    val seconds = readI64()
    val nanos = readI32()
    require(nanos >= 0L) { "Instant nanos out of range" }
    return java.time.Instant.ofEpochSecond(seconds, nanos.toLong())
}

private fun WireWriter.writeInstant(value: java.time.Instant) {
    writeI64(value.epochSecond)
    writeI32(value.nano)
}
{% endif %}
{% endif -%}
{% if uuid -%}
private fun WireReader.readUuid(): java.util.UUID = java.util.UUID(readI64(), readI64())

private fun WireWriter.writeUuid(value: java.util.UUID) {
    writeI64(value.mostSignificantBits)
    writeI64(value.leastSignificantBits)
}

{% endif -%}
{% if uri -%}
private fun WireReader.readUri(): java.net.URI = java.net.URI.create(readString())

private fun WireWriter.writeUri(value: java.net.URI) {
    writeString(value.toString())
}
{% endif -%}
