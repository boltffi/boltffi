import { WasmBindgenModule } from {{ runtime_package|json }};
import { __wbg_set_wasm } from {{ glue_module|json }};
{% for (module, names) in modules %}import * as importedModule{{ loop.index0 }} from {{ module|json }};
{% endfor %}
export const asUintN = BigInt.asUintN;
export const wasmBindgen = new WasmBindgenModule({
{% for (module, names) in modules %}{% let module_index = loop.index0 %}  [{{ module|json }}]: {
{% for name in names %}    [{{ name|json }}]: importedModule{{ module_index }}[{{ name|json }}],
{% endfor %}  },
{% endfor %}}, __wbg_set_wasm);
{% if shared_memory %}
export function initSync({ module, memory }: { module: WebAssembly.Module, memory: WebAssembly.Memory }) {
  wasmBindgen.acquire();
  try {
    const env = Object.fromEntries(WebAssembly.Module.imports(module)
      .filter(entry => entry.module === "env" && entry.kind === "function")
      .map(({ name }) => [name, () => {
        throw new Error(`Only the worker that initialized BoltFFI can call ${name}`);
      }]));
    const imports = wasmBindgen.imports;
    const instance = new WebAssembly.Instance(module, {
      ...imports,
      [{{ glue_module|json }}]: { ...imports[{{ glue_module|json }}], memory },
      env,
    });
    if (instance.exports.memory !== memory) throw new Error("Worker did not attach to the shared memory");
    wasmBindgen.initialize(instance.exports);
    return instance.exports;
  } catch (error) {
    wasmBindgen.release();
    throw error;
  }
}
{% endif %}
