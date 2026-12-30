import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.window = {};
const { Pace } = await import("../src/occlusion.js");

/* Draws every 16 ms as long as `pace` asks for it. Returns the time at which it stops */
function settle(pace, now, goal, place) {
  for (let i = 0; i < 100; i++) {
    const wait = pace.step(now, goal, place);
    if (wait === null) return now;
    now += Math.max(16, wait);
  }
  assert.fail("it never comes to rest");
}

test("the shadows fade in and out, and then nothing is drawn any more", () => {
  const pace = new Pace();
  assert.equal(pace.step(0, 1, "a"), 0);
  assert.ok(pace.strength < 0.1);
  assert.ok(settle(pace, 16, 1, "a") < 400);
  assert.equal(pace.strength, 1);
  assert.equal(pace.step(5000, 1, "b"), null); // they stay while the model turns
  assert.equal(pace.strength, 1);
  settle(pace, 6000, 0, "b");
  assert.equal(pace.strength, 0);
  pace.step(9000, 0.5, "b", true); // for someone who wants no movement
  assert.equal(pace.strength, 0.5);
});

test("a slow computer draws them only once the model is at rest", () => {
  const pace = new Pace();
  settle(pace, 0, 1, "a");
  for (const waited of [90, 90, 90, 90, 5, 90, 90, 90, 90]) pace.measure(waited);
  assert.equal(pace.isSlow, false); // now and then is not slow
  pace.measure(90);
  assert.equal(pace.isSlow, true);
  for (const [now, place] of [[1000, "b"], [1100, "c"], [1200, "d"]]) {
    assert.ok(pace.step(now, 1, place) > 0);
    assert.equal(pace.strength, 0);
  }
  settle(pace, 1400, 1, "d");
  assert.equal(pace.strength, 1);
  pace.reset(); // the next model may be a small one
  assert.equal(pace.isSlow, false);
});
