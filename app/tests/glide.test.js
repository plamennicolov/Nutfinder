import assert from "node:assert/strict";
import { test } from "node:test";
import { capSpeed, gain } from "../src/glide.js";

test("the 3D mouse scrolls by pushing, by tilting and down, and not at rest", () => {
  const raw = (v) => v / 350;
  assert.equal(capSpeed([0, 0, 0, 0, 0, 0]), 0);
  assert.equal(Math.abs(capSpeed([raw(40), raw(1), 0, 0, raw(40), 0])), 0); // sideways and turned
  for (const axis of [1, 2, 3]) {
    const move = [0, 0, 0, 0, 0, 0];
    move[axis] = raw(20);
    assert.ok(capSpeed(move) > 500 && capSpeed(move) < 1200);
    move[axis] = raw(-20);
    assert.ok(capSpeed(move) < -500);
  }
  assert.ok(capSpeed([0, raw(3), 0, 0]) < 40);
  assert.equal(capSpeed([0, 1.5, 0, 0]), 9000);
});

test("a slow wheel moves less, a fast one as far as whole notches", () => {
  assert.ok(gain(18) > 0.3 && gain(18) < 0.4);
  assert.equal(gain(400), 1);
});
