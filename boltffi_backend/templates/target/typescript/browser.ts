import { BoltFFICancelledError, BoltFFIHandle, BoltFFIModule, CallbackRegistry, StreamCancellable, StreamSession, WASM_ABI_VERSION, instantiateBoltFFI, matchWireResult, utf8ByteCount, wireArraySize, wireMapSize, wireOptionalSize, wireResultSize, wireStringSize, writeOwnedUnexpectedCallbackError, writeUnexpectedCallbackError } from {{ runtime_package }};
import type { BoltFFIExports, Duration, WireCodec, WireResult } from {{ runtime_package }};
import { asUintN as __boltffiAsUintN, wasmBindgen as _wasmBindgen } from {{ imports_module }};

let _module: BoltFFIModule;
let _exports: BoltFFIExports;
const _callbackImports: Record<string, WebAssembly.ImportValue> = {};
{% for import in imports %}_callbackImports[{{ import }}] = (..._arguments: unknown[]) => {
  throw new Error("Wasm import " + {{ import }} + " has no installed TypeScript adapter");
};
{% endfor %}
{{ closure_adapters }}

export default async function init(source: BufferSource | Response | WebAssembly.Module): Promise<void> {
  let rollback: (() => void) | undefined;
  try {
    await instantiateBoltFFI(source, WASM_ABI_VERSION, {
      env: _callbackImports,
      wasmBindgen: _wasmBindgen,
      bind(module) {
        const previousModule = _module;
        const previousExports = _exports;
        _module = module;
        _exports = module.exports;
        rollback = () => {
          if (_module !== module) return;
          _module = previousModule;
          _exports = previousExports;
        };
      },
    });
{{ constant_initializers|indent(4, true) }}
  } catch (error) {
    rollback?.();
    throw error;
  }
}

// Lower-level counterpart to `options.signal` / `options.cancelId`.
// `callId` must be unique among in-flight calls -- see AsyncFutureManager.cancelById.
export function __boltffiCancelById(callId: number): void {
  _module.asyncManager.cancelById(callId);
}
