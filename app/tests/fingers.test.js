import assert from "node:assert/strict";
import { test } from "node:test";
import { isDrag, pair, touch } from "../src/fingers.js";

const notch = { deltaX: 0, deltaY: 100, wheelDeltaY: -120 }, fine = { deltaX: 0, deltaY: 7, wheelDeltaY: -7 };

test("a wheel is a mouse, unless fingers are on the touchpad", () => {
  assert.equal(isDrag(notch, 1000), false);
  assert.equal(isDrag(fine, 1010), false); // a fine mouse wheel
  touch(2000);
  assert.equal(isDrag(notch, 2010), false); // a hand rests on the touchpad
  assert.equal(isDrag({ ...fine, isTrusted: false }, 2010), false); // from glide.js
  assert.equal(isDrag({ ...fine, ctrlKey: true }, 2010), false); // spreading the fingers
  assert.equal(isDrag(fine, 2020), true);
  for (let t = 2100; t < 3000; t += 100) assert.equal(isDrag(fine, t), true); // rolls on without the fingers
  assert.equal(isDrag(fine, 3300), false);
  assert.equal(isDrag({ deltaX: 3, deltaY: 7, wheelDeltaY: -7 }, 4000), true); // no wheel does this
});

test("two fingers move and zoom, and the last one to leave does nothing", () => {
  const listeners = {}, seen = [];
  let begun = 0;
  const element = { setPointerCapture() {}, addEventListener: (kind, f) => { listeners[kind] = f; } };
  const fingers = pair(element, { begin: () => begun++, change: (...all) => seen.push(all) });
  const send = (kind, pointerId, clientX, clientY = 0, pointerType = "touch") => listeners[kind]({ pointerId, clientX, clientY, pointerType, isPrimary: pointerId === 1 });
  send("pointerdown", 9, 0, 0, "mouse");
  send("pointerdown", 1, 0);
  send("pointermove", 1, 100);
  assert.deepEqual([begun, fingers.busy, seen.length], [0, false, 0]);
  send("pointerdown", 2, 200);
  assert.deepEqual([begun, fingers.busy], [1, true]);
  send("pointermove", 2, 300);
  assert.deepEqual(seen, [[50, 0, 0.5, 200, 0]]);
  send("pointerup", 2, 300);
  send("pointermove", 1, 150);
  assert.deepEqual([seen.length, fingers.busy], [1, true]);
  send("pointerup", 1, 150);
  assert.equal(fingers.busy, false);
  send("pointerdown", 1, 0); // one that never left, because its view was closed
  send("pointerdown", 1, 0);
  assert.equal(fingers.busy, false);
});
