// Builds the player for a browser.
//
//     node apps/player/web/run.mjs           builds it and serves it on localhost
//     node apps/player/web/run.mjs --lan     builds it and serves it to the local network too, over
//                                            HTTPS with a self-signed certificate: a browser only
//                                            gives WebTransport to a secure page, so another
//                                            device can join `kepler serve-game --lan` from it
//     node apps/player/web/run.mjs build     only builds it, into target/player-web
//     node apps/player/web/run.mjs check     compares its state with the native player, plays its
//                                            replay natively, and a native replay as wasm, and
//                                            compares a skinned model and where a speech bubble
//                                            is, without a GPU. And fails if the gzipped page is
//                                            over its budget
//     node apps/player/web/run.mjs bench     measures a frame of arena with each post effect in
//                                            headless Chrome, and fails if one is over its budget.
//                                            CHROME names the browser, if it isn't in its usual place
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createSecureServer } from "node:https";
import { homedir, networkInterfaces, tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { constants, gzipSync } from "node:zlib";

const PORT = 8114;
const TICKS = 600;
// The gzipped page, in bytes: 10.47 MB at the end of December 2026, built for size. Most of it is
// arena's models and sounds. The whole font of the screens would break it, see
// `crates/present/ui/fonts/subset.py`. A bigger page needs a reason, and a new budget.
const PAGE_BUDGET = 10_700_000;
const BODIES = 300;
// The profile of the root `Cargo.toml` for a browser: smaller than `release`.
const PROFILE = "web";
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
    run("cargo", ["build", "--profile", PROFILE, "--locked", "-p", "kepler-player", "--target", triple], {
        env: { ...process.env, WASI_SDK_PATH: wasiSdk() },
    });
    const module = join(target, triple, PROFILE, "kepler-player.wasm");
    run(wasmBindgen(), [module, "--target", "web", "--no-typescript", "--remove-name-section", "--out-dir", out]);
    for (const page of ["index.html", "check.js"]) copyFileSync(join(root, "apps/player/web", page), join(out, page));
    // Or an older Node reads the generated file as CommonJS. A browser doesn't need this.
    writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
};

// `bodies` is undefined for arena.
const compare = (hashes, name, bodies) => {
    const args = ["run", "--release", "--locked", "-p", "kepler-player", "--", "--hashes", TICKS];
    if (bodies !== undefined) args.push("--bodies", bodies);
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const want = run("cargo", args.map(String), options).trim().split("\n");
    const got = Array.from(hashes(bodies, TICKS), (hash) => hash.toString(16).padStart(16, "0"));
    if (want.length !== TICKS || got.length !== TICKS) {
        fail(`${name}: ${want.length} native ticks, ${got.length} as wasm`);
    }
    const tick = want.findIndex((hash, i) => hash !== got[i]);
    if (tick >= 0) fail(`${name}, tick ${tick + 1}: ${want[tick]} natively, but ${got[tick]} as wasm`);
    console.log(`${name}: ${TICKS} ticks as wasm are equal to native, ${got.at(-1)} at the end`);
};

// The skinned test model in each of its clips: the same bits natively and as wasm.
const compareFigure = (figure) => {
    const args = ["run", "--release", "--locked", "-p", "kepler-player", "--", "--figure", TICKS];
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const want = run("cargo", args.map(String), options).trim().split("\n");
    const got = Array.from(figure(TICKS), (hash) => hash.toString(16).padStart(16, "0"));
    if (want.length !== TICKS || got.length !== TICKS) {
        fail(`the skinned model: ${want.length} native ticks, ${got.length} as wasm`);
    }
    const tick = want.findIndex((hash, i) => hash !== got[i]);
    if (tick >= 0) fail(`the skinned model, tick ${tick + 1}: ${want[tick]} natively, but ${got[tick]} as wasm`);
    console.log(`the skinned model: ${TICKS} ticks as wasm are equal to native, ${got.at(-1)} at the end`);
};

