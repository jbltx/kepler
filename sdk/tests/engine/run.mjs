// node run.mjs <play|time> <engine.wasm> <combat.wasm> <mischief.wasm> [other.wasm...]
// jsc -m run.mjs -- <the same>
import { finish, play, start, time } from "./play.mjs";

const isNode = typeof process !== "undefined";
const [what, ...paths] = isNode ? process.argv.slice(2) : arguments;
const fs = isNode && (await import("node:fs"));
const write = isNode ? console.log : print;
const read = (path) => (isNode ? fs.readFileSync(path) : readFile(path, "binary"));

const [engine, ...files] = paths.map(read);
const game = await start(engine, files);
if (what === "time") {
    const [formula, work] = time(game);
    write(`formula: ${formula.toFixed(2)} microseconds, work: ${work.toFixed(1)}`);
} else {
    // The text is UTF-8, and one of the shells has no decoder.
    const text = decodeURIComponent(escape(Array.from(play(game), (b) => String.fromCharCode(b)).join("")));
    write(text.trimEnd());
    finish(game);
}
