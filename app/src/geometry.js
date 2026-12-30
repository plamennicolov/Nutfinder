/* Shapes derived from a triangle mesh: section outlines, silhouettes, and whether it encloses a volume. */
import { Matrix4, Plane, Vector3 } from "./vendor/three.js";

const corners = (geometry) => geometry.index?.array ?? null;
const triangles = (geometry) => (geometry.index?.count ?? geometry.attributes.position.count) / 3;

/* A closed surface has an inside, so its cut can be filled. For one, the integral of x_i over the area pointing to j is
   the volume if i = j and zero otherwise. Checking that ignores the hair-thin gaps that conversion can leave. */
export function isClosed(geometry) {
  const p = geometry.attributes.position, index = corners(geometry), n = triangles(geometry);
  geometry.computeBoundingSphere();
  const { center, radius } = geometry.boundingSphere, sum = [0, 0, 0], m = Array(9).fill(0);
  let area = 0;
  for (let t = 0; t < n; t++) {
    const [a, b, c] = [0, 1, 2].map((k) => (index ? index[3 * t + k] : 3 * t + k));
    const ax = p.getX(a) - center.x, ay = p.getY(a) - center.y, az = p.getZ(a) - center.z;
    const bx = p.getX(b) - center.x, by = p.getY(b) - center.y, bz = p.getZ(b) - center.z;
    const cx = p.getX(c) - center.x, cy = p.getY(c) - center.y, cz = p.getZ(c) - center.z;
    const ux = bx - ax, uy = by - ay, uz = bz - az, vx = cx - ax, vy = cy - ay, vz = cz - az;
    const facing = [(uy * vz - uz * vy) / 2, (uz * vx - ux * vz) / 2, (ux * vy - uy * vx) / 2];
    const middle = [(ax + bx + cx) / 3, (ay + by + cy) / 3, (az + bz + cz) / 3];
    area += Math.hypot(...facing);
    for (let i = 0; i < 3; i++) {
      sum[i] += facing[i];
      for (let j = 0; j < 3; j++) m[3 * i + j] += middle[i] * facing[j];
    }
  }
  const volume = (m[0] + m[4] + m[8]) / 3;
  const wrong = Math.max(...m.map((v, i) => Math.abs(v - (i % 4 ? 0 : volume))));
  return area > 0 && Math.hypot(...sum) < 0.002 * area && wrong < 0.002 * area * radius && Math.abs(volume) > 1e-7 * area * radius;
}

/* The lines where a plane in world space cuts the meshes, as pairs of points in world space */
export function section(meshes, plane) {
  const out = [], local = new Plane(), inverse = new Matrix4(), v = new Vector3();
  for (const mesh of meshes) {
    local.copy(plane).applyMatrix4(inverse.copy(mesh.matrixWorld).invert());
    const p = mesh.geometry.attributes.position, index = corners(mesh.geometry), n = triangles(mesh.geometry);
    const side = new Float32Array(p.count), { x, y, z } = local.normal;
    for (let i = 0; i < p.count; i++) side[i] = x * p.getX(i) + y * p.getY(i) + z * p.getZ(i) + local.constant;
    for (let t = 0; t < n; t++) {
      const a = index ? index[3 * t] : 3 * t, b = index ? index[3 * t + 1] : 3 * t + 1, c = index ? index[3 * t + 2] : 3 * t + 2;
      const inA = side[a] >= 0, inB = side[b] >= 0, inC = side[c] >= 0;
      if (inA === inB && inB === inC) continue;
      for (const [i, j, crosses] of [[a, b, inA !== inB], [b, c, inB !== inC], [c, a, inC !== inA]]) {
        if (!crosses) continue;
        const k = side[i] / (side[i] - side[j]);
        v.set(p.getX(i) + (p.getX(j) - p.getX(i)) * k, p.getY(i) + (p.getY(j) - p.getY(i)) * k, p.getZ(i) + (p.getZ(j) - p.getZ(i)) * k);
        v.applyMatrix4(mesh.matrixWorld);
        out.push(v.x, v.y, v.z);
      }
    }
  }
  return new Float32Array(out);
}

/* The curved faces of a mesh, the widest first: `triangles` in that order, and for each face its `sizes` and where its
   triangles end. The faces of an exact model share no points, which tells them apart. Without an index everything is
   one face. Returns null if there are none. */
