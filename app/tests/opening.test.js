import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.window = {};
globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.document = { documentElement: { dataset: {}, style: { setProperty() {} } }, getElementById: () => null };
const { begin, isSlow, outlines, shape } = await import("../src/opening.js");
const { prefs } = await import("../src/prefs.js");

const near = (a, b, most = 1e-3) => assert.ok(Math.abs(a - b) <= most, `${a} is not ${b}`);
const box = (x, y, z) => [-1, 1].flatMap((i) => [-1, 1].flatMap((j) => [-1, 1].flatMap((k) => [i * x, j * y, k * z])));

test("the numbers of the reader become the part as the 3D view has it", () => {
  const { hull, half } = shape(box(19660, 0, 26214).map((v, i) => (i % 3 === 1 ? 3277 * (i % 2 ? 1 : -1) : v)));
  assert.equal(hull.length, 24);
  [0.3, 0.05, 0.4].forEach((v, k) => near(half[k], v));
  assert.equal(shape([]), null);
  assert.equal(shape(box(20000, 20000, 0)), null); // a flat sheet cannot be built up
});

test("the outline from above follows a cone from its foot to its top", () => {
  const cone = Array.from({ length: 64 }, (_, i) => [0.3 * Math.cos((i * Math.PI) / 32), 0.3 * Math.sin((i * Math.PI) / 32), -0.2]).flat().concat([0, 0, 0.2]);
  const rings = outlines(cone, 0.2), wide = (ring) => Math.max(...ring.map(([x, y]) => Math.hypot(x, y)));
  near(wide(rings[0]), 0.3, 0.003);
  near(wide(rings[24]), 0.15, 0.003);
  near(wide(rings.at(-1)), 0, 0.003);
  assert.ok(rings.every((ring) => ring.every((p) => p.every(Number.isFinite))));
  for (const ring of outlines(box(0.3, 0.2, 0.1), 0.1)) near(Math.max(...ring.map(([x]) => x)), 0.3);
});

test("slow pictures end it, a single late one does not", () => {
  assert.equal(isSlow([0]), false);
  assert.equal(isSlow([0, 90, 180]), false); // too early to say
  assert.equal(isSlow([0, 90, 180, 270]), true);
  assert.equal(isSlow([0, 600]), true);
  assert.equal(isSlow([0, 150, 166, 182, 198, 214]), false);
});

test("switched off, a file opens as before", () => {
  prefs.opening = false;
  assert.equal(begin({}, null, 0), null);
  prefs.opening = true;
});
