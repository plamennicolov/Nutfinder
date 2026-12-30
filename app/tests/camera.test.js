import assert from "node:assert/strict";
import { test } from "node:test";
import { Rig, standing } from "../src/camera.js";
import { curved, isClosed, largest, roundFaces, section, smallest } from "../src/geometry.js";
import { BufferAttribute, BufferGeometry, Mesh, PerspectiveCamera, Plane, PlaneGeometry, Vector3 } from "../src/vendor/three.js";

const near = (a, b, e = 1e-6) => assert.ok(Math.abs(a - b) < e, `${a} is not ${b}`);
const rig = () => {
  const r = new Rig(new PerspectiveCamera(24, 1.5, 0.001, 100));
  r.jump({ turned: standing("front"), target: new Vector3(), distance: 3 });
  return r;
};
/* Where a point of the model appears: right, up, and towards the viewer */
const seen = (r, x, y, z) => new Vector3(x, y, z).sub(r.target).applyQuaternion(r.turned.clone().invert());
function run(r, seconds) {
  for (let t = 0; t <= seconds * 1000; t += 10) r.step(t);
}

test("standard views look the right way, with Z up", () => {
  for (const [name, back] of [["front", [0, -1, 0]], ["right", [1, 0, 0]], ["top", [0, 0, 1]]]) {
    const v = new Vector3(0, 0, 1).applyQuaternion(standing(name));
    v.toArray().forEach((c, i) => near(c, back[i]));
  }
  near(new Vector3(0, 1, 0).applyQuaternion(standing("front")).z, 1);
  near(new Vector3(0, 1, 0).applyQuaternion(standing("top")).y, 1);
});

test("a view change glides there and then stops", () => {
  const r = rig(), start = r.turned.clone();
  r.fly({ turned: standing("top"), target: new Vector3(0.1, 0, 0), distance: 2 });
  r.step(0);
  assert.equal(r.step(100), true);
  assert.ok(r.turned.angleTo(start) > 0.01 && r.turned.angleTo(standing("top")) > 0.1);
  assert.equal(r.step(2000), false);
  near(r.turned.angleTo(standing("top")), 0, 1e-5);
  near(r.distance, 2);
});

test("a model turns by itself, waits while it is held, and stops", () => {
  const r = rig(), turned = () => Math.atan2(r.axis(0, 0, 1).y, r.axis(0, 0, 1).x);
  let now = 0;
  const pass = (seconds) => { const before = turned(); for (let i = 0; i < seconds * 100; i++) r.step(now += 10); return Math.abs(Math.atan2(Math.sin(turned() - before), Math.cos(turned() - before))); };
  r.spin = 2 * Math.PI / 20;
  pass(2); // until it is at its full speed
  near(pass(1), 2 * Math.PI / 20, 1e-3);
  near(r.axis(0, 1, 0).z, 1); // upright
  r.held = true;
  near(pass(1), 0);
  assert.equal(r.step(now += 10), false);
  r.held = false;
  assert.ok(pass(1) > 0.1);
  r.spin = 0;
  pass(2);
  assert.equal(r.step(now += 10), false);
});

test("on the turntable a model stays upright", () => {
  const r = rig(), isUpright = () => { near(r.axis(1, 0, 0).z, 0, 1e-6); assert.ok(r.axis(0, 1, 0).z > -1e-6); };
  const free = rig();
  r.level = true;
  for (const one of [r, free]) one.turn(40, 60);
  near(r.turned.angleTo(free.turned), 0, 1e-6); // a drag turns it as fast and the same way as the free orbit
  for (const [dx, dy] of [[30, 900], [50, 0], [-80, -2000], [20, 300]]) { r.turn(dx, dy); isUpright(); }
  r.turn(0, 5000);
  near(r.axis(0, 0, 1).z, 1); // straight from above, and no further
  r.push([0, 0, 0, 0.4, 0.9, 0.5]);
  run(r, 1);
  isUpright();
  r.push([0, 0, 0, 0, 0, 0]);
  r.jump({ ...r.levelled, turned: standing("front") });
  r.fly({ turned: standing("back"), target: new Vector3(), distance: 3 }, 500);
  for (let t = 0; t <= 600; t += 20) { r.step(t); isUpright(); }
  near(r.turned.angleTo(standing("back")), 0, 1e-3);
});

