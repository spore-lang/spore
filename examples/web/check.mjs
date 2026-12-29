// Run with the two built modules described in README.md.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createRunner} from "./runner.mjs";

async function load(url) {
  const bytes = await readFile(url);
  assert.deepEqual(WebAssembly.Module.imports(await WebAssembly.compile(bytes)), []);
  return createRunner(bytes);
}

const versions = await load(new URL("../../.artifacts/web/versions.wasm", import.meta.url));
const check = await load(new URL("../../.artifacts/web/utf8.wasm", import.meta.url));
const encode = s => new TextEncoder().encode(s);
const first = await versions(["compare", "1.0.0-rc.2", "1.0.0"]);
assert.equal(first.code, 0);
assert.deepEqual(first.stdout, encode("less\n"));
assert.equal((await versions(["validate", "01.0.0"])).code, 1);
assert.equal((await versions([])).code, 2);
await assert.rejects(versions(["invalid\0argument"]), TypeError);
assert.deepEqual(await versions(["validate", "1.2.3"]), {
  code: 0, stdout: encode("valid\n"), stderr: encode("")
});
assert.deepEqual(first.stdout, encode("less\n"));

const denied = await check(["path"]);
assert.equal(denied.code, 2);
assert.match(new TextDecoder().decode(denied.stderr), /only standard input/);
const invalid = new Uint8Array(4097);
invalid[4096] = 255;
assert.deepEqual(await check(["-"], invalid), {
  code: 1, stdout: encode(""), stderr: encode("-: invalid UTF-8 at byte 4096\n")
});
assert.deepEqual(await check([], encode("Spore\0种子")), {
  code: 0, stdout: encode(""), stderr: encode("")
});
