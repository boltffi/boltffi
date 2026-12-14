import { describe, expect, it } from "vitest";
import { AsyncFutureManager, BoltFFIModule } from "../src/module.js";
import { StreamPollManager } from "../src/stream.js";

function createPoolHarness() {
  const memory = new WebAssembly.Memory({ initial: 32 });
  let bump = 64;
  const allocated: Array<[number, number]> = [];
  const freed: Array<[number, number]> = [];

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
      allocated.push([ptr, size]);
      return ptr;
    },
    boltffi_wasm_free: (ptr: number, size: number) => {
      freed.push([ptr, size]);
    },
    boltffi_wasm_realloc: (ptr: number, oldSize: number, newSize: number) => {
      freed.push([ptr, oldSize]);
      return exports.boltffi_wasm_alloc(newSize);
    },
    boltffi_wasm_alloc_owned_bytes: (size: number) => exports.boltffi_wasm_alloc(size),
    boltffi_wasm_free_string_return: (ptr: number, size: number) => {
      freed.push([ptr, size]);
    },
  };

  const module = new BoltFFIModule(
    { exports } as unknown as WebAssembly.Instance,
    new AsyncFutureManager(),
    new StreamPollManager()
  );

  return { module, allocated, freed };
}

describe("BoltFFIModule writer pool", () => {
  it("buckets variable sizes into shared power-of-two capacity classes", () => {
    const { module, allocated } = createPoolHarness();

    const first = module.allocWriter(70);
    expect(first.capacity).toBe(128);
    const firstPtr = first.ptr;
    module.freeWriter(first);

    const second = module.allocWriter(120);
    expect(second.capacity).toBe(128);
    expect(second.ptr).toBe(firstPtr);
    expect(allocated).toHaveLength(1);
    module.freeWriter(second);
  });

  it("releases writers larger than the poolable size cap instead of retaining them", () => {
    const { module, freed } = createPoolHarness();

    const large = module.allocWriter(100_000);
    expect(large.capacity).toBe(100_000);
    const ptr = large.ptr;
    module.freeWriter(large);

    expect(freed).toContainEqual([ptr, 100_000]);
  });

  it("enforces a global retained byte budget across pooled writers", () => {
    const { module, freed } = createPoolHarness();

    const writers = Array.from({ length: 6 }, () => module.allocWriter(65_536));
    expect(writers.every((writer) => writer.capacity === 65_536)).toBe(true);

    for (const writer of writers) {
      module.freeWriter(writer);
    }

    // 256 KiB total budget retains at most four 64 KiB writers and releases the rest.
    expect(freed).toHaveLength(2);
    expect(freed.every(([, size]) => size === 65_536)).toBe(true);
  });

  it("ignores already-released writers passed to freeWriter", () => {
    const { module, freed } = createPoolHarness();

    const writer = module.allocWriter(64);
    const ptr = writer.ptr;
    writer.release();
    module.freeWriter(writer);

    expect(freed).toEqual([[ptr, 64]]);

    const next = module.allocWriter(64);
    expect(next.ptr).not.toBe(0);
    expect(next.ptr).not.toBe(ptr);
    module.freeWriter(next);
  });
});
