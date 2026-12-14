/**
 * Correctness gate for the `WireWriter` view cache (patch p1).
 *
 * The cache is validated by a detachment probe rather than by comparing
 * `allocator.buffer()` against the last buffer, so the one thing that can break
 * it is wasm memory growing while a writer is live. Growth detaches the old
 * ArrayBuffer, so the probe's `byteLength` drops to 0 and the caches refresh.
 *
 * Run from runtime/typescript with this file copied into test/, or with
 *   npx vitest run --root . <path>
 *
 * It has teeth: with the probe check replaced by an unconditional
 * `return this.cachedWasmView`, "writes land in the new buffer after growth"
 * fails with a detached-ArrayBuffer TypeError.
 */
import { describe, expect, it } from "vitest";
import { WireReader, WireWriter } from "../src/wire.js";
import type { WasmWireWriterAllocator } from "../src/wire.js";

function wasmBackedAllocator(memory: WebAssembly.Memory, bumpStart = 64) {
  let bump = bumpStart;
  const allocator: WasmWireWriterAllocator = {
    alloc: (size) => {
      const pointer = bump;
      bump = (bump + size + 7) & ~7;
      return pointer;
    },
    realloc: (_ptr, _old, newSize) => {
      const pointer = bump;
      bump = (bump + newSize + 7) & ~7;
      return pointer;
    },
    free: () => {},
    // Exactly the shape module.ts installs: an accessor read per call.
    buffer: () => memory.buffer,
  };
  return allocator;
}

describe("WireWriter over wasm memory that grows", () => {
  it("writes land in the new buffer after growth", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const allocator = wasmBackedAllocator(memory);
    const writer = WireWriter.withWasmAllocation(64, allocator);

    // Populate the cache against the pre-growth buffer.
    writer.writeU32(0xaaaa);
    const before = memory.buffer;

    memory.grow(2);
    expect(memory.buffer).not.toBe(before);
    expect(before.byteLength).toBe(0); // detached, which is what the probe sees

    // Same writer, same pointer, new buffer.
    writer.writeU32(0xbbbb);

    const bytes = new Uint8Array(memory.buffer);
    const reader = new WireReader(memory.buffer, writer.ptr);
    expect(reader.readU32()).toBe(0xaaaa);
    expect(reader.readU32()).toBe(0xbbbb);
    expect(bytes.byteLength).toBe(3 * 65536);
  });

  it("keeps every field of a record correct across a growth mid-encode", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const writer = WireWriter.withWasmAllocation(256, wasmBackedAllocator(memory));

    const values = [1, 2, 3, 4, 5, 6, 7, 8];
    values.slice(0, 4).forEach((v) => writer.writeI32(v));
    memory.grow(1);
    values.slice(4).forEach((v) => writer.writeI32(v));

    const reader = new WireReader(memory.buffer, writer.ptr);
    expect(values.map(() => reader.readI32())).toEqual(values);
  });

  it("refreshes the buffer used by writeBytes after growth", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const writer = WireWriter.withWasmAllocation(256, wasmBackedAllocator(memory));

    writer.writeU32(7); // seed the cache
    memory.grow(1);
    writer.writeBytes(Uint8Array.from([9, 8, 7, 6]));
    writer.writeBytes(new Uint8Array(0));

    const reader = new WireReader(memory.buffer, writer.ptr);
    expect(reader.readU32()).toBe(7);
    expect([...reader.readBytes()]).toEqual([9, 8, 7, 6]);
    expect([...reader.readBytes()]).toEqual([]);
  });

  it("refreshes the cached byte view for ASCII and UTF-8 writeString after growth", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const writer = WireWriter.withWasmAllocation(256, wasmBackedAllocator(memory));

    writer.writeString("before-growth");
    memory.grow(1);
    writer.writeString("after-growth-ascii");
    writer.writeString("after-growth-utf8-🎉");

    const reader = new WireReader(memory.buffer, writer.ptr);
    expect(reader.readString()).toBe("before-growth");
    expect(reader.readString()).toBe("after-growth-ascii");
    expect(reader.readString()).toBe("after-growth-utf8-🎉");
  });

  it("handles realloc and memory growth when non-ASCII writeString expands past initial capacity", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    let bump = 64;
    const allocator: WasmWireWriterAllocator = {
      alloc: (size) => {
        const ptr = bump;
        bump = (bump + size + 7) & ~7;
        return ptr;
      },
      realloc: (ptr, oldSize, newSize) => {
        memory.grow(1);
        const next = memory.buffer.byteLength - 4096;
        new Uint8Array(memory.buffer).copyWithin(next, ptr, ptr + oldSize);
        return next;
      },
      free: () => {},
      buffer: () => memory.buffer,
    };

    // Capacity fits `4 + value.length` (4 + 6 = 10) for the optimistic ASCII scan,
    // but must reallocate once the trailing multi-byte UTF-8 sequence expands it.
    const writer = WireWriter.withWasmAllocation(10, allocator);
    const value = "abcde🎉";
    writer.writeString(value);

    const reader = new WireReader(memory.buffer, writer.ptr);
    expect(reader.readString()).toBe(value);
  });

  it("a region-bound writer sharing one allocator also refreshes", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const allocator = wasmBackedAllocator(memory);
    const first = WireWriter.withWasmRegion(128, 64, allocator.buffer, allocator);
    first.writeU32(0x1111);
    memory.grow(1);
    // A second writer over the same shared allocator, after growth.
    const second = WireWriter.withWasmRegion(256, 64, allocator.buffer, allocator);
    second.writeU32(0x2222);
    first.writeU32(0x3333);

    expect(new WireReader(memory.buffer, 128).readU32()).toBe(0x1111);
    const firstReader = new WireReader(memory.buffer, 128);
    firstReader.readU32();
    expect(firstReader.readU32()).toBe(0x3333);
    expect(new WireReader(memory.buffer, 256).readU32()).toBe(0x2222);
  });

  it("throws instead of silently writing empty bytes when writeBytes growth detaches the source view", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    let bump = 64;
    const allocator: WasmWireWriterAllocator = {
      alloc: (size) => {
        const ptr = bump;
        bump = (bump + size + 7) & ~7;
        return ptr;
      },
      realloc: (ptr, oldSize, newSize) => {
        memory.grow(1);
        const next = bump;
        bump = (bump + newSize + 7) & ~7;
        new Uint8Array(memory.buffer).copyWithin(next, ptr, ptr + oldSize);
        return next;
      },
      free: () => {},
      buffer: () => memory.buffer,
    };

    const writer = WireWriter.withWasmAllocation(8, allocator);
    const sourceInWasm = new Uint8Array(memory.buffer, 512, 16);
    sourceInWasm.fill(0xab);

    expect(() => writer.writeBytes(sourceInWasm)).toThrow(TypeError);
  });

  it("throws instead of silently encoding zeros when writeArray growth detaches a typed-array source", () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    let bump = 64;
    const allocator: WasmWireWriterAllocator = {
      alloc: (size) => {
        const ptr = bump;
        bump = (bump + size + 7) & ~7;
        return ptr;
      },
      realloc: (ptr, oldSize, newSize) => {
        memory.grow(1);
        const next = bump;
        bump = (bump + newSize + 7) & ~7;
        new Uint8Array(memory.buffer).copyWithin(next, ptr, ptr + oldSize);
        return next;
      },
      free: () => {},
      buffer: () => memory.buffer,
    };

    const writer = WireWriter.withWasmAllocation(8, allocator);
    const sourceInWasm = new Uint32Array(memory.buffer, 512, 4);
    sourceInWasm.set([10, 20, 30, 40]);

    expect(() => writer.writeArray(sourceInWasm, (v) => writer.writeU32(v))).toThrow(TypeError);
  });
});

