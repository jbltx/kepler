// Runs the test engine as wasm, in a browser or a JavaScript shell. The scripts run in the
// WebAssembly engine that it has.
import { keplerScripts } from "../../../crates/sim/script/src/web.mjs";

/** Takes the bytes of the engine and of its scripts. */
export async function start(engine, files) {
    const scripts = keplerScripts();
    const imports = { kepler_script: scripts.imports };
    const { exports } = await WebAssembly.instantiate(await WebAssembly.compile(engine), imports);
    scripts.connect(exports);
    const player = exports.player();
    for (const file of files) {
        const at = exports.alloc(file.length);
        new Uint8Array(exports.memory.buffer).set(file, at);
        exports.add(player, at, file.length);
    }
    while (!exports.ready(player)) await new Promise((done) => setTimeout(done, 1));
    return { exports, player };
}

/** All that the scripts did, one line each, as UTF-8. */
export function play({ exports, player }) {
    const length = exports.run(player);
    return new Uint8Array(exports.memory.buffer, exports.text(player), length).slice();
}

/** Microseconds for a damage formula and for 100,000 rounds of `Work`. */
export function time({ exports, player }) {
    return [[50_000, 0], [100, 100_000]].map(([calls, rounds]) => {
        let best = Infinity;
        for (let i = 0; i < 5; i++) {
            const start = performance.now();
            exports.work(player, calls, rounds);
            best = Math.min(best, performance.now() - start);
        }
        return (best / calls) * 1000;
    });
}
