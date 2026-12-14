import { describe, expect, it } from "vitest";
import { CallbackRegistry } from "../src/callback.js";

interface CallbackRegistryInternals {
  nextHandle: number;
  entries: Map<number, { value: unknown; references: number }>;
}

describe("CallbackRegistry wraparound", () => {
  it("wraps from 0xffffffff back to 0x80000000 without allocating handle 0", () => {
    const registry = new CallbackRegistry<string>("Listener");
    const internals = registry as unknown as CallbackRegistryInternals;
    internals.nextHandle = 0xffffffff;

    const last = registry.register("last");
    const wrapped = registry.register("wrapped");

    expect(last).toBe(0xffffffff);
    expect(wrapped).toBe(0x80000000);
    expect(registry.get(last)).toBe("last");
    expect(registry.get(wrapped)).toBe("wrapped");
  });

  it("skips live long-lived handles after wraparound", () => {
    const registry = new CallbackRegistry<string>("Listener");
    const longLived = registry.register("long-lived");
    expect(longLived).toBe(0x80000000);

    const internals = registry as unknown as CallbackRegistryInternals;
    internals.nextHandle = 0xffffffff;

    const atEnd = registry.register("at-end");
    const afterWrap = registry.register("after-wrap");

    expect(atEnd).toBe(0xffffffff);
    expect(afterWrap).toBe(0x80000001);
    expect(registry.get(longLived)).toBe("long-lived");
    expect(registry.get(atEnd)).toBe("at-end");
    expect(registry.get(afterWrap)).toBe("after-wrap");
  });

  it("throws when the callback namespace is full", () => {
    const registry = new CallbackRegistry<string>("Listener");
    const internals = registry as unknown as CallbackRegistryInternals;
    Object.defineProperty(internals.entries, "size", { value: 0x80000000 });

    expect(() => registry.register("overflow")).toThrow(
      "Listener callback handle namespace exhausted"
    );
  });
});
