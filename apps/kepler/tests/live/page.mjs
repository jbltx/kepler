// Plays a role of the project as the page of the web player does: over the WebSocket of the other
// machine, with the same messages. Nothing draws, and the host's hashes stand for the state. Prints
// where the run ended for the page, as JSON.
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const PAGE = "http://host:8114";
const LONGEST = 240_000;

let tick = null;
let hash = null;
let player = null;
let role = null;
// How many of the host's steps had a push of this player.
let pushed = 0;
let changes = 0;

const fail = (why) => {
    console.error(`page: ${why}, at tick ${tick}`);
    process.exit(1);
};
setTimeout(() => fail("the run didn't end in time"), LONGEST).unref();

if (!(await fetch(`${PAGE}/?live`)).ok) fail("the host serves no page");

// A hash has 64 bits, and a number of JavaScript only 53, so this reads its digits.
const hashIn = (text) => BigInt(text.match(/"hash":(\d+)/)[1]).toString(16).padStart(16, "0");

// A browser sends its page as the origin by itself.
const socket = new WebSocket(`${PAGE.replace("http", "ws")}/live`, { headers: { Origin: PAGE } });
socket.binaryType = "arraybuffer";
socket.onopen = () => socket.send("take person");

// Once the seat and the state came, the network is bad, on both machines.
const play = () => {
    const { DELAY, JITTER, LOSS } = process.env;
    execFileSync("tc", ["qdisc", "add", "dev", "eth0", "root", "netem", "delay", DELAY, JITTER, "loss", LOSS]);
    writeFileSync("/shared/loaded", "");
    setInterval(() => {
        if (socket.readyState !== WebSocket.OPEN) return;
        changes += 1;
        socket.send(JSON.stringify([{ player, values: { Push: changes % 2 } }]));
    }, 300);
};

let hasState = false;
socket.onmessage = ({ data }) => {
    if (typeof data !== "string") {
        hasState = true;
    } else if (data.startsWith("seat ")) {
        const [, number, name] = data.split(" ");
        [player, role] = [Number(number), name];
    } else if (data === "watch") {
        fail("the host gave it no role");
    } else if (tick === null) {
        tick = JSON.parse(data).start;
        hash = hashIn(data);
    } else {
        const step = JSON.parse(data);
        if (step.tick !== tick) fail(`the host sent tick ${step.tick}`);
        tick += 1;
        hash = hashIn(data);
        if (step.inputs.some((input) => input.player === player && input.values.Push === 1)) pushed += 1;
        return;
    }
    if (hasState && player !== null && changes === 0) play();
};
socket.onclose = ({ wasClean }) => {
    // run.sh checks the tick and the hash. A connection that broke at the very end lost nothing then.
    if (!wasClean) console.error("page: the connection to the host broke");
    console.log(JSON.stringify({ tick, hash, player, role, pushed, changes }));
    process.exit(0);
};
