import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.window = {};
globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.document = { documentElement: { dataset: {}, style: { setProperty() {} } }, getElementById: () => null };
const { ACCENTS, accentColors, contrast, isColor } = await import("../src/accent.js");
const { group, stem } = await import("../src/format.js");
const { middle } = await import("../src/geometry.js");
const { smooth } = await import("../src/smooth.js");
const { tree } = await import("../src/find.js");

test("text stays readable on any accent colour", () => {
  for (const color of [...Object.values(ACCENTS), "#ffffff", "#000000", "#ffd400", "#7f7f7f", "#00ffcc"]) {
    assert.ok(isColor(color));
    const made = accentColors(color);
    for (const mode of ["light", "dark"]) {
      const [fill, on, bar, onBar] = ["fill", "on", "bar", "on-bar"].map((name) => made[`--${name}-${mode}`]);
      assert.ok(contrast(fill, on) >= 3.5 && contrast(bar, onBar) >= 3.5, `${color} ${mode}`);
      assert.ok(contrast(made[`--text-${mode}`], mode === "light" ? "#ffffff" : "#262b33") >= 4.4, `${color} ${mode}`);
    }
  }
  assert.ok(!isColor("red; }") && !isColor("#fff"));
});

test("files are grouped by when they changed", () => {
  const now = new Date(2026, 11, 29, 16, 0), at = (...day) => new Date(...day).getTime() / 1000;
  assert.equal(group(at(2026, 11, 29, 0, 5), now), "Today");
  assert.equal(group(at(2026, 11, 28, 23, 55), now), "Yesterday");
  const later = [at(2026, 11, 24), at(2026, 10, 2), at(2025, 5, 1)].map((s) => group(s, now));
  assert.equal(new Set(later).size, 3);
  assert.match(later[2], /2025/);
});

test("a name without its ending", () => {
  assert.equal(stem({ name: "Bracket.v2.STEP", ext: "step" }), "Bracket.v2");
  assert.equal(stem({ name: "Scan 3", ext: "revo" }), "Scan 3");
});

test("the middle of a round part, wherever its origin is", () => {
  const gear = Array.from({ length: 15 }, (_, i) => [7 + 3 * Math.cos(i / 15 * 2 * Math.PI), -4 + 3 * Math.sin(i / 15 * 2 * Math.PI), i % 2]).flat();
  const [x, y, r] = middle(gear);
  for (const [is, should] of [[x, 7], [y, -4], [r, 3]]) assert.ok(Math.abs(is - should) < 1e-6);
});

test("round faces are smooth and corners stay sharp", () => {
  const n = 32, points = [], index = [];
  for (let i = 0; i < n; i++) for (const z of [0, 1]) points.push(Math.cos(i / n * 2 * Math.PI), Math.sin(i / n * 2 * Math.PI), z);
  points.push(0, 0, 1);
  for (let i = 0; i < n; i++) {
    const a = 2 * i, b = 2 * ((i + 1) % n);
    index.push(a, b, b + 1, a, b + 1, a + 1, 2 * n, a + 1, b + 1); // the side, and the top
  }
  const { at, normals, edges } = smooth({ points: new Float32Array(points), index: new Uint32Array(index), outlines: true });
  assert.equal(edges.length / 6, 2 * n); // the rim of the top, and the open end below
  for (let c = 0; c < index.length; c++) {
    const [x, y, z] = normals.subarray(3 * c), isTop = c % 9 > 5;
    assert.ok(Math.abs(Math.hypot(x, y, z) - 1) < 1e-5);
    assert.ok(isTop ? z > 0.999 : Math.abs(z) < 1e-5 && x * at[3 * c] + y * at[3 * c + 1] > 0.995);
  }
});

test("folders in sight, from the top down", () => {
  const folders = [{ path: "C:\\CAD", files: 5, top: true }, { path: "C:\\CAD\\A", files: 3 }, { path: "C:\\CAD\\A\\Deep", files: 1 }, { path: "C:\\CAD\\B", files: 2 }];
  const seen = (...open) => tree(folders, (path) => open.includes(path)).map((f) => `${f.depth} ${f.path.split("\\").at(-1)} ${f.more}`);
  assert.equal(seen().length, 1);
  assert.deepEqual(seen("C:\\CAD"), ["0 CAD true", "1 A true", "1 B false"]);
  assert.deepEqual(seen("C:\\CAD", "C:\\CAD\\A"), ["0 CAD true", "1 A true", "2 Deep false", "1 B false"]);
});
