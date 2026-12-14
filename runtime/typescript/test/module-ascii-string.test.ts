import { describe, expect, it } from "vitest";
import { AsyncFutureManager, BoltFFIModule } from "../src/module.js";
import { StreamPollManager } from "../src/stream.js";

function createStringHarness() {
  const memory = new WebAssembly.Memory({ initial: 4 });
  let bump = 64;
  const freed: Array<[number, number]> = [];
  const freedOwned: Array<[number, number]> = [];

  const exports = {
    memory,
    boltffi_wasm_return_slot_addr: () => 0,
    boltffi_wasm_alloc: (size: number) => {
      if (size === 0) return 0;
      const ptr = bump;
      bump = (bump + size + 7) & ~7;
      if (bump > memory.buffer.byteLength) {
        memory.grow(Math.ceil((bump - memory.buffer.byteLength) / 65536) + 1);
      }
      return ptr;
    },
    boltffi_wasm_free: (ptr: number, size: number) => {
      freed.push([ptr, size]);
    },
    boltffi_wasm_alloc_owned_bytes: (size: number) => exports.boltffi_wasm_alloc(size),
    boltffi_wasm_free_string_return: (ptr: number, size: number) => {
      freedOwned.push([ptr, size]);
    },
  };

  const module = new BoltFFIModule(
    { exports } as unknown as WebAssembly.Instance,
    new AsyncFutureManager(),
    new StreamPollManager()
  );

  const pack = (ptr: number, len: number): bigint =>
    (BigInt(len) << 32n) | BigInt(ptr);

  return { module, memory, freed, freedOwned, pack };
}