test("a leaning model straightens up for the turntable", () => {
  for (const [dx, dy, lean] of [[70, 30, 0.6], [10, 260, 0], [200, -330, 2]]) {
    const r = rig();
    r.turn(dx, dy);
    r.around(r.turned.clone().setFromAxisAngle(r.axis(0, 0, 1), lean), r.target.clone());
    const to = r.levelled, back = r.axis(0, 0, 1);
    r.jump(to);
    near(r.axis(1, 0, 0).z, 0);
    assert.ok(r.axis(0, 1, 0).z > -1e-6);
    near(r.axis(0, 0, 1).distanceTo(back), 0, 1e-5); // seen from the same side
  }
});

test("a long part stays in sight all the way round", () => {
  const r = rig(), points = [];
  for (const x of [-0.1, 0.8]) for (const y of [-0.05, 0.05]) for (const z of [-0.05, 0.05]) points.push(x, y, z);
  r.middle.set(0.35, 0, 0);
  r.jump(r.fit(standing("iso"), r.swept(points)));
  r.spin = 2 * Math.PI / 5;
  for (let now = 0; now < 7000; now += 20) {
    r.step(now);
    for (let i = 0; i < points.length; i += 3) {
      const p = seen(r, ...points.slice(i, i + 3)), high = (r.distance - p.z) * r.slope;
      assert.ok(Math.abs(p.y) < high && Math.abs(p.x) < high * 1.5);
    }
  }
});

test("the point under the pointer stays there while zooming", () => {
  const r = rig(), k = r.distance * r.slope, point = r.target.clone().add(r.axis(0.5 * 1.5 * k, 0.25 * k, 0));
  r.zoom(0.5, 0.5, 0.25);
  const p = seen(r, ...point.toArray());
  near(p.x / (r.distance * r.slope * 1.5), 0.5);
  near(p.y / (r.distance * r.slope), 0.25);
});

test("the 3D mouse moves the model the way the cap is pushed", () => {
  const push = (axes) => { const r = rig(); r.push(axes); run(r, 0.3); return r; };
  assert.ok(seen(push([1, 0, 0, 0, 0, 0]), 0, 0, 0).x > 0.01, "right");
  assert.ok(seen(push([0, 0, -1, 0, 0, 0]), 0, 0, 0).y > 0.01, "up");
  assert.ok(push([0, 1, 0, 0, 0, 0]).distance < 2.9, "nearer");
  assert.ok(seen(push([0, 0, 0, 1, 0, 0]), 0, 0, 0.5).z > 0.01, "tilting towards the user brings the top nearer");
  assert.ok(seen(push([0, 0, 0, 0, 0, 1]), 0.5, 0, 0).z > 0.01, "turning clockwise, seen from above, brings the right side nearer");
  const r = push([0, 0, 0, 0.5, 0.5, 0.5]);
  near(seen(r, 0, 0, 0).length(), 0, 1e-5); // turns around the middle of the model
  r.push([0, 0, 0, 0, 0, 0]);
  assert.equal(r.step(1e6), false);
});

test("in the orthographic view, depth does not matter", () => {
  const r = rig();
  r.parallel = true;
  const flat = r.fit(standing("front"), [-0.4, 0, 0, 0.4, 0, 0, 0, 0, 0.1]), deep = r.fit(standing("front"), [-0.4, -0.4, 0, 0.4, 0.4, 0, 0, 0, 0.1]);
  near(flat.distance, deep.distance);
});

