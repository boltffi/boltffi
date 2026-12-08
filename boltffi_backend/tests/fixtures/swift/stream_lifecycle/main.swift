import DemoFFI
import Foundation

final class NativeCall: @unchecked Sendable {
    let entered = DispatchSemaphore(value: 0)
    let closeReturned = DispatchSemaphore(value: 0)
    let returned = DispatchSemaphore(value: 0)
    let released = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var freed = 0
    private var freedDuringCall = false

    func holdUntilClosed() {
        entered.signal()
        _ = closeReturned.wait(timeout: .now() + 5)
        lock.lock()
        freedDuringCall = freed != 0
        lock.unlock()
        returned.signal()
    }

    func free() {
        lock.lock()
        freed += 1
        lock.unlock()
        released.signal()
    }

    func close(_ close: () -> Void) {
        require(entered.wait(timeout: .now() + 5) == .success, "native call entered")
        close()
        closeReturned.signal()
    }

    func requireFreedAfterCall(_ call: String) {
        require(returned.wait(timeout: .now() + 5) == .success, "\(call) returned")
        require(released.wait(timeout: .now() + 5) == .success, "\(call) released")
        lock.lock()
        defer { lock.unlock() }
        require(!freedDuringCall, "\(call) freed the handle while in flight")
        require(freed == 1, "\(call) freed once")
    }
}

func require(_ condition: Bool, _ message: String) {
    if !condition {
        FileHandle.standardError.write(Data("\(message)\n".utf8))
        exit(1)
    }
}

let ticks = NativeCall()
let pollLock = NSLock()
nonisolated(unsafe) var polls = 0
nonisolated(unsafe) var pendingWake: (() -> Void)?

@_cdecl("boltffi_stream_4demo6Engine5ticks_subscribe")
func ticksSubscribe(_ receiver: UInt64) -> UInt64 { 41 }

@_cdecl("boltffi_stream_4demo6Engine5ticks_pop_batch")
func ticksPopBatch(_ subscription: UInt64, _ output: UnsafeMutablePointer<Int32>?, _ capacity: UInt) -> UInt { 0 }

@_cdecl("boltffi_stream_4demo6Engine5ticks_wait")
func ticksWait(_ subscription: UInt64, _ timeout: UInt32) -> Int32 { -1 }

@_cdecl("boltffi_stream_4demo6Engine5ticks_poll")
func ticksPoll(_ subscription: UInt64, _ data: UInt64, _ callback: (@convention(c) (UInt64, Int8) -> Void)?) {
    pollLock.lock()
    polls += 1
    let poll = polls
    pollLock.unlock()
    if poll == 1 {
        pendingWake = { callback?(data, 0) }
    } else {
        ticks.holdUntilClosed()
    }
}

@_cdecl("boltffi_stream_4demo6Engine5ticks_unsubscribe")
func ticksUnsubscribe(_ subscription: UInt64) {}

@_cdecl("boltffi_stream_4demo6Engine5ticks_free")
func ticksFree(_ subscription: UInt64) { ticks.free() }

@_cdecl("boltffi_stream_4demo6Engine5names_subscribe")
func namesSubscribe(_ receiver: UInt64) -> UInt64 { 0 }

@_cdecl("boltffi_stream_4demo6Engine5names_pop_batch")
func namesPopBatch(_ subscription: UInt64, _ maxCount: UInt) -> FfiBuf_u8 { FfiBuf_u8() }

@_cdecl("boltffi_stream_4demo6Engine5names_wait")
func namesWait(_ subscription: UInt64, _ timeout: UInt32) -> Int32 { -1 }

@_cdecl("boltffi_stream_4demo6Engine5names_poll")
func namesPoll(_ subscription: UInt64, _ data: UInt64, _ callback: (@convention(c) (UInt64, Int8) -> Void)?) {}

@_cdecl("boltffi_stream_4demo6Engine5names_unsubscribe")
func namesUnsubscribe(_ subscription: UInt64) {}

@_cdecl("boltffi_stream_4demo6Engine5names_free")
func namesFree(_ subscription: UInt64) {}

@_cdecl("boltffi_stream_4demo6Engine6points_subscribe")
func pointsSubscribe(_ receiver: UInt64) -> UInt64 { 0 }

@_cdecl("boltffi_stream_4demo6Engine6points_pop_batch")
func pointsPopBatch(_ subscription: UInt64, _ output: UnsafeMutablePointer<___Point>?, _ capacity: UInt) -> UInt { 0 }

@_cdecl("boltffi_stream_4demo6Engine6points_wait")
func pointsWait(_ subscription: UInt64, _ timeout: UInt32) -> Int32 { -1 }

@_cdecl("boltffi_stream_4demo6Engine6points_poll")
func pointsPoll(_ subscription: UInt64, _ data: UInt64, _ callback: (@convention(c) (UInt64, Int8) -> Void)?) {}

@_cdecl("boltffi_stream_4demo6Engine6points_unsubscribe")
func pointsUnsubscribe(_ subscription: UInt64) {}

@_cdecl("boltffi_stream_4demo6Engine6points_free")
func pointsFree(_ subscription: UInt64) {}

@_cdecl("boltffi_release_class_4demo6Engine")
func releaseEngine(_ handle: UInt64) {}

@_cdecl("boltffi_free_buf")
func freeBuf(_ buffer: FfiBuf_u8) {}

@_cdecl("boltffi_callback_error")
func callbackError(_ message: UnsafePointer<UInt8>?, _ length: UInt) -> FfiBuf_u8 { FfiBuf_u8() }

let engine = Engine(handle: 1)
let cancellable = engine.ticks { _ in }
require(pendingWake != nil, "callback first poll registered")
Thread.detachNewThread { pendingWake?() }
ticks.close { cancellable.cancel() }
ticks.requireFreedAfterCall("callback poll")
