import DemoFFI
import Foundation

@_cdecl("boltffi_free_buf")
func boltffi_free_buf(_ buffer: FfiBuf_u8) {}

@_cdecl("boltffi_callback_error")
func boltffi_callback_error(_ message: UnsafePointer<UInt8>?, _ length: UInt) -> FfiBuf_u8 {
    FfiBuf_u8()
}

@_cdecl("boltffi_function_4demo8echo_str")
func boltffi_function_4demo8echo_str(_ span: FfiSpan) -> FfiBuf_u8 {
    FfiBuf_u8()
}

@_cdecl("boltffi_function_4demo11echo_string")
func boltffi_function_4demo11echo_string(_ span: FfiSpan) -> FfiBuf_u8 {
    FfiBuf_u8()
}

private func require(_ condition: Bool, _ message: String) {
    if !condition {
        fputs("Assertion failed: \(message)\n", stderr)
        exit(1)
    }
}

private func main() {
    let payload = Data([10, 20, 30, 40, 50])
    var encoded = boltffiEncode { writer in
        writer.writeU8(0x7F)
        writer.pad(1)
        writer.writeU16(0xBEEF)
        writer.writeU32(0x1234_5678)
        writer.writeU64(0x0102_0304_0506_0708)
        writer.writeI32(-42)
        writer.writeF64(3.25)
        writer.writeBool(true)
        writer.writeString("")
        writer.writeString("café-😀-end")
        writer.writeBytes(payload)
        writer.writeOptional("hi") { $0.writeString($1) }
        writer.writeSequence([1, 2, 3]) { $0.writeI32($1) }
        writer.writeMap(["a": 7, "b": 9], { $0.writeString($1) }, { $0.writeI32($1) })
    }

    var escapedBytes = Data()
    encoded.withUnsafeMutableBufferPointer { buffer in
        boltffiDecodeOwnedBuf(buffer.baseAddress, buffer.count) { reader in
            require(reader.readU8() == 0x7F, "u8")
            reader.skip(1)
            require(reader.readU16() == 0xBEEF, "unaligned u16")
            require(reader.readU32() == 0x1234_5678, "unaligned u32")
            require(reader.readU64() == 0x0102_0304_0506_0708, "unaligned u64")
            require(reader.readI32() == -42, "i32")
            require(reader.readF64() == 3.25, "f64")
            require(reader.readBool() == true, "bool")
            require(reader.readString() == "", "empty string")
            require(reader.readString() == "café-😀-end", "utf8 string")
            escapedBytes = reader.readBytes()
            require(reader.readOptional { $0.readString() } == "hi", "optional")
            require(reader.readSequence { $0.readI32() } == [1, 2, 3], "sequence")
            require(reader.readMap({ $0.readString() }, { $0.readI32() }) == ["a": 7, "b": 9], "map")
        }
        // Overwrite source memory to prove readBytes() returned an owned copy.
        for index in 0..<buffer.count {
            buffer[index] = 0xFF
        }
    }
    require(escapedBytes == payload, "readBytes must outlive backing buffer")

    let empty = boltffiDecodeOwnedBuf(nil, 0) { reader in reader.position }
    require(empty == 0, "empty nil buffer decode")
}

main()