export function roundFaces(geometry) {
  const p = geometry.attributes.position, m = geometry.attributes.normal, index = corners(geometry), n = triangles(geometry);
  if (!m) return null;
  const same = (a, b) => m.getX(a) * m.getX(b) + m.getY(a) * m.getY(b) + m.getZ(a) * m.getZ(b) > 1 - 1e-9;
  const kept = new Uint32Array(n);
  let count = 0;
  for (let t = 0; t < n; t++) {
    const a = index ? index[3 * t] : 3 * t, b = index ? index[3 * t + 1] : 3 * t + 1, c = index ? index[3 * t + 2] : 3 * t + 2;
    if (!same(a, b) || !same(a, c)) kept[count++] = t;
  }
  if (!count) return null;
  if (!index) {
    geometry.computeBoundingSphere();
    return { triangles: kept.slice(0, count), sizes: [2 * geometry.boundingSphere.radius], ends: [count] };
  }
  // Points of one triangle belong together, and so do those of all triangles that it touches
  const parent = Uint32Array.from({ length: p.count }, (_, i) => i);
  const root = (i) => {
    while (parent[i] !== i) i = parent[i] = parent[parent[i]];
    return i;
  };
  for (let i = 0; i < count; i++) {
    const t = 3 * kept[i], a = root(index[t]);
    parent[root(index[t + 1])] = a;
    parent[root(index[t + 2])] = a;
  }
  const faces = new Map(), faceOf = new Array(count);
  for (let i = 0; i < count; i++) {
    const first = root(index[3 * kept[i]]);
    let face = faces.get(first);
    if (!face) faces.set(first, face = { count: 0, box: [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity] });
    face.count++;
    faceOf[i] = face;
    for (let k = 0; k < 3; k++) {
      const v = index[3 * kept[i] + k], x = p.getX(v), y = p.getY(v), z = p.getZ(v), { box } = face;
      if (x < box[0]) box[0] = x;
      if (y < box[1]) box[1] = y;
      if (z < box[2]) box[2] = z;
      if (x > box[3]) box[3] = x;
      if (y > box[4]) box[4] = y;
      if (z > box[5]) box[5] = z;
    }
  }
  const all = [...faces.values()], ordered = new Uint32Array(count), ends = [];
  // Not the length: the contour of a long thin rounding lies next to its edges and says nothing new
  for (const face of all) face.size = [0, 1, 2].map((k) => face.box[k + 3] - face.box[k]).sort((a, b) => a - b)[1];
  all.sort((a, b) => b.size - a.size);
  let end = 0;
  for (const face of all) {
    face.next = end;
    ends.push(end += face.count);
  }
  for (let i = 0; i < count; i++) ordered[faceOf[i].next++] = kept[i];
  return { triangles: ordered, sizes: all.map((f) => f.size), ends };
}

/* How many triangles belong to the faces of at least this size */
export function largest({ sizes, ends }, size) {
  let low = 0, high = sizes.length;
  while (low < high) {
    const half = (low + high) >> 1;
    if (sizes[half] >= size) low = half + 1;
    else high = half;
  }
  return low ? ends[low - 1] : 0;
}

/* The size of the smallest faces for which there is room, if all models together may have `most` triangles.
   `all`: pairs of round faces and the scale at which they are drawn */
export function smallest(all, most) {
  const list = all.flatMap(([{ sizes, ends }, scale]) => sizes.map((size, i) => [size * scale, ends[i] - (ends[i - 1] ?? 0)]));
  list.sort((a, b) => b[0] - a[0]);
  let total = 0;
  for (const [i, [, count]] of list.entries()) if ((total += count) > most) return i ? list[i - 1][0] : Infinity;
  return 0;
}

/* The triangles of curved faces, for drawing the outer contour of, say, a cylinder. The exact normals of the surface say
   where it turns away from the viewer. That line crosses the triangles, so it glides when the model turns, where a line
   along the edges of the triangles would hop. Each triangle knows all it needs: nothing gets lost where faces meet.
   `count`: only so many triangles, of the largest faces. Returns null if there are none. */
export function curved(geometry, faces = roundFaces(geometry), count = faces?.triangles.length) {
  if (!count) return null;
  const p = geometry.attributes.position, m = geometry.attributes.normal, index = corners(geometry), out = {};
  for (const [name, from, k] of [["p0", p, 0], ["p1", p, 1], ["p2", p, 2], ["n0", m, 0], ["n1", m, 1], ["n2", m, 2]]) {
    const list = out[name] = new Float32Array(count * 3);
    for (let i = 0; i < count; i++) {
      const t = 3 * faces.triangles[i] + k, v = index ? index[t] : t;
      list[3 * i] = from.getX(v); list[3 * i + 1] = from.getY(v); list[3 * i + 2] = from.getZ(v);
    }
  }
  return out;
}

/* The middle and radius of the smallest circle around a shape seen from above; `xyz` holds three numbers for each point. For anything round, a gear with an odd number of teeth
   too, that is its axis. Starts with a few points and adds the farthest one until none lies outside. */
export function middle(xyz) {
  const around = (some) => { // the smallest circle around a few points
    let best = null;
    const holds = (c) => some.every(([x, y]) => Math.hypot(x - c[0], y - c[1]) <= c[2] * (1 + 1e-7) + 1e-12);
    const keep = (c) => { if ((!best || c[2] < best[2]) && holds(c)) best = c; };
    some.forEach(([ax, ay], i) => some.slice(i + 1).forEach(([bx, by], j) => {
      keep([(ax + bx) / 2, (ay + by) / 2, Math.hypot(ax - bx, ay - by) / 2]);
      for (const [cx, cy] of some.slice(i + j + 2)) {
        const ux = bx - ax, uy = by - ay, vx = cx - ax, vy = cy - ay, d = 2 * (ux * vy - uy * vx);
        if (Math.abs(d) < 1e-12) continue;
        const u = ux * ux + uy * uy, v = vx * vx + vy * vy, x = (vy * u - uy * v) / d, y = (ux * v - vx * u) / d;
        keep([ax + x, ay + y, Math.hypot(x, y)]);
      }
    }));
    return best;
  };
  const farthest = ([x, y]) => {
    let most = -1, at = 0;
    for (let i = 0; i < xyz.length; i += 3) {
      const d = (xyz[i] - x) ** 2 + (xyz[i + 1] - y) ** 2;
      if (d > most) { most = d; at = i; }
    }
    return [xyz[at], xyz[at + 1], Math.sqrt(most)];
  };
  let some = [[xyz[0], xyz[1]]], circle = [xyz[0], xyz[1], 0];
  for (let round = 0; round < 40; round++) {
    const [x, y, far] = farthest(circle);
    if (far <= circle[2] * (1 + 1e-6) + 1e-9) break;
    some.push([x, y]);
    circle = around(some) ?? circle;
    // Only those on the rim still matter
    some = some.filter(([a, b]) => Math.hypot(a - circle[0], b - circle[1]) > circle[2] * (1 - 1e-6));
  }
  return circle;
}
