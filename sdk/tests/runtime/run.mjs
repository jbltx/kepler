// Runs the real runtime as wasm, in a browser's WebAssembly engine, and prints what it writes down.
// The drift block runs in the same engine, as a game's blocks do.
//
//     node run.mjs <runtime.wasm> <project, packed> <drift.wasm>
//     jsc -m run.mjs -- <the same>
import { keplerScripts } from "../../../crates/sim/script/src/web.mjs";

const isNode = typeof process !== "undefined";
const paths = isNode ? process.argv.slice(2) : arguments;
const fs = isNode && (await import("node:fs"));
const write = isNode ? console.log : print;
const read = (path) => (isNode ? fs.readFileSync(path) : readFile(path, "binary"));

const [runtime, project, drift] = paths.map(read);
const scripts = keplerScripts();
const imports = { kepler_script: scripts.imports };
const { exports } = await WebAssembly.instantiate(await WebAssembly.compile(runtime), imports);
scripts.connect(exports);

const copy = (bytes) => {
    const at = exports.alloc(bytes.length);
    new Uint8Array(exports.memory.buffer).set(bytes, at);
    return [at, bytes.length];
};
const player = exports.player();
exports.add(player, ...copy(project), ...copy(drift));
while (!exports.ready(player)) await new Promise((done) => setTimeout(done, 1));
const length = exports.run(player);
const text = new Uint8Array(exports.memory.buffer, exports.text(player), length);
// The text is UTF-8, and one of the shells has no decoder.
write(decodeURIComponent(escape(Array.from(text, (b) => String.fromCharCode(b)).join(""))).trimEnd());