// Where goblin-1's speech bubble is while it walks and talks: over the goblin, within a pixel, and
// where the native player puts it, within half a pixel.
const compareBubble = (bubble) => {
    const NUMBERS = 8;
    const args = ["run", "--release", "--locked", "-p", "kepler-player", "--", "--bubble", TICKS];
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const want = run("cargo", args.map(String), options).trim().split("\n").map((line) => line.split(" ").map(Number));
    const got = Array.from(bubble(TICKS));
    if (want.length !== TICKS || got.length !== TICKS * NUMBERS) {
        fail(`the bubble: ${want.length} native ticks, ${got.length / NUMBERS} as wasm`);
    }
    let worst = 0;
    for (let tick = 0; tick < TICKS; tick++) {
        const [x, y, left, , right, bottom, opacity, clamped] = got.slice(tick * NUMBERS, (tick + 1) * NUMBERS);
        if (Number.isNaN(left) || opacity !== 1 || clamped !== 0) fail(`the bubble as wasm, tick ${tick + 1}: not over its goblin`);
        worst = Math.max(worst, Math.abs((left + right) / 2 - x), Math.abs(bottom - y));
        const off = want[tick].findIndex((n, i) => Math.abs(n - got[tick * NUMBERS + i]) > 0.5);
        if (off >= 0) fail(`the bubble, tick ${tick + 1}: ${want[tick]} natively, but ${got.slice(tick * NUMBERS, (tick + 1) * NUMBERS)} as wasm`);
    }
    if (worst > 1) fail(`the bubble as wasm is ${worst} pixels from its goblin`);
    console.log(`the bubble: ${TICKS} ticks as wasm are where native puts it, ${worst.toFixed(3)} pixels from its goblin at most`);
};

// What a browser downloads, gzipped as a server would send it.
const weigh = () => {
    const files = ["index.html", "kepler-player.js", "kepler-player_bg.wasm"];
    const level = { level: constants.Z_BEST_COMPRESSION };
    const bytes = files.reduce((sum, name) => sum + gzipSync(readFileSync(join(out, name)), level).length, 0);
    if (bytes > PAGE_BUDGET) fail(`the gzipped page is ${bytes} bytes, over its budget of ${PAGE_BUDGET}`);
    console.log(`the gzipped page: ${bytes} bytes, ${PAGE_BUDGET - bytes} under its budget`);
};

const check = async () => {
    weigh();
    const { initSync, hashes, replay, check, figure, bubble } = await import(pathToFileURL(join(out, "kepler-player.js")));
    initSync({ module: readFileSync(join(out, "kepler-player_bg.wasm")) });
    compare(hashes, "arena");
    compare(hashes, `a pile of ${BODIES}`, BODIES);
    compareFigure(figure);
    compareBubble(bubble);
    const file = join(out, "arena.replay");
    writeFileSync(file, replay(TICKS));
    // Natively: the game's own example, as the CLI plays projects only.
    const native = (...args) => ["run", "--release", "--locked", "-p", "kepler-arena", "--example", "replays", "--", ...args];
    run("cargo", native("check", file));
    // And the other way: a replay that the native program recorded.
    const recorded = join(out, "native.replay");
    const script = join(root, "games/arena/legacy/playtests/walk-into-lava.json");
    const options = { stdio: ["ignore", "ignore", "inherit"] };
    run("cargo", native("record", script, recorded), options);
    const said = check(readFileSync(recorded));
    if (!said.startsWith("the run is the same")) fail(`native.replay as wasm: ${said}`);
    console.log(`native.replay as wasm: ${said}`);    await checkServer();
};

// A frame takes a few milliseconds, and a measurement under a minute.
const BENCH_TIMEOUT = 180_000;

const chrome = () => {
    const known = [
        process.env.CHROME,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
    ];
    return known.find((path) => path && existsSync(path)) ?? fail("no Chrome: set CHROME to its program");
};

// The page measures in the browser and sends the table here. Its first line says whether it fits.
const bench = () => {
    const profile = mkdtempSync(join(tmpdir(), "kepler-bench-"));
    let browser;
    // Chrome writes to its profile until it has gone.
    const end = (code) => {
        const leave = () => {
            rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
            process.exit(code);
        };
        if (!browser || browser.exitCode !== null) return leave();
        browser.on("exit", leave);
        browser.kill();
    };
    const timer = setTimeout(() => {
        console.error(`no result from the browser after ${BENCH_TIMEOUT / 1000} s`);
        end(1);
    }, BENCH_TIMEOUT);
    serve((text) => {
        clearTimeout(timer);
        const [verdict, ...table] = text.split("\n");
        console.log(table.join("\n"));
        if (verdict !== "fits") console.error("a frame or a post effect takes longer than its budget");
        end(verdict === "fits" ? 0 : 1);
    }, () => {
        const args = [
            "--headless=new",
            "--enable-unsafe-webgpu",
            "--no-first-run",
            "--no-default-browser-check",
            `--user-data-dir=${profile}`,
            `http://localhost:${PORT}/index.html?bench`,
        ];
        browser = spawn(chrome(), args, { stdio: "ignore" });
        browser.on("error", (error) => fail(`can't start Chrome: ${error.message}`));
    });
};

