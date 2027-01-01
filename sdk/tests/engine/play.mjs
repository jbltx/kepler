// Runs the test engine as wasm, in a browser or a JavaScript shell. The scripts run in the
// WebAssembly engine that it has.
import { keplerScripts } from "../../../crates/sim/script/src/web.mjs";

/** Takes the bytes of the engine and of its scripts. */
export async function start(engine, files) {
    const scripts = keplerScripts();
    // How many modules and instances the engine still holds. It must drop each one.
    const live = { modules: 0, instances: 0 };
    const own = scripts.imports;
    const counted = {
        ...own,
        compile(...args) {
            live.modules++;
            return own.compile(...args);
        },
        drop_module(module) {
            live.modules--;
            own.drop_module(module);
        },
        start(module) {
            const instance = own.start(module);
            if (instance > 0) live.instances++;
            return instance;
        },
        drop_instance(instance) {
            live.instances--;
            own.drop_instance(instance);
        },
    };
    const imports = { kepler_script: counted };
    const { exports } = await WebAssembly.instantiate(await WebAssembly.compile(engine), imports);
    scripts.connect(exports);
    const player = exports.player();
    for (const file of files) {
        const at = exports.alloc(file.length);
        new Uint8Array(exports.memory.buffer).set(file, at);
        exports.add(player, at, file.length);
    }
    while (!exports.ready(player)) await new Promise((done) => setTimeout(done, 1));
    return { exports, player, live };
}

/** Throws if a module or an instance outlives the scripts. `play` drops them all. */
export function finish({ live }) {
    if (live.modules !== 0 || live.instances !== 0) {
        throw new Error(`left behind: ${live.modules} modules, ${live.instances} instances`);
    }
}

/** All that the scripts did, one line each, as UTF-8. */
export function play({ exports, player }) {
    const length = exports.run(player, 0);
    return new Uint8Array(exports.memory.buffer, exports.text(player), length).slice();
}

/** The systems' text after `ticks` ticks, as UTF-8. With only the drift block, the text of `Warm`. */
export function tick({ exports, player }, ticks) {
    const length = exports.run(player, ticks);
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