describe("BoltFFIModule string ASCII fast paths and UTF-8 fallbacks", () => {
  const cases = [
    "",
    "a",
    "boltffi",
    "a".repeat(16),
    "b".repeat(17),
    "x".repeat(64),
    "y".repeat(65),
    "z".repeat(4096),
    "w".repeat(65536),
    "café",
    "prefix-" + "🔥".repeat(8),
    "a".repeat(128) + "🔥",
    "日本語テスト",
    "lone-surrogate-\ud800-tail",
  ];

  it("round-trips allocString across empty, ASCII, multi-byte UTF-8, and unpaired surrogates", () => {
    const { module, freed } = createStringHarness();
    const decoder = new TextDecoder("utf-8");
    const encoder = new TextEncoder();

    for (const input of cases) {
      const alloc = module.allocString(input);
      const expected = encoder.encode(input);
      expect(alloc.len).toBe(expected.length);
      if (expected.length === 0) {
        expect(alloc.ptr).toBe(0);
      } else {
        const bytes = module.readFromMemory(alloc.ptr, alloc.len);
        expect(Array.from(bytes)).toEqual(Array.from(expected));
        expect(decoder.decode(bytes)).toBe(decoder.decode(expected));
      }
      module.freeAlloc(alloc);
    }

    // Every non-ASCII case freed its speculative ASCII allocation too.
    expect(freed.length).toBeGreaterThan(0);
  });

  it("round-trips allocOwnedString + takePackedUtf8String", () => {
    const { module, pack } = createStringHarness();
    const decoder = new TextDecoder("utf-8");
    const encoder = new TextEncoder();

    for (const input of cases) {
      const alloc = module.allocOwnedString(input);
      const decoded = module.takePackedUtf8String(pack(alloc.ptr, alloc.len));
      expect(decoded).toBe(decoder.decode(encoder.encode(input)));
    }
  });

  it("round-trips allocOwnedWireString and allocWireString + takePackedWireString", () => {
    const { module, pack } = createStringHarness();
    const decoder = new TextDecoder("utf-8");
    const encoder = new TextEncoder();

    for (const input of cases) {
      const expected = decoder.decode(encoder.encode(input));

      const ownedWire = module.allocOwnedWireString(input);
      expect(module.takePackedWireString(pack(ownedWire.ptr, ownedWire.len))).toBe(expected);

      const wire = module.allocWireString(input);
      expect(module.takePackedWireString(pack(wire.ptr, wire.len))).toBe(expected);
    }
  });

  it("rejects out-of-bounds packed UTF-8 strings", () => {
    const { module, memory, pack } = createStringHarness();
    const pointer = memory.buffer.byteLength - 4;
    expect(() => module.takePackedUtf8String(pack(pointer, 16))).toThrow(RangeError);
  });

  it("initializes speculative owned string buffers before freeing on UTF-8 fallback", () => {
    const memory = new WebAssembly.Memory({ initial: 2 });
    let bump = 64;
    const freedSnapshots: Uint8Array[] = [];

    const exports = {
      memory,
      boltffi_wasm_return_slot_addr: () => 0,
      boltffi_wasm_alloc: (size: number) => {
        if (size === 0) return 0;
        const ptr = bump;
        bump = (bump + size + 7) & ~7;
        new Uint8Array(memory.buffer, ptr, size).fill(0xaa);
        return ptr;
      },
      boltffi_wasm_free: () => {},
      boltffi_wasm_alloc_owned_bytes: (size: number) => exports.boltffi_wasm_alloc(size),
      boltffi_wasm_free_string_return: (ptr: number, size: number) => {
        freedSnapshots.push(new Uint8Array(memory.buffer, ptr, size).slice());
      },
    };

    const module = new BoltFFIModule(
      { exports } as unknown as WebAssembly.Instance,
      new AsyncFutureManager(),
      new StreamPollManager()
    );

    module.allocOwnedString("é");
    module.allocOwnedString("a".repeat(40) + "é");
    module.allocOwnedWireString("é");
    module.allocOwnedWireString("a".repeat(40) + "é");

    expect(freedSnapshots).toHaveLength(4);
    for (const snapshot of freedSnapshots) {
      expect(snapshot.length).toBeGreaterThan(0);
      expect(snapshot.every((byte) => byte === 0)).toBe(true);
    }
  });

  it("refreshes cached views after shared WebAssembly.Memory growth", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 4, shared: true });
    let bump = 64;

    const exports = {
      memory,
      boltffi_wasm_return_slot_addr: () => 0,
      boltffi_wasm_alloc: (size: number) => {
        if (size === 0) return 0;
        const ptr = bump;
        bump = (bump + size + 7) & ~7;
        if (bump > memory.buffer.byteLength) {
          memory.grow(Math.ceil((bump - memory.buffer.byteLength) / 65536));
        }
        return ptr;
      },
      boltffi_wasm_free: () => {},
      boltffi_wasm_alloc_owned_bytes: (size: number) => exports.boltffi_wasm_alloc(size),
      boltffi_wasm_free_string_return: () => {},
    };

    const module = new BoltFFIModule(
      { exports } as unknown as WebAssembly.Instance,
      new AsyncFutureManager(),
      new StreamPollManager()
    );

    const pack = (ptr: number, len: number): bigint =>
      (BigInt(len) << 32n) | BigInt(ptr);

    // Populate cached Uint8Array and DataView before growth.
    const initial = module.allocOwnedWireString("before");
    expect(module.takePackedWireString(pack(initial.ptr, initial.len))).toBe("before");

    // Force allocations into a newly grown shared-memory page.
    bump = memory.buffer.byteLength + 64;

    const ownedAscii = module.allocOwnedString("callback");
    expect(ownedAscii.ptr).toBeGreaterThanOrEqual(65536);
    expect(module.takePackedUtf8String(pack(ownedAscii.ptr, ownedAscii.len))).toBe("callback");

    const ownedUtf8 = module.allocOwnedString("café-callback-日本語");
    expect(module.takePackedUtf8String(pack(ownedUtf8.ptr, ownedUtf8.len))).toBe(
      "café-callback-日本語"
    );

    const ownedWire = module.allocOwnedWireString("callback");
    expect(module.takePackedWireString(pack(ownedWire.ptr, ownedWire.len))).toBe("callback");

    const wireUtf8 = module.allocWireString("callback-🔥-wire");
    expect(module.takePackedWireString(pack(wireUtf8.ptr, wireUtf8.len))).toBe(
      "callback-🔥-wire"
    );

    const paramAscii = module.allocString("callback");
    expect(new TextDecoder("utf-8").decode(module.readFromMemory(paramAscii.ptr, paramAscii.len))).toBe(
      "callback"
    );
  });
});
