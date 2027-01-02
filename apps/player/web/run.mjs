// Builds the player for a browser. The page plays any project, from the files beside it.
//
//     node apps/player/web/run.mjs serve <project>
//                                            builds it, cooks the project, and serves both on
//                                            localhost. Without a project, only `?bodies=300` plays
//     node apps/player/web/run.mjs serve <project> --lan
//                                            serves them to the local network too, over
//                                            HTTPS with a self-signed certificate: a browser only
//                                            gives WebTransport to a secure page, so another
//                                            device can join `kepler serve-game --lan` from it
//     node apps/player/web/run.mjs build     only builds it, into target/player-web
//     node apps/player/web/run.mjs check <project> <script>
//                                            plays the keys of a script in the project, and a pile
//                                            of bodies, and compares the state after each tick with
//                                            the native player's, and a skinned model, without a
//                                            GPU. And fails if the gzipped page is over its budget
//     node apps/player/web/run.mjs bench <project>
//                                            measures a frame of the project with each post effect in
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
// The gzipped page, in bytes, without a project: 2.61 MB in January 2027, built for size. The whole font of the screens would break it, see
// `crates/present/ui/fonts/subset.py`. A bigger page needs a reason, and a new budget.
const PAGE_BUDGET = 2_700_000;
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
// The list of the project's files, and the files. Not in `out`, which is the page of any project.
const content = join(target, "player-web-project");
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
    copyFileSync(join(root, "apps/player/web/index.html"), join(out, "index.html"));
    connectScripts();
    // Or an older Node reads the generated file as CommonJS. A browser doesn't need this.
    writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
};

// The player imports the functions that run the blocks' code from a module named `kepler_script`.
// A browser finds modules by their path only, so this writes one that gives them and names it in the
// JavaScript of wasm-bindgen.
const connectScripts = () => {
    copyFileSync(join(root, "crates/sim/script/src/web.mjs"), join(out, "kepler-script-engine.js"));
    const player = join(out, "kepler-player.js");
    const text = readFileSync(player, "utf8");
    const module = new WebAssembly.Module(readFileSync(join(out, "kepler-player_bg.wasm")));
    const names = WebAssembly.Module.imports(module).filter((i) => i.module === "kepler_script").map((i) => i.name);
    const bound = text.replaceAll('from "kepler_script"', 'from "./kepler-script.js"');
    if (names.length === 0 || bound === text) fail("the player imports no `kepler_script`, so no block would run");
    writeFileSync(player, bound);
    writeFileSync(join(out, "kepler-script.js"), [
        'import { keplerScripts } from "./kepler-script-engine.js";',
        "const scripts = keplerScripts();",
        "export const connect = (exports) => scripts.connect(exports);",
        `export const { ${names.join(", ")} } = scripts.imports;`,
        "",
    ].join("\n"));
};

// Cooks the blocks of `project`, and writes the files that the page plays.
const cook = (project) => {
    const args = ["run", "--release", "--locked", "-p", "kepler", "--", "build", resolve(project), "--web", "--out", content];
    run("cargo", args);
};

// What `args` say that the native player shows, and the hashes that the page gives.
const compare = (name, args, hashes) => {
    args = ["run", "--release", "--locked", "-p", "kepler-player", "--", ...args];
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const want = run("cargo", args.map(String), options).trim().split("\n");
    const got = Array.from(hashes, (hash) => hash.toString(16).padStart(16, "0"));
    if (want.length !== TICKS || got.length !== TICKS) {
        fail(`${name}: ${want.length} native ticks, ${got.length} as wasm`);
    }
    const tick = want.findIndex((hash, i) => hash !== got[i]);
    if (tick >= 0) fail(`${name}, tick ${tick + 1}: ${want[tick]} natively, but ${got[tick]} as wasm`);
    console.log(`${name}: ${TICKS} ticks as wasm are equal to native, ${got.at(-1)} at the end`);
};

// What a browser downloads, gzipped as a server would send it.
const weigh = () => {
    const files = ["index.html", "kepler-player.js", "kepler-script.js", "kepler-script-engine.js", "kepler-player_bg.wasm"];
    const level = { level: constants.Z_BEST_COMPRESSION };
    const bytes = files.reduce((sum, name) => sum + gzipSync(readFileSync(join(out, name)), level).length, 0);
    if (bytes > PAGE_BUDGET) fail(`the gzipped page is ${bytes} bytes, over its budget of ${PAGE_BUDGET}`);
    console.log(`the gzipped page: ${bytes} bytes, ${PAGE_BUDGET - bytes} under its budget`);
};

