import { describe, expect, it, vi } from "vitest";
import { WireReader, WireWriter } from "../src/wire.js";
import { createFakeModule } from "./support/fake-module.js";

/**
 * A borrowed reader is a window into the whole of wasm memory, so both ends of
 * the payload have to be enforced explicitly. Reads that build a typed array
 * bypass the view's own check and go through the same gate.
 */
function payloadInsideLargerBuffer(payload: Uint8Array): ArrayBuffer {
  const backing = new ArrayBuffer(payload.byteLength + 128);
  const bytes = new Uint8Array(backing);
  bytes.set(payload, 64);
  bytes.fill(0xaa, 0, 64);
  bytes.fill(0xaa, 64 + payload.byteLength); // neighbours that must stay unread
  return backing;
}

describe("payload bounds", () => {
  const reader = (payload: Uint8Array): WireReader =>
    new WireReader(payloadInsideLargerBuffer(payload), 64, true, payload.byteLength);

  it("throws instead of reading a scalar past the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(1);
    const r = reader(writer.getBytes());

    expect(r.readU32()).toBe(1);
    expect(() => r.readU32()).toThrow(RangeError);
  });

  it("throws instead of reading an array past the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(32); // a length the payload cannot satisfy
    expect(() => reader(writer.getBytes()).readU8Array()).toThrow(RangeError);
  });

  it("throws instead of decoding a string past the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(32);
    expect(() => reader(writer.getBytes()).readString()).toThrow(RangeError);
  });

  it("throws instead of reading a typed array past the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(64);
    expect(() => reader(writer.getBytes()).readF64Array()).toThrow(RangeError);
  });

  it("refuses to skip backwards out of the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(7);
    const r = reader(writer.getBytes());

    expect(r.readU32()).toBe(7);
    expect(() => r.skip(-8)).toThrow(RangeError);
  });

  it("refuses to skip past the payload", () => {
    const writer = new WireWriter();
    writer.writeU32(7);
    expect(() => reader(writer.getBytes()).skip(8)).toThrow(RangeError);
  });
});

describe("borrowed reads do not alias the payload", () => {
  it("copies what would otherwise be a view over wasm memory", () => {
    const fake = createFakeModule();
    const writer = new WireWriter();
    writer.writeU32(4);
    writer.writeU8(1);
    writer.writeU8(2);
    writer.writeU8(3);
    writer.writeU8(4);
    const bytes = writer.getBytes();
    const descriptor = fake.returned(bytes);
    const pointer = new DataView(fake.memory.buffer).getUint32(descriptor, true);
    const length = bytes.length;

    const value = fake.module.readBuffer(descriptor, (r) => r.readU8Array());
    fake.scribble(pointer, length);

    expect(Array.from(value)).toEqual([1, 2, 3, 4]);
  });

  it("still hands out a view when the reader owns its buffer", () => {
    const writer = new WireWriter();
    writer.writeU32(3);
    writer.writeU8(1);
    writer.writeU8(2);
    writer.writeU8(3);
    const bytes = writer.getBytes();

    const value = new WireReader(bytes.buffer, bytes.byteOffset).readU8Array();
    expect(value.buffer).toBe(bytes.buffer);
  });
});

describe("memory growth", () => {
  it("preserves UTF-8 across memory growth when the browser rejects shared text buffers", ({ onTestFinished }) => {
    const encodeInto = TextEncoder.prototype.encodeInto;
    const browser = vi.spyOn(TextEncoder.prototype, "encodeInto").mockImplementation(function (value, target) {
      if (target.buffer instanceof SharedArrayBuffer) throw new TypeError("Shared destination");
      return encodeInto.call(this, value, target);
    });
    const decode = TextDecoder.prototype.decode;
    const decoder = vi.spyOn(TextDecoder.prototype, "decode").mockImplementation(function (source, options) {
      if (ArrayBuffer.isView(source) && source.buffer instanceof SharedArrayBuffer) {
        throw new TypeError("Shared source");
      }
      return decode.call(this, source, options);
    });
    onTestFinished(() => {
      browser.mockRestore();
      decoder.mockRestore();
    });
    const fake = createFakeModule({ initial: 1, maximum: 4, shared: true });
    const street = "Kärntner Straße 🚋";
    const writer = fake.module.allocWriter(64);
    writer.writeString(street);
    fake.module.exports.boltffi_wasm_alloc(fake.memory.buffer.byteLength);
    const allocation = fake.module.allocWireString(street);
    expect(fake.module.readerFromWriter(writer).readString()).toBe(street);
    expect(new WireReader(fake.memory.buffer, allocation.ptr).readString()).toBe(street);
    const bytes = new TextEncoder().encode(street);
    expect(fake.module.takeUtf8String(fake.returned(bytes))).toBe(street);
    expect(fake.module.takeWireString(fake.returnedRaw(allocation.ptr, bytes.length + 4))).toBe(street);
  });

  it.each([false, true])("exchanges values past the original memory (shared=%s)", (shared) => {
    const fake = createFakeModule({ initial: 1, maximum: 4, shared });
    const roundTrip = (value: number) => {
      const allocation = fake.module.allocF64Array([value]);
      const result = fake.returnedRaw(allocation.ptr, allocation.allocationSize);
      return fake.module.readBuffer(result, (reader) => reader.readF64());
    };

    expect(roundTrip(11)).toBe(11);
    const originalSize = fake.memory.buffer.byteLength;
    fake.module.exports.boltffi_wasm_alloc(originalSize);
    expect(roundTrip(22)).toBe(22);
  });

  it("detaches a reader that outlives its payload", () => {
    const fake = createFakeModule();
    const writer = new WireWriter();
    writer.writeU32(5);
    let escaped: WireReader | undefined;

    fake.module.readBuffer(fake.returned(writer.getBytes()), (r) => {
      escaped = r;
      return r.readU32();
    });

    expect(() => escaped!.readU32()).toThrow(RangeError);
  });
});
