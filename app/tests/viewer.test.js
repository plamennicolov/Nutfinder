import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.window = {};
globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.document = { documentElement: { dataset: {}, style: { setProperty() {} } }, getElementById: () => null };
const { BufferAttribute, BufferGeometry, Group, Mesh, MeshStandardMaterial } = await import("../src/vendor/three.js");
const { prefs } = await import("../src/prefs.js");
const { roomFor, STYLES, Viewer3D } = await import("../src/viewer3d.js");

/* A triangle. With normals that differ from corner to corner it counts as part of a round face */
function triangle(normals) {
  const geometry = new BufferGeometry();
  geometry.setAttribute("position", new BufferAttribute(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]), 3));
  if (normals) geometry.setAttribute("normal", new BufferAttribute(new Float32Array(normals), 3));
  return new Mesh(geometry, new MeshStandardMaterial());
}

/* What style() needs, without a graphics card */
function viewer(...meshes) {
  const model = new Group().add(...meshes);
  model.updateMatrixWorld(true);
  return Object.assign(Object.create(Viewer3D.prototype), { model, meshes, edges: null, drawn: {}, triangles: meshes.length, slice(axis, at) { Object.assign(this, { cutAxis: axis, cutAt: at }); } });
}

test("every style works for meshes without normals, as in STL files, and on the way back to the thumbnail", () => {
  const round = [0, 0, 1, 1, 0, 0, 0, 1, 0], flat = [0, 0, 1, 0, 0, 1, 0, 0, 1];
  for (const [meshes, contours] of [[[null], 0], [[flat], 0], [[round, null, flat], 1]]) {
    const v = viewer(...meshes.map(triangle));
    for (const small of [false, true]) for (const name of Object.keys(STYLES)) v.style(name, small);
    assert.equal(v.drawn.contours.length, contours);
  }
});

test("only a shaded model with edges has a light outline, and only on the dark background", () => {
  const v = viewer(triangle()), before = prefs.theme;
  const rims = (small) => Object.keys(STYLES).filter((name) => {
    v.style(name, small);
    return v.hasRim;
  });
  prefs.theme = "dark";
  assert.deepEqual(rims(false), ["edges", "hidden"]);
  prefs.rim = false; // switched off in the settings
  assert.deepEqual(rims(false), []);
  prefs.rim = true;
  assert.deepEqual(rims(true), []); // it closes onto its thumbnail, which has none
  v.dim = true; // its lines are light already
  assert.deepEqual(rims(false), []);
  v.dim = false;
  prefs.theme = "light";
  assert.deepEqual(rims(false), []);
  prefs.theme = before;
});

test("while a model is built up, a chosen section cut waits, and then it is there", () => {
  const v = Object.assign(viewer(triangle()), { cutAxis: "x", cutAt: 0.3, pace: { reset() {} }, place() {}, draw() {} });
  const cut = () => [v.cutAxis, v.cutAt];
  v.build(0);
  v.build(0.5);
  assert.deepEqual(cut(), ["z", 0.5]);
  v.style("solid");
  assert.equal(v.shadows, 0);
  assert.deepEqual(cut(), ["z", 0.5]);
  v.build(null);
  assert.deepEqual(cut(), ["x", 0.3]);
  assert.ok(v.shadows > 0);
  v.build(0);
  v.cut("y", 0.7); // someone is quick with the buttons
  assert.deepEqual(cut(), ["z", 0]);
  v.build(null);
  assert.deepEqual(cut(), ["y", 0.7]);
  v.build(null); // nothing is being built
  assert.deepEqual(cut(), ["y", 0.7]);
});

test("the more detail the light outline has, the smaller an opening may be", () => {
  const all = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100].map(roomFor);
  for (let i = 1; i < all.length; i++) assert.ok(all[i] < all[i - 1]);
  assert.equal(roomFor(50), 0.035);
  assert.equal(roomFor(100), 0); // every opening
});
