import { describe, expect, it } from "vitest";
import { createFakeModule } from "./support/fake-module.js";

/**
 * A wasm32 call takes each buffer it lends Rust in one slot: the address of
 * an `FfiSpan`, or of an `FfiWriteback` for a value Rust replaces. The
 * runtime keeps those descriptors on a stack that every call in progress
 * shares, including a callback that re-enters Rust in the middle of a call.
 */
describe("buffers lent to Rust", () => {
  const word = (memory: WebAssembly.Memory, at: number): number =>
    new DataView(memory.buffer).getUint32(at, true);

  it("lends a span holding the pointer and byte length Rust reads", () => {
    const fake = createFakeModule();

    const span = fake.module.lendSpan(0x1234, 40);

    expect(word(fake.memory, span)).toBe(0x1234);
    expect(word(fake.memory, span + 4)).toBe(40);
  });

  it("keeps every span a call lends apart", () => {
    const fake = createFakeModule();

    const first = fake.module.lendSpan(1, 2);
    const second = fake.module.lendSpan(3, 4);

    expect(second - first).toBeGreaterThanOrEqual(8);
    expect(word(fake.memory, first)).toBe(1);
    expect(word(fake.memory, first + 4)).toBe(2);
  });

  it("reuses the room a call released, whatever order it released in", () => {
    const fake = createFakeModule();
    const first = fake.module.lendSpan(1, 2);
    const second = fake.module.lendSpan(3, 4);

    fake.module.releaseLent(first);
    fake.module.releaseLent(second);

    expect(fake.module.lendSpan(5, 6)).toBe(first);
  });

  it("keeps the outer call's spans when a re-entrant call releases its own", () => {
    const fake = createFakeModule();
    const outer = fake.module.lendSpan(7, 8);
    const inner = fake.module.lendSpan(9, 10);

    fake.module.releaseLent(inner);

    expect(word(fake.memory, outer)).toBe(7);
    expect(word(fake.memory, outer + 4)).toBe(8);
    expect(fake.module.lendSpan(11, 12)).toBe(inner);
  });

  it("lends a writeback whose output starts empty and reads what Rust wrote back", () => {
    const fake = createFakeModule();
    const writeback = fake.module.lendWriteback(0x40, 4);
    expect(word(fake.memory, writeback)).toBe(0x40);
    expect(word(fake.memory, writeback + 4)).toBe(4);
    expect(word(fake.memory, writeback + 8)).toBe(0);

    const written = fake.returned(new Uint8Array([0x2a, 0, 0, 0]));
    new Uint8Array(fake.memory.buffer).copyWithin(writeback + 8, written, written + 16);

    expect(fake.module.readWrittenBack(writeback).readU32()).toBe(0x2a);
    fake.module.freeWrittenBack(writeback);
    expect(fake.freed).toHaveLength(1);
  });

  it("reads the pointer and length of a span Rust lends", () => {
    const fake = createFakeModule();
    const span = fake.module.lendSpan(0x80, 3);

    expect(fake.module.spanPointer(span)).toBe(0x80);
    expect(fake.module.spanLength(span)).toBe(3);
  });

  it("reads the encoded bytes a span Rust lends covers", () => {
    const fake = createFakeModule();
    const returned = fake.returned(new Uint8Array([0x2a, 0, 0, 0]));
    const span = fake.module.lendSpan(word(fake.memory, returned), 4);

    expect(fake.module.readerFromSpan(span).readU32()).toBe(0x2a);
  });

  it("frees nothing for a writeback Rust left empty", () => {
    const fake = createFakeModule();
    const writeback = fake.module.lendWriteback(0x40, 4);

    fake.module.freeWrittenBack(writeback);

    expect(fake.freed).toHaveLength(0);
  });
});
