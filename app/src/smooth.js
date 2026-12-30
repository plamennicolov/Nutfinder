/* Rounds the shading of a mesh and finds its sharp edges, just as reader/src/render.rs does for the thumbnails. Runs beside
   the page, so that nothing stutters meanwhile. */

const SMOOTH = Math.cos((35 * Math.PI) / 180); // two faces that meet at a smaller angle are shaded as one round face

/* For each point the number of the first one at the same place */
function joined(points) {
  const count = points.length / 3, bits = 32 - Math.clz32(count * 2), mask = (1 << bits) - 1;
  const table = new Int32Array(mask + 1).fill(-1), first = new Uint32Array(count), raw = new Int32Array(new Float32Array(points).map((v) => v + 0).buffer);
  for (let i = 0; i < count; i++) {
    const a = raw[3 * i], b = raw[3 * i + 1], c = raw[3 * i + 2];
    let at = hash(Math.imul(a, 73856093) ^ Math.imul(b, 19349663) ^ Math.imul(c, 83492791)) & mask;
    for (;; at = (at + 1) & mask) {
      const known = table[at];
      if (known < 0) {
        table[at] = first[i] = i;
        break;
      }
      if (raw[3 * known] === a && raw[3 * known + 1] === b && raw[3 * known + 2] === c) {
        first[i] = known;
        break;
      }
    }
  }
  return first;
}

function hash(n) {
  n = Math.imul(n ^ (n >>> 16), 0x45d9f3b);
  n = Math.imul(n ^ (n >>> 16), 0x45d9f3b);
  return n ^ (n >>> 16);
}

/* `points`: three numbers each, `index`: three points for each triangle. Returns three corners for each triangle, their
   normals, and the sharp edges as pairs of points */
export function smooth({ points, index, outlines }) {
  const same = joined(points), corners = index.length, flat = new Float32Array(corners);
  for (let c = 0; c < corners; c += 3) {
    const [a, b, d] = [3 * index[c], 3 * index[c + 1], 3 * index[c + 2]];
    const ux = points[b] - points[a], uy = points[b + 1] - points[a + 1], uz = points[b + 2] - points[a + 2];
    const vx = points[d] - points[a], vy = points[d + 1] - points[a + 1], vz = points[d + 2] - points[a + 2];
    const x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx, length = Math.hypot(x, y, z) || 1;
    flat[c] = x / length; flat[c + 1] = y / length; flat[c + 2] = z / length;
  }
  const start = (c) => same[index[c]], next = (c) => (c % 3 === 2 ? c - 2 : c + 1);

  // The corners that begin an edge, by its two ends
  const bits = 32 - Math.clz32(corners * 2), mask = (1 << bits) - 1, table = new Int32Array(mask + 1).fill(-1);
  const second = new Int32Array(corners).fill(-1), times = new Uint32Array(corners), firsts = [];
  for (let c = 0; c < corners; c++) {
    const a = start(c), b = start(next(c)), low = Math.min(a, b), high = Math.max(a, b);
    let at = hash(Math.imul(low, 73856093) ^ Math.imul(high, 19349663)) & mask;
    for (;; at = (at + 1) & mask) {
      const known = table[at];
      if (known < 0) {
        table[at] = c;
        times[c] = 1;
        firsts.push(c);
        break;
      }
      const p = start(known), q = start(next(known));
      if (Math.min(p, q) === low && Math.max(p, q) === high) {
        times[known]++;
        if (second[known] < 0) second[known] = c;
        break;
      }
    }
  }

  // Corners that share a normal form a group
  const group = Uint32Array.from({ length: corners }, (_, i) => i);
  const root = (i) => {
    while (group[i] !== i) i = group[i] = group[group[i]];
    return i;
  };
  const join = (a, b) => {
    const p = root(a), q = root(b);
    group[Math.max(p, q)] = Math.min(p, q);
  };
  const sharp = [];
  for (const one of firsts) {
    const two = second[one], f = one - (one % 3), g = two - (two % 3);
    if (times[one] === 2 && flat[f] * flat[g] + flat[f + 1] * flat[g + 1] + flat[f + 2] * flat[g + 2] > SMOOTH) {
      const turned = start(one) === start(next(two));
      join(one, turned ? next(two) : two);
      join(next(one), turned ? two : next(two));
    } else if (outlines && times[one] <= 2 && start(one) !== start(next(one))) sharp.push(start(one), start(next(one)));
  }
  const total = new Float32Array(3 * corners);
  for (let c = 0; c < corners; c++) {
    const to = 3 * root(c), f = c - (c % 3);
    for (let k = 0; k < 3; k++) total[to + k] += flat[f + k];
  }
  for (let i = 0; i < total.length; i += 3) {
    const length = Math.hypot(total[i], total[i + 1], total[i + 2]) || 1;
    for (let k = 0; k < 3; k++) total[i + k] /= length;
  }
  const at = new Float32Array(3 * corners), normals = new Float32Array(3 * corners), edges = new Float32Array(3 * sharp.length);
  for (let c = 0; c < corners; c++) for (let k = 0, from = 3 * root(c); k < 3; k++) {
    at[3 * c + k] = points[3 * index[c] + k];
    normals[3 * c + k] = total[from + k];
  }
  sharp.forEach((p, i) => { for (let k = 0; k < 3; k++) edges[3 * i + k] = points[3 * p + k]; });
  return { at, normals, edges };
}

if (globalThis.WorkerGlobalScope && self instanceof WorkerGlobalScope) self.onmessage = ({ data: { id, meshes } }) => {
  const done = meshes.map(smooth);
  self.postMessage({ id, done }, done.flatMap((m) => [m.at.buffer, m.normals.buffer, m.edges.buffer]));
};
