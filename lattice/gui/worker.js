let enginePromise;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

self.onmessage = async ({ data }) => {
  const { id, wasm, request } = data;
  try {
    enginePromise ??= WebAssembly.instantiate(
      Uint8Array.from(atob(wasm), character => character.charCodeAt(0)),
      { lattice: { monotonic_ms: () => performance.now() } },
    ).then(({ instance }) => instance.exports);
    const engine = await enginePromise;
    const input = encoder.encode(JSON.stringify(request));
    const address = engine.request_buffer(input.length);
    if (!address) throw new Error("Workbook request exceeds the engine limit");
    new Uint8Array(engine.memory.buffer, address, input.length).set(input);
    const output = engine.dispatch();
    const result = decoder.decode(new Uint8Array(engine.memory.buffer, output, engine.response_len()));
    self.postMessage({ id, result: JSON.parse(result) });
  } catch (error) {
    self.postMessage({ id, error: error.message });
  }
};
