// Plays a project on the built page in a real browser, which needs a GPU or a Vulkan driver:
//
//     node apps/player/web/run.mjs build
//     node apps/player/web/browser.mjs <project> <key> <folder for the pictures>
//
// <key> is one that the project binds for the first role that takes a person, such as KeyW. It
// plays the project alone on the page, then in the run that `kepler play <project> --hub` owns, and
// then on two pages that join `kepler serve-game <project>`. It fails if a page fails or stands still,
// if its state isn't the native player's before the key goes down, or still is after that, if the host
// gets no input of the key or ends with another state hash than the page, or if the two players that
// join don't get seats of their own. What no script can judge is in the pictures.
//
// CHROME names the browser, if it isn't in its usual place. CHROME_FLAGS adds flags to it.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const LONGEST = 600_000;
// How long a page may take to do what a check waits for, or a host to cook the project's blocks.
const PATIENCE = 180_000;
const SIZE = { width: 1280, height: 720 };

const root = fileURLToPath(new URL("../../..", import.meta.url));
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const page = join(target, "player-web");
const [folder, key, pictures, ...rest] = process.argv.slice(2);
if (!pictures || rest.length > 0) {
    console.error("usage: browser.mjs <project> <key, such as KeyW> <folder for the pictures>");
    process.exit(1);
}
const project = resolve(folder);
const work = mkdtempSync(join(tmpdir(), "kepler-browser-"));
// The host of a live run makes its hub there. Nothing of it stays, unless the project had one.
const hub = join(project, ".kepler");
const hadHub = existsSync(hub);

const children = [];
const finish = async (code) => {
    for (const child of children) {
        if (child.exitCode !== null || child.signalCode !== null) continue;
        const gone = new Promise((done) => child.once("exit", done));
        child.kill();
        await gone;
    }
    rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    if (!hadHub) rmSync(hub, { recursive: true, force: true });
    process.exit(code);
};
class Failed extends Error {}
const fail = (why) => {
    throw new Failed(why);
};

// Starts a program, and gathers what it says.
const start = (program, args) => {
    const child = spawn(program, args, { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
    child.said = "";
    for (const stream of [child.stdout, child.stderr]) stream.on("data", (data) => (child.said += data));
    child.on("error", (error) => (child.said += error.message));
    children.push(child);
    return child;
};
// What `look` gives, once it gives something.
const until = async (what, look) => {
    const end = Date.now() + PATIENCE;
    while (Date.now() < end) {
        const found = await look();
        if (found) return found;
        await wait(100);
    }
    return fail(`no ${what} after ${PATIENCE / 1000} s`);
};
const saidBy = (child, pattern) =>
    until(String(pattern), () => {
        const found = child.said.match(pattern);
        if (!found && child.exitCode !== null) fail(`it ended before it said ${pattern}:\n${child.said}`);
        return found;
    });

const chrome = () => {
    const known = [
        process.env.CHROME,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
    ];
    return known.find((path) => path && existsSync(path)) ?? fail("no Chrome: set CHROME to its program");
};

// Sends commands of the DevTools protocol to the target at `url`.
const connect = async (url) => {
    const socket = new WebSocket(url);
    await new Promise((done, failed) => {
        socket.onopen = done;
        socket.onerror = failed;
    });
    let next = 0;
    const waiting = new Map();
    socket.onmessage = ({ data }) => {
        const message = JSON.parse(data);
        waiting.get(message.id)?.(message);
        waiting.delete(message.id);
    };
    return (method, params = {}) =>
        new Promise((done, failed) => {
            const id = ++next;
            waiting.set(id, (m) => (m.error ? failed(new Error(`${method}: ${m.error.message}`)) : done(m.result)));
            socket.send(JSON.stringify({ id, method, params }));
        });
};

// A browser with a profile of its own. A page that isn't in front gets no frames, so each player has
// a browser.
const browse = async (name) => {
    const profile = join(work, name);
    const browser = start(chrome(), [
        "--headless=new", "--enable-unsafe-webgpu", "--no-first-run", "--no-default-browser-check", "--mute-audio",
        ...(process.env.CHROME_FLAGS?.split(" ") ?? []),
        `--window-size=${SIZE.width},${SIZE.height}`, `--user-data-dir=${profile}`,
        "--remote-debugging-port=0", "about:blank",
    ]);
    const [, port] = await saidBy(browser, /DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//);
    const targets = () => fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json());
    const tab = await until("tab", async () => (await targets()).find((t) => t.type === "page"));
    const send = await connect(tab.webSocketDebuggerUrl);
    await send("Emulation.setDeviceMetricsOverride", { ...SIZE, deviceScaleFactor: 1, mobile: false });
    const look = async (expression, awaitPromise = false) =>
        (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise })).result.value;
    const text = (id) => look(`(() => { const e = document.getElementById("${id}"); return e && !e.hidden ? e.textContent : "" })()`);
    const tick = async () => {
        const failed = await text("failed");
        if (failed) fail(`${name}: the page failed: ${failed}`);
        return Number((await text("status"))?.match(/\| tick (\d+)/)?.[1] ?? 0);
    };
    return {
        look,
        text,
        tick,
        // The tick that the page shows, and its state hash.
        async state() {
            const found = (await text("status")).match(/\| tick (\d+) \| ([0-9a-f]{16})/);
            if (!found) fail(`${name}: no state hash in the status`);
            return { tick: Number(found[1]), hash: found[2] };
        },
        // Loads the page at `url`, and waits until it plays. Chrome's GPU process starts slowly on a
        // busy machine, and until it runs, the page finds no adapter: so ask for one before (#591).
        async open(url) {
            const empty = new URL("project.json", url).href;
            await send("Page.navigate", { url: empty });
            await until("WebGPU adapter", () => look(
                `(async () => location.href === ${JSON.stringify(empty)} && !!(await navigator.gpu?.requestAdapter()))()`,
                true,
            ));
            await send("Page.navigate", { url });
            await until(`tick at ${url}`, tick);
        },
        key: (type) =>
            send("Input.dispatchKeyEvent", {
                type, code: key, key: key.replace(/^Key/, "").toLowerCase(),
                windowsVirtualKeyCode: key.charCodeAt(key.length - 1),
            }),
        async picture(file) {
            const { data } = await send("Page.captureScreenshot", { format: "png" });
            writeFileSync(join(pictures, file), Buffer.from(data, "base64"));
        },
    };
};

