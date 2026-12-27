// Runs one scene as wasm and compares it with the native run in a folder.
// node wasm.mjs <module> <scene> <folder>
// node wasm.mjs <module> math, which prints the digest of kepler-math
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const [path, scene, folder] = process.argv.slice(2);
const module = await WebAssembly.compile(readFileSync(path));

if (scene === "math") {
    const { exports } = await WebAssembly.instantiate(module, {});
    // An i64 comes out signed.
    console.log(BigInt.asUintN(64, exports.math()).toString(16).padStart(16, "0"));
    process.exit(0);
}

const run = async (ticks, snapshot = Buffer.alloc(0)) => {
    const { exports } = await WebAssembly.instantiate(module, {});
    const copy = (bytes) => {
        const at = exports.alloc(bytes.length);
        new Uint8Array(exports.memory.buffer).set(bytes, at);
        return [at, bytes.length];
    };
    const out = exports.run(...copy(Buffer.from(scene)), ticks, ...copy(snapshot));
    return Buffer.from(exports.memory.buffer, out, ticks * 8);
};
const check = (what, first, got, want) => {
    for (let at = 0; at < want.length; at += 8) {
        if (got.readBigUInt64LE(at) !== want.readBigUInt64LE(at)) {
            console.error(`${what}: wasm differs from native at tick ${first + at / 8}`);
            process.exit(1);
        }
    }
};

const native = readFileSync(join(folder, `${scene}.hashes`));
const start = performance.now();
const hashes = await run(native.length / 8);
const ms = (performance.now() - start) / (native.length / 8);
check(scene, 0, hashes, native);

// A native snapshot must go on in wasm.
const files = readdirSync(folder).filter((f) => f.startsWith(`${scene}-`));
if (files.length === 0) throw new Error("no snapshots");
for (const file of files) {
    const tick = Number(file.match(/-(\d+)\.snapshot$/)[1]);
    const want = native.subarray(tick * 8, (tick + 400) * 8);
    const hashes = await run(want.length / 8, readFileSync(join(folder, file)));
    check(file, tick, hashes, want);
}
console.log(`${scene} as wasm: ${native.length / 8} ticks, ${ms.toFixed(3)} ms each, and ${files.length} native snapshots`);
