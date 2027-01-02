// A player session that drives the role `helper` through the hub on the other machine, as a Claude
// session would with docs/characters.md. A script decides, so no model runs. Prints what happened as
// JSON.
import { execFileSync } from "node:child_process";
import { setTimeout as wait } from "node:timers/promises";

const HOLD = 120;
const env = {
    ...process.env,
    KEPLER_AGENT: "claude",
    KEPLER_HUB: "host:7878",
    KEPLER_TOKEN_FILE: "/shared/claude.token",
};

const fail = (why) => {
    console.error(`session: ${why}`);
    process.exit(1);
};

// The hub's answer, or the refusal when the command fails with 1.
const kepler = (args, input) => {
    try {
        const out = execFileSync("kepler", ["hub", ...args], { env, input, encoding: "utf8" });
        return JSON.parse(out);
    } catch (error) {
        if (error.status === 1 && error.stdout) return JSON.parse(error.stdout);
        fail(`kepler hub ${args.join(" ")}: ${error.stderr || error.message}`);
    }
};
const call = (request, type) => {
    const reply = kepler(["call"], JSON.stringify(request)).reply;
    if (reply?.type !== type) fail(`${JSON.stringify(request)}: ${JSON.stringify(reply)}`);
    return reply;
};
const sense = () => call({ type: "sense" }, "sensed");
const push = (value) => call({ type: "act", action: { Push: value } }, "acted").tick;

const acted = [];
// Pushes by what it senses: on if it holds nothing, else off.
const think = async (seconds) => {
    const end = Date.now() + seconds * 1000;
    while (Date.now() < end) {
        acted.push(push(sense().sight.held?.Push ? 0 : 1));
        await wait(250);
    }
};

kepler(["open", "--role", "player", "play the helper"]);
const driving = call({ type: "drive", game: "still-field", character: "helper" }, "driving");
if (driving.deadline !== HOLD) fail(`drive: ${JSON.stringify(driving)}`);

await think(8);
// Silent for longer than the actions hold, as a model that thinks long.
const last = push(1);
acted.push(last);
let sensed = sense();
while (sensed.tick < last + HOLD + 10) {
    await wait(200);
    sensed = sense();
}
if (sensed.sight.held !== null || sensed.sight.until !== null) {
    fail(`it still holds after the deadline: ${JSON.stringify(sensed)}`);
}
const letGoBy = sensed.tick;
// The late one counts from its own tick.
const late = push(1);
if (late <= last + HOLD) fail(`late: ${late}`);
acted.push(late);
await think(5);
kepler(["close"]);
console.log(JSON.stringify({ acted: acted.length, last, letGoBy, late }));