// The page's certificate for the network, made once with `openssl`. It isn't the one of
// `kepler serve-game`: the page checks that one by its hash, and this one the visitor accepts.
const certificate = () => {
    const folder = join(target, "player-web-tls");
    const key = join(folder, "key.pem");
    const cert = join(folder, "cert.pem");
    if (!existsSync(key) || !existsSync(cert)) {
        mkdirSync(folder, { recursive: true });
        const args = ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "365"];
        args.push("-subj", "/CN=kepler web player", "-keyout", key, "-out", cert);
        // It writes dots while it makes the key, so it speaks only if it fails.
        const result = spawnSync("openssl", args, { stdio: ["ignore", "ignore", "pipe"], encoding: "utf8" });
        if (result.error || result.status !== 0) {
            fail(`can't make a certificate: --lan needs \`openssl\`\n${result.stderr ?? result.error.message}`);
        }
    }
    return { key: readFileSync(key), cert: readFileSync(cert) };
};

// This machine's IPv4 addresses on its networks.
const lanAddresses = (interfaces = networkInterfaces()) =>
    Object.values(interfaces)
        .flat()
        .filter((address) => address && (address.family === "IPv4" || address.family === 4) && !address.internal)
        .map((address) => address.address);

// Answers what `build` wrote that a browser loads, and 404 for the rest, such as the replays of
// `check`: a file without a type would make `writeHead` throw and stop the server. `measured` gets
// what the page of `?bench` sends. With `lan`, it speaks HTTPS.
const server = (measured, lan = false) => {
    const files = readdirSync(out).filter((name) => Object.hasOwn(TYPES, extname(name)));
    const handle = (request, response) => {
        if (measured && request.method === "POST" && request.url === "/bench") {
            let text = "";
            request.on("data", (chunk) => (text += chunk));
            request.on("end", () => {
                response.writeHead(204).end();
                measured(text);
            });
            return;
        }
        const name = new URL(request.url, "http://localhost").pathname.slice(1) || "index.html";
        if (!files.includes(name)) return response.writeHead(404).end();
        // Or the browser keeps the old build.
        response.writeHead(200, { "Content-Type": TYPES[extname(name)], "Cache-Control": "no-store" });
        response.end(readFileSync(join(out, name)));
    };
    return lan ? createSecureServer(certificate(), handle) : createServer(handle);
};

// `ready` runs once the server listens. With `lan`, it listens on every network over HTTPS.
const serve = (measured, ready, lan = false) => {
    const http = server(measured, lan);
    http.on("error", (error) => fail(`can't serve: ${error.message}`));
    const said = () => {
        if (!lan) return console.log(`http://localhost:${PORT}, Ctrl+C stops it`);
        const urls = ["localhost", ...lanAddresses()].map((host) => `https://${host}:${PORT}`);
        console.log(`${urls.join(" and ")}, Ctrl+C stops it`);
        console.log("the certificate is self-signed: a browser asks once whether to trust it");
        console.log("`kepler serve-game --lan` prints the page's address with the server's in it");
    };
    // Only for this machine, unless `lan`.
    http.listen(PORT, lan ? "0.0.0.0" : "127.0.0.1", ready ?? said);
};

// After `check` has left its replays in the folder: the server sends the page, and 404 for a
// replay, and still answers after that.
const checkServer = async () => {
    const http = server();
    await new Promise((listening) => http.listen(0, "127.0.0.1", listening));
    const base = `http://127.0.0.1:${http.address().port}`;
    try {
        for (const [name, want] of [["arena.replay", 404], ["native.replay", 404], ["index.html", 200]]) {
            const got = (await fetch(`${base}/${name}`)).status;
            if (got !== want) fail(`the server answers ${got} for ${name}, not ${want}`);
        }
    } catch (error) {
        fail(`the server stopped answering: ${error.message}`);
    } finally {
        http.close();
    }
    console.log("the server: the page, and 404 for a replay");
};

const args = process.argv.slice(2);
const lan = args.includes("--lan");
const [command = "serve", ...rest] = args.filter((arg) => arg !== "--lan");
const known = ["serve", "build", "check", "bench"].includes(command);
if (!known || rest.length > 0 || (lan && command !== "serve")) fail("usage: run.mjs [build | check | bench | --lan]");
build();
if (command === "check") await check();
if (command === "serve") serve(undefined, undefined, lan);
if (command === "bench") bench();
