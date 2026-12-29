// Builds the render samples for a browser: one page that lists them all, and shows each with
// ?sample=<name>.
//
//     node samples/render/web/run.mjs           builds it and serves it on localhost
//     node samples/render/web/run.mjs build     only builds it, into target/samples-web
//     node samples/render/web/run.mjs check     builds it and loads it in Node, without a GPU: the
//                                               list of the page has every sample
//     node samples/render/web/run.mjs bench     measures a frame of each sample with each stage in
//                                               headless Chrome, and fails if one is over its budget.
//                                               CHROME names the browser, if it isn't in its usual place
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// Not the player's, so that both can be served at once.
const PORT = 8115;
const TYPES = {
    ".html": "text/html",
    ".js": "text/javascript",
    ".json": "application/json",
    ".wasm": "application/wasm",
};
const NAME = "kepler-render-samples";

const root = fileURLToPath(new URL("../../..", import.meta.url));
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const out = join(target, "samples-web");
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
    run("cargo", ["build", "--release", "--locked", "-p", NAME, "--target", triple]);
    const module = join(target, triple, `release/${NAME}.wasm`);
    run(wasmBindgen(), [module, "--target", "web", "--no-typescript", "--remove-name-section", "--out-dir", out]);
    copyFileSync(join(root, "samples/render/web/index.html"), join(out, "index.html"));
    // Or an older Node reads the generated file as CommonJS. A browser doesn't need this.
    writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
};

// The page lists what `list` gives. Each sample must be there, in the order of the native list.
const check = async () => {
    const { initSync, list } = await import(pathToFileURL(join(out, `${NAME}.js`)));
    initSync({ module: readFileSync(join(out, `${NAME}_bg.wasm`)) });
    const options = { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" };
    const native = run("cargo", ["run", "--release", "--locked", "-p", NAME], options)
        .trim().split("\n").map((line) => line.split(/\s+/)[0]);
    const web = list().trim().split("\n").map((line) => line.split("\t")[0]);
    if (web.join(",") !== native.join(",")) fail(`the page lists ${web.join(", ")}, natively ${native.join(", ")}`);
    console.log(`the page lists each sample: ${web.join(", ")}`);
};

// A frame takes a few milliseconds, and all cases a few minutes at most.
const BENCH_TIMEOUT = 600_000;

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
const bench = (only) => {
    const profile = mkdtempSync(join(tmpdir(), "kepler-samples-bench-"));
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
        if (verdict !== "fits") console.error("a frame or a stage takes longer than its budget");
        end(verdict === "fits" ? 0 : 1);
    }, () => {
        const query = only ? `bench=${encodeURIComponent(only)}` : "bench";
        const args = [
            "--headless=new",
            "--enable-unsafe-webgpu",
            "--no-first-run",
            "--no-default-browser-check",
            `--user-data-dir=${profile}`,
            `http://localhost:${PORT}/index.html?${query}`,
        ];
        browser = spawn(chrome(), args, { stdio: "ignore" });
        browser.on("error", (error) => fail(`can't start Chrome: ${error.message}`));
    });
};

// `measured` gets what the page of `?bench` sends, and `ready` runs once the server listens.
const serve = (measured, ready) => {
    const files = readdirSync(out);
    const server = createServer((request, response) => {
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
    });
    server.on("error", (error) => fail(`can't serve: ${error.message}`));
    // Only for this machine.
    server.listen(PORT, "127.0.0.1", ready ?? (() => console.log(`http://localhost:${PORT}, Ctrl+C stops it`)));
};

const [command = "serve", only] = process.argv.slice(2);
if (!["serve", "build", "check", "bench"].includes(command)) fail("usage: run.mjs [build | check | bench [<sample>]]");
build();
if (command === "check") await check();
if (command === "serve") serve();
if (command === "bench") bench(only);
