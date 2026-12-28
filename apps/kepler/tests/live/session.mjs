// A player session that drives goblin-1 through the hub on the other machine, as a Claude session
// would with docs/characters.md. A script decides, so no model runs. Prints what happened as JSON.
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { setTimeout as wait } from "node:timers/promises";

const DEADLINE = 120;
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
const call = (request) => {
    const answer = kepler(["call"], JSON.stringify(request));
    return answer.reply ?? { refusal: answer.refusal };
};
// The hero casts once the fallback was seen, see hero.mjs. A fireball can take the goblin down, and
// then it stands nowhere.
let down = false;
const sense = () => {
    const sensed = call({ type: "sense" });
    if (sensed.type === "sensed") return sensed;
    if (fellBackBy !== undefined && sensed.refusal?.code === "notFound") return null;
    fail(`sense: ${JSON.stringify(sensed)}`);
};

// The first one it sees, or else towards the middle of the arena.
const decide = (sight) => {
    const name = sight.sees?.[0]?.name;
    if (name) return { chase: name };
    const [x, , z] = sight.me.position;
    const length = Math.max(Math.hypot(x, z), 1e-6);
    return { walk: [-x / length, -z / length] };
};

const acted = [];
let fellBackBy;
const think = async (seconds) => {
    const end = Date.now() + seconds * 1000;
    while (Date.now() < end) {
        const sensed = sense();
        if (!sensed) {
            down = true;
            return;
        }
        const action = decide(sensed.sight);
        const reply = call({ type: "act", action });
        // A chase after one that it doesn't see any more. It tries again.
        if (reply.type === "acted") acted.push(reply.tick);
        else if (reply.refusal?.code !== "badRequest") fail(`act: ${JSON.stringify(reply)}`);
        await wait(250);
    }
};

kepler(["open", "--role", "player", "play goblin-1 and catch the hero"]);
const driving = call({ type: "drive", game: "arena", character: "goblin-1" });
if (driving.deadline !== DEADLINE) fail(`drive: ${JSON.stringify(driving)}`);

await think(8);
if (acted.length === 0) fail("no decision reached the game");
// Silent for longer than the deadline, as a model that thinks long.
const last = acted.at(-1);
let sensed = sense();
while (sensed.tick < last + DEADLINE + 10) {
    await wait(200);
    sensed = sense();
}
if (sensed.sight.decision !== null || sensed.sight.until !== null) {
    fail(`no fallback after the deadline: ${JSON.stringify(sensed)}`);
}
fellBackBy = sensed.tick;
// The late decision counts from its own tick.
const late = call({ type: "act", action: "stand" });
if (late.type !== "acted" || late.tick <= last + DEADLINE) fail(`late: ${JSON.stringify(late)}`);
acted.push(late.tick);
writeFileSync("/shared/fell-back", "");
await think(5);
kepler(["close"]);
console.log(JSON.stringify({ acted: acted.length, last, fellBackBy, late: late.tick, down }));
