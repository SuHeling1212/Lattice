let module;
const sheets = new Map();
const encoder = new TextEncoder();
const decoder = new TextDecoder();

self.onmessage = async ({ data }) => {
  const { id, wasm, request, sheetId, deleteSheet } = data;
  if (deleteSheet !== undefined) {
    sheets.delete(deleteSheet);
    return;
  }
  try {
    module ??= WebAssembly.compile(Uint8Array.from(atob(wasm), character => character.charCodeAt(0)));
    if (!sheets.has(sheetId)) {
      sheets.set(sheetId, module.then(compiled => WebAssembly.instantiate(compiled, {
        lattice: { monotonic_ms: () => performance.now() },
      })));
    }
    const engine = (await sheets.get(sheetId)).exports;
    const input = encoder.encode(JSON.stringify(request));
    const address = engine.request_buffer(input.length);
    if (!address) throw new Error("输入超出内核桥接限制");
    new Uint8Array(engine.memory.buffer, address, input.length).set(input);
    const output = engine.dispatch();
    const result = decoder.decode(new Uint8Array(engine.memory.buffer, output, engine.response_len()));
    self.postMessage({ id, result: JSON.parse(result) });
  } catch (error) {
    self.postMessage({ id, error: error.message });
  }
};