test("fitting shows every point", () => {
  const r = rig(), points = [];
  for (const x of [-0.4, 0.4]) for (const y of [-0.1, 0.1]) for (const z of [-0.05, 0.2]) points.push(x, y, z);
  r.jump(r.fit(standing("iso"), points));
  let most = 0;
  for (let i = 0; i < points.length; i += 3) {
    const p = seen(r, points[i], points[i + 1], points[i + 2]), depth = (r.distance - p.z) * r.slope;
    most = Math.max(most, Math.abs(p.x / depth / 1.5), Math.abs(p.y / depth));
  }
  near(most, 0.9, 0.01);
  const free = r.fit(standing("iso"), points, 0.2);
  r.jump(free);
  for (let i = 0; i < points.length; i += 3) {
    const p = seen(r, points[i], points[i + 1], points[i + 2]);
    assert.ok(p.y / ((r.distance - p.z) * r.slope) > -0.6 - 0.05, "above the buttons, which take the lowest fifth");
  }
});

test("fitting a selection of the points finds the corners it misses", () => {
  const all = [];
  for (let i = 0; i < 400; i++) all.push(0.2 * Math.cos(i), 0.2 * Math.sin(i), 0.1 * Math.sin(i * 7));
  all.push(0.45, 0.02, 0.1, -0.1, 0.3, -0.2, 0, 0, 0.4);
  const outermost = (measure, seen) => {
    const best = [...seen], found = [], side = [0, 0];
    for (let i = 0; i < all.length; i += 3) {
      measure(all[i], all[i + 1], all[i + 2], side);
      [side[0], -side[0], side[1], -side[1]].forEach((v, k) => { if (v > best[k]) { best[k] = v; found[k] = all.slice(i, i + 3); } });
    }
    return found.filter(Boolean).flat();
  };
  for (const covered of [0, 0.15]) {
    const r = rig(), exact = r.fit(standing("iso"), all, covered), view = r.fitAll(standing("iso"), all.slice(0, 300), outermost, covered);
    near(view.distance, exact.distance, 0.01);
    near(view.target.distanceTo(exact.target), 0, 0.002);
  }
});

/* A cylinder of n sides along z, from 0 to 1. The side shares its points; the ends have their own. */
function cylinder(n, ends) {
  const p = [], index = [];
  for (const z of [0, 1]) for (let i = 0; i < n; i++) p.push(Math.cos((2 * Math.PI * i) / n), Math.sin((2 * Math.PI * i) / n), z);
  for (let i = 0; i < n; i++) { const j = (i + 1) % n; index.push(i, j, n + j, i, n + j, n + i); }
  if (ends) for (const [z, flip] of [[0, true], [1, false]]) {
    const first = p.length / 3;
    p.push(...p.slice(z * 3 * n, (z + 1) * 3 * n));
    for (let i = 1; i < n - 1; i++) index.push(first, first + (flip ? i + 1 : i), first + (flip ? i : i + 1));
  }
  return new BufferGeometry().setAttribute("position", new BufferAttribute(new Float32Array(p), 3)).setIndex(index);
}

test("only a closed surface counts as solid", () => {
  assert.equal(isClosed(cylinder(24, true)), true);
  assert.equal(isClosed(cylinder(24, false)), false);
  assert.equal(isClosed(new PlaneGeometry(2, 2)), false);
});

test("section of a cylinder", () => {
  const mesh = new Mesh(cylinder(24, true));
  mesh.updateMatrixWorld(true);
  const cut = section([mesh], new Plane(new Vector3(0, 0, -1), 0.5));
  assert.equal(cut.length, 24 * 2 * 2 * 3); // every side is two triangles, each crossed once
  for (let i = 0; i < cut.length; i += 3) near(cut[i + 2], 0.5);
});