/**
 * Growing a *shared* memory replaces `memory.buffer` without detaching the old
 * `SharedArrayBuffer`, so a detachment probe over it stays nonzero and would
 * hand back a stale view. The buffer-identity comparison this patch replaces
 * handled that, so shared buffers must keep it — otherwise a `realloc` that
 * grows the memory and moves the allocation past the old buffer's length makes
 * the next write throw.
 */
describe("shared memory", () => {
  it("refreshes the cached view when a shared memory grows under it", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 4, shared: true });
    const oldLength = memory.buffer.byteLength;
    const moved = oldLength + 4096; // past the end of the pre-growth buffer

    const allocator: WasmWireWriterAllocator = {
      alloc: () => 128,
      realloc: (ptr, oldSize) => {
        memory.grow(1);
        // A real `realloc` preserves the bytes it moves.
        const bytes = new Uint8Array(memory.buffer);
        bytes.copyWithin(moved, ptr, ptr + oldSize);
        return moved;
      },
      free: () => {},
      buffer: () => memory.buffer,
    };

    const writer = WireWriter.withWasmAllocation(8, allocator);
    writer.writeF64(1.5); // caches a view over the pre-growth buffer
    writer.writeF64(2.5); // exceeds capacity: grows, and the region moves

    expect(memory.buffer.byteLength).toBeGreaterThan(oldLength);
    const reader = new WireReader(memory.buffer as ArrayBuffer, moved, false, 16);
    expect(reader.readF64()).toBe(1.5);
    expect(reader.readF64()).toBe(2.5);
  });
});
