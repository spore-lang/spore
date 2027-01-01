// Use in a Worker. Each command gets fresh VM state and owns its output bytes.
export async function createRunner(wasmBytes) {
  const module = await WebAssembly.compile(wasmBytes);
  const utf8 = new TextEncoder();
  function open() {
    const instance = new WebAssembly.Instance(module);
    if (instance.exports.init() !== 0) throw new Error("Cannot load Spore program");
    return instance.exports;
  }

  let app = open();
  return async function run(argv, stdin = new Uint8Array()) {
    if (!Array.isArray(argv) || argv.some(s => typeof s !== "string" || s.includes("\0"))) {
      throw new TypeError("Expected an argument list without embedded NULs");
    }
    if (!(stdin instanceof Uint8Array)) throw new TypeError("Expected stdin bytes");
    const args = utf8.encode(argv.length ? argv.join("\0") + "\0" : "");
    const size = args.length + stdin.length;
    if (size > 16 * 1024 * 1024) throw new RangeError("Invocation exceeds 16 MiB");

    try {
      app ??= open();
      const address = app.input(size);
      const packet = new Uint8Array(app.memory.buffer, address, size);
      packet.set(args);
      packet.set(stdin, args.length);
      const code = app.run(argv.length);
      const copy = (p, n) => new Uint8Array(app.memory.buffer, p, n).slice();
      const stdout = copy(app.stdout_ptr(), app.stdout_len());
      const stderr = copy(app.stderr_ptr(), app.stderr_len());
      return {code, stdout, stderr};
    } catch (error) {
      // A WebAssembly trap can interrupt cleanup. Reinstantiate on the next call.
      app = undefined;
      throw error;
    }
  };
}
