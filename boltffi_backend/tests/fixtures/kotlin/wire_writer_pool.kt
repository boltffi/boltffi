package com.boltffi.demo

private val poolClass = Class.forName("com.boltffi.demo.WireWriterPool")
private val pool = poolClass.getDeclaredField("INSTANCE").apply { isAccessible = true }.get(null)
private val acquire = poolClass.getDeclaredMethod("acquire", Int::class.javaPrimitiveType).apply { isAccessible = true }

private fun borrow(): AutoCloseable = acquire.invoke(pool, 8) as AutoCloseable

private fun writerOf(borrowed: AutoCloseable): WireWriter =
    borrowed.javaClass.getDeclaredMethod("getWriter").apply { isAccessible = true }.invoke(borrowed) as WireWriter

fun main() {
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