// Holds the key for a while. The page must play on meanwhile.
const hold = async (player, seconds) => {
    const before = await player.tick();
    await player.key("keyDown");
    await wait(seconds * 1000);
    await player.key("keyUp");
    const after = await player.tick();
    if (after < before + seconds * 20) fail(`the page went from tick ${before} to ${after} in ${seconds} s`);
};

// The state hash after each tick without a key, from the native player.
const untouched = (ticks) => {
    const args = ["run", "--release", "--locked", "-p", "kepler-player", "--", project, "--hashes", ticks];
    const native = spawnSync("cargo", args.map(String), { cwd: root, encoding: "utf8" });
    if (native.status !== 0) fail(`the native player failed: ${native.stderr}`);
    return native.stdout.trim().split("\n");
};

const alone = async (base, player) => {
    await player.open(`${base}/`);
    const before = await player.state();
    await player.picture("start.png");
    await hold(player, 2);
    const after = await player.state();
    await player.picture("moved.png");
    const want = untouched(after.tick);
    if (want[before.tick - 1] !== before.hash) {
        fail(`tick ${before.tick}: ${want[before.tick - 1]} natively, but ${before.hash} on the page`);
    }
    if (want[after.tick - 1] === after.hash) fail(`tick ${after.tick}: the key changed nothing`);
    console.log(`alone: the same state as native at tick ${before.tick}, and another with the key at ${after.tick}`);
    console.log(`alone: tick ${await player.tick()}, keys: ${await player.text("keys")}`);
};

const live = async (base, host, player) => {
    await player.open(`${base}/?live`);
    await hold(player, 2);
    await player.picture("live.png");
    console.log(`live: keys: ${await player.text("keys")}`);
    host.kill("SIGINT");
    const end = await until("end of the live run", () => player.look("globalThis.kepler?.end ?? null"));
    const [, ticks, inputs] = await saidBy(host, /recorded (\d+) ticks .*?with (\d+) inputs/);
    if (Number(inputs) === 0) fail(`the host got no input:\n${host.said}`);
    if (Number(ticks) !== end.tick || !host.said.includes(end.hash)) {
        fail(`the page ended at tick ${end.tick} with ${end.hash}, and the host:\n${host.said}`);
    }
    console.log(`live: the page and the host end at tick ${end.tick} with ${end.hash}, after ${inputs} inputs`);
};

const joined = async (base, kepler, first) => {
    const server = start(kepler, ["serve-game", project, "--port", "0"]);
    const [, url] = await saidBy(server, /(https:\/\/127\.0\.0\.1:\d+)/);
    const [, hash] = await saidBy(server, /\b([0-9a-f]{64})\b/);
    const address = `${base}/?join=${encodeURIComponent(url)}&hash=${hash}`;
    const second = await browse("second");
    await first.open(address);
    await second.open(address);
    await hold(first, 2);
    await first.picture("joined-first.png");
    await second.picture("joined-second.png");
    const seats = new Set([...server.said.matchAll(/takes seat (\d+ \S+)/g)].map(([, seat]) => seat));
    if (seats.size !== 2) fail(`the two players have the seats ${[...seats]}:\n${server.said}`);
    const [one, two] = [await first.text("keys"), await second.text("keys")];
    console.log(`joined: the first has the keys: ${one}\njoined: the second has the keys: ${two}`);
    return server;
};

const play = async () => {
    mkdirSync(pictures, { recursive: true });
    if (!existsSync(join(page, "index.html"))) fail("no page: run `node apps/player/web/run.mjs build` first");
    const built = spawnSync("cargo", ["build", "--release", "--locked", "-p", "kepler"], { cwd: root, stdio: "inherit" });
    if (built.status !== 0) fail("kepler doesn't build");
    const kepler = join(target, "release/kepler");
    const host = () =>
        start(kepler, ["play", project, "--hub", "--page", page, "--port", "0", "--out", join(work, "live.replay")]);
    const first = await browse("first");
    if (!hadHub) {
        // A hub needs members. Nobody joins as this one.
        mkdirSync(hub);
        writeFileSync(join(hub, "hub.json"), '{"members": [{"agent": "nobody", "roles": ["player"], "writes": []}]}');
    }
    const running = host();
    const [, base] = await saidBy(running, /(http:\/\/127\.0\.0\.1:\d+)/);
    // The same host serves the page for all three.
    await alone(base, first);
    const server = await joined(base, kepler, first);
    await live(base, running, first);
    console.log(`the server said:\n${server.said.trim()}\nthe host said:\n${running.said.trim()}`);
};

setTimeout(() => {
    console.error("browser: it didn't end in time");
    finish(1);
}, LONGEST).unref();
try {
    await play();
    await finish(0);
} catch (error) {
    console.error(`browser: ${error instanceof Failed ? error.message : error.stack}`);
    await finish(1);
}
