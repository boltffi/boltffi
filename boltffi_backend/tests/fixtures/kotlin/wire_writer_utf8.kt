package com.boltffi.demo

fun main() {
    val samples = listOf(
        "",
        "hello",
        "ascii".repeat(40),
        "café naïve",
        "日本語テスト",
        "mix-ASCII-é-中-😀-end",
        "\uD83D",
        "\uDC00",
        "\uD83D!",
    )

    val writer = WireWriter(4)
    for (sample in samples) {
        writer.reset(4)
        writer.writeString(sample)
        val expected = sample.toByteArray(Charsets.UTF_8)
        val actual = WireReader(writer.toByteArray()).readBytes()
        check(actual.contentEquals(expected)) {
            "UTF-8 mismatch for length=${sample.length}: expected=${expected.toList()} actual=${actual.toList()}"
        }
    }

    writer.reset(4)
    writer.pad(5)
    writer.writeBooleanArray(booleanArrayOf(true, false, true, true))
    writer.writeShortArray(shortArrayOf(-2, 0, 1234))
    writer.writeIntArray(intArrayOf(-1, 0, 42, Int.MAX_VALUE))
    writer.writeLongArray(longArrayOf(Long.MIN_VALUE, 0L, Long.MAX_VALUE))
    writer.writeFloatArray(floatArrayOf(-1.5f, 0.0f, 3.25f))
    writer.writeDoubleArray(doubleArrayOf(-2.5, 0.0, 9.75))
    writer.writeBytes(byteArrayOf(1, 2, 3, 4))
    writer.writeOptionalValue("opt") { w, v -> w.writeString(v) }
    writer.writeSequence(listOf("a", "é", "🚀"), 3) { w, v -> w.writeString(v) }
    writer.writeMap(linkedMapOf("k1" to 1, "k2" to 2), { w, k -> w.writeString(k) }, { w, v -> w.writeI32(v) })

    val reader = WireReader(writer.toByteArray())
    reader.skip(5)
    check(reader.readBooleanArray().contentEquals(booleanArrayOf(true, false, true, true)))
    check(reader.readShortArray().contentEquals(shortArrayOf(-2, 0, 1234)))
    check(reader.readIntArray().contentEquals(intArrayOf(-1, 0, 42, Int.MAX_VALUE)))
    check(reader.readLongArray().contentEquals(longArrayOf(Long.MIN_VALUE, 0L, Long.MAX_VALUE)))
    check(reader.readFloatArray().contentEquals(floatArrayOf(-1.5f, 0.0f, 3.25f)))
    check(reader.readDoubleArray().contentEquals(doubleArrayOf(-2.5, 0.0, 9.75)))
    check(reader.readBytes().contentEquals(byteArrayOf(1, 2, 3, 4)))
    check(reader.readOptionalValue { it.readString() } == "opt")
    check(reader.readSequence { it.readString() } == listOf("a", "é", "🚀"))
    check(reader.readMap({ it.readString() }, { it.readI32() }) == mapOf("k1" to 1, "k2" to 2))
}
