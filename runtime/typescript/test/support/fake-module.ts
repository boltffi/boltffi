import { AsyncFutureManager, BoltFFIModule } from "../../src/module.js";
import { StreamPollManager } from "../../src/stream.js";

/**
 * A `BoltFFIModule` over a plain `WebAssembly.Memory` and a bump allocator, so
 * the paths that take a returned buffer can be tested without building a wasm
 * module.
 *
 * Frees are recorded rather than reclaimed: most of these tests are about a
 * payload having been released, and nothing still pointing at it afterwards.
 */
export interface FakeModule {
  module: BoltFFIModule;
  memory: WebAssembly.Memory;
  /** Every `(pointer, length)` released through `boltffi_wasm_free_buf`. */
  freed: Array<{ pointer: number; length: number }>;
  /**
   * Copies `bytes` into wasm memory and returns the address of the buffer
   * descriptor a call would have returned for them.
   */
  returned(bytes: Uint8Array): number;
  /** Builds a returned buffer descriptor by hand, to exercise malformed payloads. */
  returnedRaw(pointer: number, length: number): number;
  /** Overwrites a region, standing in for the allocator reusing it. */
  scribble(pointer: number, length: number): void;
}

export function createFakeModule(descriptor: WebAssembly.MemoryDescriptor = { initial: 1 }): FakeModule {
  const memory = new WebAssembly.Memory(descriptor);
  const freed: FakeModule["freed"] = [];
  let bump = 64; // leave the return slot at 0 alone

  const exports = {
    memory,
    boltffi_wasm_return_slot_addr: () => 0,
    boltffi_wasm_alloc: (size: number) => {
      const pointer = bump;
      bump = (bump + size + 7) & ~7;
      if (bump > memory.buffer.byteLength) {
        memory.grow(Math.ceil((bump - memory.buffer.byteLength) / 65536) + 1);
      }
      return pointer;
    },
    boltffi_wasm_free: () => {},
    boltffi_wasm_free_buf: (pointer: number, length: number) => {
      freed.push({ pointer, length });
    },
  };

  const module = new BoltFFIModule(
    { exports } as unknown as WebAssembly.Instance,
    new AsyncFutureManager(),
    new StreamPollManager()
  );

  const returnedRaw = (pointer: number, length: number): number => {
    const descriptor = exports.boltffi_wasm_alloc(16);
    const view = new DataView(memory.buffer);
    view.setUint32(descriptor, pointer, true);
    view.setUint32(descriptor + 4, length, true);
    view.setUint32(descriptor + 8, length, true);
    view.setUint32(descriptor + 12, 1, true);
    return descriptor;
  };
  const returned = (bytes: Uint8Array): number => {
    const pointer = exports.boltffi_wasm_alloc(bytes.length);
    new Uint8Array(memory.buffer).set(bytes, pointer);
    return returnedRaw(pointer, bytes.length);
  };
  const scribble = (pointer: number, length: number): void => {
    new Uint8Array(memory.buffer).fill(0xff, pointer, pointer + length);
  };

  return { module, memory, freed, returned, returnedRaw, scribble };
}
