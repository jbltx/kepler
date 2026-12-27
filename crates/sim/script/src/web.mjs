// Runs the scripts of a game with the browser's own WebAssembly engine. See web.rs, which says what
// each function here gives back.
//
//     const scripts = keplerScripts();
//     const imports = { kepler_script: scripts.imports };
//     const { instance } = await WebAssembly.instantiateStreaming(fetch("game.wasm"), imports);
//     scripts.connect(instance.exports);

const HOST = "kepler_script_host_";
const FUNCTIONS = ["kepler_describe", "kepler_heap", "kepler_run"];
const GLOBALS = ["kepler:fuel", "kepler:depth", "kepler:no-memory"];
const [DONE, TRAPPED, STOPPED, MACHINE] = [0, 1, 2, 3];

// The engine has an error for the script, so the script must not go on.
const STOP = new Error("the engine stopped the script");

// For what isn't the script's fault. Not every shell has a console.
const report = (error) => globalThis.console?.error(error);

export function keplerScripts() {
    let engine;
    let next = 1;
    const modules = new Map();
    const instances = new Map();

    const bytes = (memory, at, length) => new Uint8Array(memory.buffer, at >>> 0, length >>> 0);

    // The engine's functions for one script. A script can't have them directly: when one fails, it
    // has to return first, so that the engine's own stack is in order. Then this leaves the script.
    const host = (instance) => {
        const functions = {};
        for (const [name, run] of Object.entries(engine)) {
            if (!name.startsWith(HOST)) continue;
            functions[name.slice(HOST.length)] = (...args) => {
                let result;
                let stopped;
                try {
                    result = run(instance.context, ...args);
                    stopped = engine.kepler_script_stopped(instance.context);
                } catch (error) {
                    instance.crash = { error };
                    throw error;
                }
                if (stopped) throw STOP;
                return result;
            };
        }
        return { kepler: functions };
    };

    const imports = {
        compile(at, length) {
            const id = next++;
            const module = { state: 0 };
            modules.set(id, module);
            WebAssembly.compile(bytes(engine.memory, at, length).slice()).then(
                (code) => {
                    module.code = code;
                    module.state = 1;
                },
                (error) => {
                    report(error);
                    module.state = 2;
                },
            );
            return id;
        },
        compiled: (module) => modules.get(module).state,
        drop_module: (module) => void modules.delete(module),

        start(module) {
            const instance = { context: 0, result: 0, crash: undefined };
            try {
                const { exports } = new WebAssembly.Instance(modules.get(module).code, host(instance));
                instance.memory = exports.memory;
                instance.functions = FUNCTIONS.map((name) => exports[name]);
                const own = Object.keys(exports).filter((name) => name.startsWith("kepler:global:"));
                instance.globals = [...GLOBALS, ...own].map((name) => exports[name]);
            } catch (error) {
                if (error instanceof WebAssembly.RuntimeError) return 0;
                report(error);
                return -1;
            }
            const id = next++;
            instances.set(id, instance);
            return id;
        },
        drop_instance: (instance) => void instances.delete(instance),

        call(id, which, entry, cause, fuel, depth, context) {
            const instance = instances.get(id);
            const [fuelLeft, depthLeft, noMemory] = instance.globals;
            fuelLeft.value = fuel;
            depthLeft.value = depth;
            noMemory.value = 0;
            instance.context = context;
            try {
                instance.result = instance.functions[which](entry, cause) ?? 0;
                return DONE;
            } catch (error) {
                // The engine itself crashed, not the script. Nothing can go on after that.
                if (instance.crash) throw instance.crash.error;
                if (error === STOP) return STOPPED;
                if (error instanceof WebAssembly.RuntimeError) return TRAPPED;
                // Such as the browser's own limit of nested calls, which has no type of its own.
                report(error);
                return MACHINE;
            }
        },
        result: (instance) => instances.get(instance).result,
        global: (instance, which) => instances.get(instance).globals[which].value,
        set_global(instance, which, value) {
            instances.get(instance).globals[which].value = value;
        },

        size: (instance) => instances.get(instance).memory.buffer.byteLength,
        grow(instance, pages) {
            try {
                instances.get(instance).memory.grow(pages);
                return 1;
            } catch (error) {
                report(error);
                return 0;
            }
        },
        read: (instance, from, length, to) =>
            copy(instances.get(instance).memory, from, length, engine.memory, to),
        write: (instance, to, length, from) =>
            copy(engine.memory, from, length, instances.get(instance).memory, to),
    };

    const copy = (from, at, length, to, start) => {
        const fits = (memory, first) => (first >>> 0) + (length >>> 0) <= memory.buffer.byteLength;
        if (!fits(from, at) || !fits(to, start)) return 0;
        bytes(to, start, length).set(bytes(from, at, length));
        return 1;
    };

    return {
        imports,
        /** Call it with the engine's exports before anything of the engine runs. */
        connect(exports) {
            engine = exports;
        },
    };
}
