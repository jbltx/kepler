// Headless Chrome plays the hero on the page of the other machine, with keys and the mouse through
// the DevTools protocol. Prints where the run ended for the page, as JSON.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, openSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { setTimeout as wait } from "node:timers/promises";

const PAGE = "http://host:8114/?live";
const LONGEST = 240_000;
// How long Chrome may take to offer a WebGPU adapter, see `adapter`.
const ADAPTER = 60_000;

let title = "";
const fail = (why) => {
    console.error(`hero: ${why}. The page said: ${title}`);
    process.exit(1);
};
setTimeout(() => fail("the run didn't end in time"), LONGEST).unref();

const chrome = spawn("chromium", [
    "--headless=new", "--no-sandbox", "--disable-dev-shm-usage", "--window-size=640,400",
    // WebGPU on lavapipe, see the Dockerfile.
    "--enable-unsafe-webgpu", "--enable-features=Vulkan", "--use-angle=vulkan", "--use-vulkan=native",
    "--disable-vulkan-surface", "--ignore-gpu-blocklist",
    // WebGPU needs a secure page. Through the owner's tunnel the page is on localhost, which is one.
    "--unsafely-treat-insecure-origin-as-secure=http://host:8114",
    "--remote-debugging-port=9222", "about:blank",
// run.sh shows what Chrome said if the run fails.
], { stdio: ["ignore", "ignore", openSync("/shared/chrome.log", "w")] });
process.on("exit", () => chrome.kill());

let target;
while (!target) {
    try {
        const targets = await (await fetch("http://127.0.0.1:9222/json/list")).json();
        target = targets.find((t) => t.type === "page");
    } catch {}
    if (!target) await wait(200);
}
// Sends commands of the DevTools protocol to the target at `url`.
const connect = async (url) => {
    const socket = new WebSocket(url);
    await new Promise((resolve, reject) => {
        socket.onopen = resolve;
        socket.onerror = reject;
    });
    let next = 0;
    const waiting = new Map();
    socket.onmessage = ({ data }) => {
        const message = JSON.parse(data);
        waiting.get(message.id)?.(message);
        waiting.delete(message.id);
    };
    return (method, params = {}) => new Promise((resolve, reject) => {
        const id = ++next;
        waiting.set(id, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
        socket.send(JSON.stringify({ id, method, params }));
    });
};
const send = await connect(target.webSocketDebuggerUrl);
const look = async (expression, awaitPromise = false) =>
    (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise })).result.value;

// Chrome's GPU process starts slowly on a busy machine, and until it runs, `requestAdapter` gives
// null. The page asks once, and it opens its connection to the host before, so it can't simply
// load again (#591). So we ask on an empty page of our own until Chrome has an adapter, and only
// then load the page. WebGPU needs a secure page, and localhost is one.
const adapter = async () => {
    const server = createServer((_, response) => response.end("<!doctype html>"));
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    const empty = `http://127.0.0.1:${server.address().port}/`;
    await send("Page.navigate", { url: empty });
    const started = Date.now();
    let tries = 0;
    let found = null;
    while (!found && Date.now() - started < ADAPTER) {
        // Before the empty page has loaded, this still asks about:blank, which has no WebGPU.
        found = await look(`(async () => location.href === ${JSON.stringify(empty)} && navigator.gpu
            ? (await navigator.gpu.requestAdapter()) !== null : null)()`, true);
        if (found === false) tries += 1;
        if (!found) await wait(500);
    }
    server.close();
    const seconds = ((Date.now() - started) / 1000).toFixed(1);
    if (found) {
        if (tries > 0) {
            const times = tries === 1 ? "once" : `${tries} times`;
            console.error(`hero: WebGPU had no adapter ${times}, and one after ${seconds} s: `
                + "Chrome's GPU process started slowly");
        }
        return;
    }
    // Chrome says whether its flags turned WebGPU off, only to the browser's own target.
    let status = "unknown";
    try {
        const { webSocketDebuggerUrl } = await (await fetch("http://127.0.0.1:9222/json/version")).json();
        const info = await (await connect(webSocketDebuggerUrl))("SystemInfo.getInfo");
        status = info.gpu.featureStatus.webgpu ?? "missing";
    } catch (e) {
        status = `unknown: ${e.message}`;
    }
    fail(`WebGPU had no adapter in ${tries} tries over ${seconds} s. `
        + (status === "enabled"
            ? "Chrome's flags allow it, so its GPU process didn't start, see chrome.log"
            : `Chrome's flags turned it off, its status is ${status}`));
};
await adapter();

await send("Page.navigate", { url: PAGE });
const check = async () => {
    const failed = await look(`(() => { const f = document.getElementById("failed"); return f && !f.hidden ? f.textContent : null })()`);
    if (failed) fail(`the page failed: ${failed}`);
};
// It shows ticks once the state of the host came.
for (;;) {
    await check();
    title = String(await look("document.title"));
    if (title.includes("| tick ") && !title.startsWith("waiting")) break;
    await wait(250);
}
// From now on the network is bad, on both machines.
const { DELAY, JITTER, LOSS } = process.env;
execFileSync("tc", ["qdisc", "add", "dev", "eth0", "root", "netem", "delay", DELAY, JITTER, "loss", LOSS]);
writeFileSync("/shared/loaded", "");
await look(`document.getElementById("canvas").focus()`);

const KEYS = { w: 87, a: 65, s: 83, d: 68 };
const key = (type, letter) => send("Input.dispatchKeyEvent", {
    type, key: letter, code: `Key${letter.toUpperCase()}`, windowsVirtualKeyCode: KEYS[letter],
});
const click = async () => {
    for (const type of ["mousePressed", "mouseReleased"]) {
        await send("Input.dispatchMouseEvent", { type, x: 320, y: 200, button: "left", clickCount: 1 });
    }
};

let pressed = 0;
let end = null;
for (let turn = 0; !end; turn++) {
    // Short steps that come back, so the hero stays out of the lava at 6 m.
    const letter = "dsaw"[turn % 4];
    await key("keyDown", letter);
    await wait(600);
    await key("keyUp", letter);
    pressed += 1;
    // A fireball could take goblin-1 down before the session saw it fall back, see session.mjs.
    if (existsSync("/shared/fell-back")) {
        await click();
        pressed += 1;
    }
    await check();
    title = String(await look("document.title"));
    end = await look("globalThis.kepler?.end ?? null");
}
// run.sh checks the tick and the hash. A connection that broke at the very end lost nothing then.
if (end.why !== "the host ended the run") console.error(`hero: ${end.why}`);
console.log(JSON.stringify({ ...end, pressed }));
process.exit(0);