test("the contour of a round part never disappears and never hops", () => {
  // Like a STEP cylinder: two half faces, each with its own points where they meet, and a flat face that has no contour
  const n = 12, p = [], normal = [], index = [];
  for (const half of [0, 1]) {
    const first = p.length / 3;
    for (const z of [0, 1]) for (let i = 0; i <= n; i++) {
      const angle = Math.PI * (half + i / n);
      p.push(Math.cos(angle), Math.sin(angle), z);
      normal.push(Math.cos(angle), Math.sin(angle), 0);
    }
    for (let i = first; i < first + n; i++) index.push(i, i + 1, i + n + 2, i, i + n + 2, i + n + 1);
  }
  const flat = p.length / 3;
  p.push(0, 0, 1, 1, 0, 1, 0, 1, 1);
  normal.push(0, 0, 1, 0, 0, 1, 0, 0, 1);
  index.push(flat, flat + 1, flat + 2);
  const list = (a) => new BufferAttribute(new Float32Array(a), 3);
  const found = curved(new BufferGeometry().setAttribute("position", list(p)).setAttribute("normal", list(normal)).setIndex(index));
  assert.equal(found.p0.length / 3, 4 * n);
  for (let degree = 0.3; degree < 360; degree += 0.7) { // the same steps as in the shader, looking from far away
    const x = Math.cos((degree * Math.PI) / 180), y = Math.sin((degree * Math.PI) / 180), height = [0, 0];
    for (let t = 0; t < found.p0.length; t += 3) {
      const at = [0, 1, 2].map((k) => [...found[`p${k}`].slice(t, t + 3)]), facing = [0, 1, 2].map((k) => x * found[`n${k}`][t] + y * found[`n${k}`][t + 1]);
      const ends = [];
      for (const [i, j] of [[0, 1], [1, 2], [2, 0]]) if (facing[i] >= 0 !== facing[j] >= 0) {
        const k = facing[i] / (facing[i] - facing[j]);
        ends.push(at[i].map((v, c) => v + (at[j][c] - v) * k));
      }
      if (!ends.length) continue;
      const side = -y * ends[0][0] + x * ends[0][1];
      height[side > 0 ? 0 : 1] += Math.abs(ends[0][2] - ends[1][2]);
      for (const e of ends) assert.ok(Math.abs(x * e[0] + y * e[1]) < 0.002, "exactly where the surface turns away");
    }
    for (const h of height) near(h, 1, 1e-5);
  }
});

test("without normals or round faces there is no contour", () => {
  const plane = new PlaneGeometry(2, 2);
  assert.equal(curved(plane), null);
  plane.deleteAttribute("normal");
  assert.equal(curved(plane), null);
});

test("in a model of any size, the wide round faces keep their contour", () => {
  const p = [], normal = [], index = [];
  const halfPipe = (r, x, n) => {
    const first = p.length / 3;
    for (const z of [0, 5]) for (let i = 0; i <= n; i++) {
      const a = (Math.PI * i) / n;
      p.push(x + r * Math.cos(a), r * Math.sin(a), z);
      normal.push(Math.cos(a), Math.sin(a), 0);
    }
    for (let i = first; i < first + n; i++) index.push(i, i + 1, i + n + 2, i, i + n + 2, i + n + 1);
  };
  halfPipe(0.01, 0, 40); // thin but as long as the others, so its length must not count
  halfPipe(1, 5, 8);
  halfPipe(0.1, 9, 20);
  const list = (a) => new BufferAttribute(new Float32Array(a), 3);
  const pipes = new BufferGeometry().setAttribute("position", list(p)).setAttribute("normal", list(normal)).setIndex(index);
  const faces = roundFaces(pipes);
  assert.deepEqual(faces.ends, [16, 56, 136]);
  assert.deepEqual([3, 1.9, 0.15, 0].map((size) => largest(faces, size)), [0, 16, 56, 136]);
  assert.equal(smallest([[faces, 1]], 136), 0);
  assert.equal(largest(faces, smallest([[faces, 1]], 100)), 56);
  // Of the same shape at two scales there is room for the widest face of both and the next one of the larger
  const least = smallest([[faces, 1], [faces, 0.5]], 80);
  assert.deepEqual([largest(faces, least), largest(faces, least / 0.5)], [56, 16]);
  const wide = curved(pipes, faces, 16);
  assert.ok(wide.p0.length === 48 && wide.p0.every((v, i) => i % 3 || v > 3.9));
});
