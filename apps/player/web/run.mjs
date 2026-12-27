// Builds the player for a browser.
//
//     node apps/player/web/run.mjs           builds it and serves it on localhost
//     node apps/player/web/run.mjs build     only builds it, into target/player-web
//     node apps/player/web/run.mjs check     compares its state with the native player, without a GPU
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const PORT = 8114;
const CHECK = { bodies: 300, ticks: 600 };
const TYPES = {
    ".html": "text/html",
    ".js": "text/javascript",
    ".json": "application/json",
    ".wasm": "application/wasm",
};

const root = fileURLToPath(new URL("../../..", import.meta.url));
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const out = join(target, "player-web");
const cache = join(homedir(), ".cache/kepler");

const fail = (why) => {
    console.error(why);
    process.exit(1);
};

const run = (program, args, options = {}) => {
    const result = spawnSync(program, args, { cwd: root, stdio: "inherit", ...options });
    if (result.error) fail(`can't run ${program}: ${result.error.message}`);
    if (result.status !== 0) fail(`failed: ${program} ${args.join(" ")}`);
    return result.stdout;
};

// Jolt is C++, and this has the compiler for it. `cargo xtask tools` downloads it.
const wasiSdk = () => {
    if (process.env.WASI_SDK_PATH) return process.env.WASI_SDK_PATH;
    const name = existsSync(cache) && readdirSync(cache).filter((f) => f.startsWith("wasi-sdk-")).sort().at(-1);
    return name ? join(cache, name) : fail("no wasi-sdk: run `cargo xtask tools` first");
};

// Writes the JavaScript that belongs to the module. It must have the version of the crate.
const wasmBindgen = () => {
    const lock = readFileSync(join(root, "Cargo.lock"), "utf8");
    const [, version] = lock.match(/name = "wasm-bindgen"\r?\nversion = "(.+)"/);
    const folder = join(cache, `wasm-bindgen-${version}`);
    const program = join(folder, "bin", process.platform === "win32" ? "wasm-bindgen.exe" : "wasm-bindgen");
    if (!existsSync(program)) {
        run("cargo", ["install", "--locked", `wasm-bindgen-cli@${version}`, "--root", folder]);
    }
    return program;
};

const build = () => {
    const triple = "wasm32-unknown-unknown";
    run("cargo", ["build", "--release", "--locked", "-p", "kepler-player", "--target", triple], {
        env: { ...process.env, WASI_SDK_PATH: wasiSdk() },
    });
    const module = join(target, triple, "release/kepler-player.wasm");
    run(wasmBindgen(), [module, "--target", "web", "--no-typescript", "--remove-name-section", "--out-dir", out]);
    copyFileSync(join(root, "apps/player/web/index.html"), join(out, "index.html"));
    // Or an older Node reads the generated file as CommonJS. A browser doesn't need this.
    writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
};

const check = async () => {
    const { bodies, ticks } = CHECK;
    const args = ["run", "--release", "--locked", "-p", "kepler-player", "--"];
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const native = run("cargo", [...args, "--bodies", bodies, "--hashes", ticks].map(String), options);
    const want = native.trim().split("\n");
    const { initSync, hashes } = await import(pathToFileURL(join(out, "kepler-player.js")));
    initSync({ module: readFileSync(join(out, "kepler-player_bg.wasm")) });
    const got = Array.from(hashes(bodies, ticks), (hash) => hash.toString(16).padStart(16, "0"));
    if (want.length !== ticks || got.length !== ticks) fail(`${want.length} native ticks, ${got.length} as wasm`);
    const tick = want.findIndex((hash, i) => hash !== got[i]);
    if (tick >= 0) fail(`tick ${tick + 1}: ${want[tick]} natively, but ${got[tick]} as wasm`);
    console.log(`${ticks} ticks as wasm: equal to native, ${got.at(-1)} at the end`);
};

const serve = () => {
    const files = readdirSync(out);
    const server = createServer((request, response) => {
        const name = new URL(request.url, "http://localhost").pathname.slice(1) || "index.html";
        if (!files.includes(name)) return response.writeHead(404).end();
        // Or the browser keeps the old build.
        response.writeHead(200, { "Content-Type": TYPES[extname(name)], "Cache-Control": "no-store" });
        response.end(readFileSync(join(out, name)));
    });
    server.on("error", (error) => fail(`can't serve: ${error.message}`));
    // Only for this machine.
    server.listen(PORT, "127.0.0.1", () => console.log(`http://localhost:${PORT}, Ctrl+C stops it`));
};

const [command = "serve"] = process.argv.slice(2);
if (!["serve", "build", "check"].includes(command)) fail("usage: run.mjs [build | check]");
build();
if (command === "check") await check();
if (command === "serve") serve();