const check = async (project, script) => {
    weigh();
    const player = await import(pathToFileURL(join(out, "kepler-player.js")));
    const { connect } = await import(pathToFileURL(join(out, "kepler-script.js")));
    connect(player.initSync({ module: readFileSync(join(out, "kepler-player_bg.wasm")) }));
    const files = new player.ProjectFiles();
    for (const name of JSON.parse(readFileSync(join(content, "project.json"), "utf8"))) {
        files.add(name, readFileSync(join(content, "project", name)));
    }
    const keys = readFileSync(script, "utf8");
    compare(project, [resolve(project), "--hashes", TICKS, "--script", resolve(script)], await player.hashes(files, keys, TICKS));
    compare(`a pile of ${BODIES}`, ["--hashes", TICKS, "--bodies", BODIES], player.pileHashes(BODIES, TICKS));
    compare("the skinned model", ["--figure", TICKS], player.figure(TICKS));
    await checkServer();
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

// The project's list and files, by their address. Only these, so no address leads to another file.
const projectFiles = () => {
    const list = join(content, "project.json");
    if (!playing) return new Map();
    const names = JSON.parse(readFileSync(list, "utf8"));
    return new Map([["project.json", list], ...names.map((name) => [`project/${name}`, join(content, "project", name)])]);
};

// Answers what `build` and `cook` wrote that a browser loads, and 404 for the rest. `measured` gets
// what the page of `?bench` sends. With `lan`, it speaks HTTPS.
const server = (measured, lan = false) => {
    const files = readdirSync(out).filter((name) => Object.hasOwn(TYPES, extname(name)));
    const ofProject = projectFiles();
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
        let name;
        try {
            name = decodeURIComponent(new URL(request.url, "http://localhost").pathname.slice(1)) || "index.html";
        } catch {
            return response.writeHead(400).end();
        }
        const path = ofProject.get(name) ?? (files.includes(name) ? join(out, name) : undefined);
        if (!path) return response.writeHead(404).end();
        // The project's files are for the page to read, never for the browser to run.
        const type = name.startsWith("project/") ? "application/octet-stream" : TYPES[extname(name)];
        // Or the browser keeps the old build.
        const headers = { "Content-Type": type, "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" };
        response.writeHead(200, headers);
        response.end(readFileSync(path));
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

// The server sends the page and the project, and 404 for what is beside them, and still answers
// after that.
const checkServer = async () => {
    const http = server();
    await new Promise((listening) => http.listen(0, "127.0.0.1", listening));
    const base = `http://127.0.0.1:${http.address().port}`;
    try {
        const asked = [
            ["project.json", 200],
            ["project/project.toml", 200],
            ["project/Cargo.toml", 404],
            ["project/%2e%2e%2fproject.json", 404],
            ["%", 400],
            ["index.html", 200],
        ];
        for (const [name, want] of asked) {
            const got = (await fetch(`${base}/${name}`)).status;
            if (got !== want) fail(`the server answers ${got} for ${name}, not ${want}`);
        }
    } catch (error) {
        fail(`the server stopped answering: ${error.message}`);
    } finally {
        http.close();
    }
    console.log("the server: the page and the project, and 404 for the rest");
};

const args = process.argv.slice(2);
const lan = args.includes("--lan");
const [command = "serve", project, ...rest] = args.filter((arg) => arg !== "--lan");
const playing = project !== undefined;
// How many more words each takes, at least and at most.
const words = { serve: [0, 1], build: [0, 0], check: [2, 2], bench: [1, 1] }[command];
const count = rest.length + Number(playing);
if (!words || count < words[0] || count > words[1] || (lan && command !== "serve")) {
    fail("usage: run.mjs [serve [<project>] [--lan] | build | check <project> <script> | bench <project>]");
}
build();
if (playing) cook(project);
if (command === "check") await check(project, rest[0]);
if (command === "serve") serve(undefined, undefined, lan);
if (command === "bench") bench();
