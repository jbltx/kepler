// Checks one dropped replay off the page, see index.html. Playing every tick of a long replay
// takes a while, and the page goes on drawing meanwhile. This has its own instance of the player.
import load, { check } from "./kepler-player.js";

onmessage = async ({ data }) => {
    await load();
    postMessage(check(new Uint8Array(data)));
};
