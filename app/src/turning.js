/* A part turns under the pointer, in the list. The drawing comes in exactly over the thumbnail and looks just like it: the
   same view, light, colours and lines as in reader/src/render.rs. It turns only while the thumbnail is out of sight, and
   turns back before the thumbnail returns, so nothing ever jumps. */
import {
  Box3, BufferAttribute, BufferGeometry, Color, DoubleSide, GLTFLoader, GreaterDepth, Group, InstancedBufferAttribute, InstancedBufferGeometry, Mesh, NotEqualStencilFunc,
  PerspectiveCamera, ReplaceStencilOp, Scene, ShaderMaterial, Vector3, WebGLRenderer,
} from "./vendor/three.js";
import { quickUrl } from "./api.js";
import { Rig, standing } from "./camera.js";
import { curved } from "./geometry.js";
import { prefs } from "./prefs.js";
import { axisOf, dispose, outermost, sample } from "./viewer3d.js";

const REST = 280; // ms that the pointer stays on a tile before its part turns
const EARLY = 120; // ms until its 3D copy is fetched
const FADE = 120; // ms
const SPEED = 0.9; // radians a second
const KEPT = 12; // parts kept ready
const MOST = 400_000; // triangles
const FINER = 2; // drawn at twice the size, like the thumbnails
const PICTURE = 768, LINE_WIDTH = 1.2, WIRE_WIDTH = 3.4, PALE = 87 / 255; // of the thumbnails, in pixels
const DEFAULT_COLOR = [153, 168, 186], LINE_COLOR = [41, 48, 61];
const calm = matchMedia("(prefers-reduced-motion: reduce)");

const LAMPS = [ // from the right, from above and from the viewer; then the colour
  [[0, 0, 1], [0.3166, 0.3166, 0.3166]], [[0.1116, 0.766, 0.633], [0.95, 0.9237, 0.8571]], [[-0.0449, -0.9659, 0.2549], [0.2876, 0.2955, 0.3167]],
  [[0.9397, 0, -0.342], [0.2714, 0.2714, 0.2714]], [[-0.9397, 0, -0.342], [0.2714, 0.2714, 0.2714]],
];
const vec3 = (v) => `vec3(${v.map((n) => n.toFixed(4)).join()})`;

const surface = (color) => new ShaderMaterial({
  side: DoubleSide, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1, vertexColors: !color,
  uniforms: { one: { value: color ?? new Color(1, 1, 1) } },
  vertexShader: `
    varying vec3 facing, at, tint;
    uniform vec3 one;
    void main() {
      facing = normalMatrix * normal;
      tint = one;
      #ifdef USE_COLOR
        tint = mix(color.rgb * 12.92, 1.055 * pow(max(color.rgb, 1e-5), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, color.rgb));
      #endif
      vec4 seen = modelViewMatrix * vec4(position, 1.0);
      at = seen.xyz;
      gl_Position = projectionMatrix * seen;
    }`,
  fragmentShader: `
    varying vec3 facing, at, tint;
    void main() {
      vec3 eye = normalize(-at), n = normalize(facing), diffuse = vec3(0.0), shine = vec3(0.0);
      if (dot(n, eye) < 0.0) n = -n;
      ${LAMPS.map(([to, light]) => `{ vec3 to = ${vec3(to)}, light = ${vec3(light)}; float k = max(dot(n, to), 0.0); diffuse += k * light; if (k > 0.0) shine += pow(max(dot(reflect(-to, n), eye), 0.0), 20.0) * light; }`).join("\n")}
      gl_FragColor = vec4(tint * (0.26 + 0.85 * diffuse + 0.12 * shine), 1.0);
    }`,
});

const SIDES = 48; // from which a part is measured
const width = { value: 0 }, strength = { value: 1 }, nearer = { value: 2e-4 }; // of the lines, for the size of the tile

/* What a line follows: the two ends as seen from the camera, or false if there is none */
const STRAIGHT = `
    attribute vec3 from, to;
    bool ends(out vec3 a, out vec3 b) {
      a = seen(from);
      b = seen(to);
      return true;
    }`;
/* Where a round face turns away from the viewer, across one of its triangles. As rims() in reader/src/render.rs */
const RIM = `
    attribute vec3 p0, p1, p2, n0, n1, n2;
    vec3 turn(vec3 a, vec3 na, float fa, vec3 b, vec3 nb, float fb) {
      float t = fa / (fa - fb);
      vec3 q = mix(a, b, t);
      return q - 0.5 * mix(dot(q - a, na) * na, dot(q - b, nb) * nb, t);
    }
    bool ends(out vec3 one, out vec3 two) {
      vec3 a = seen(p0), b = seen(p1), c = seen(p2);
      vec3 na = normalize(normalMatrix * n0), nb = normalize(normalMatrix * n1), nc = normalize(normalMatrix * n2);
      float fa = -dot(a, na), fb = -dot(b, nb), fc = -dot(c, nc);
      bool ab = (fa >= 0.0) != (fb >= 0.0), bc = (fb >= 0.0) != (fc >= 0.0), ca = (fc >= 0.0) != (fa >= 0.0);
      if (!ab && !bc) return false;
      vec3 aside = normalize(na + nb + nc) * 0.6 * halfWidth / projectionMatrix[1][1];
      one = ab ? turn(a, na, fa, b, nb, fb) : turn(b, nb, fb, c, nc, fc);
      two = ca ? turn(c, nc, fc, a, na, fa) : turn(b, nb, fb, c, nc, fc);
      one -= aside * one.z;
      two -= aside * two.z;
      return true;
    }`;

/* `isPale`: only where a surface covers the line. Where such lines overlap, only the first one is drawn. */
const lines = (path = STRAIGHT, isPale = false) => new ShaderMaterial({
  side: DoubleSide, transparent: true, uniforms: { halfWidth: width, strength, nearer },
  ...(isPale ? { depthFunc: GreaterDepth, depthWrite: false, stencilWrite: true, stencilRef: 1, stencilFunc: NotEqualStencilFunc, stencilZPass: ReplaceStencilOp } : {}),
  vertexShader: `
    uniform float halfWidth, nearer; // as a share of half the picture; and of the depth
    vec3 seen(vec3 p) { return (modelViewMatrix * vec4(p, 1.0)).xyz; }
    ${path}
    void main() {
      vec3 start, end;
      gl_Position = vec4(0.0, 0.0, 2.0, 1.0); // out of sight
      if (!ends(start, end)) return;
      vec4 a = projectionMatrix * vec4(start, 1.0), b = projectionMatrix * vec4(end, 1.0);
      vec2 along = b.xy / b.w - a.xy / a.w;
      along = length(along) > 1e-9 ? normalize(along) : vec2(1.0, 0.0);
      gl_Position = position.x > 0.0 ? b : a;
      gl_Position.xy += (vec2(-along.y, along.x) * position.y + along * (2.0 * position.x - 1.0)) * halfWidth * gl_Position.w;
      gl_Position.z -= nearer * gl_Position.w; // a little nearer than its surface
    }`,
  fragmentShader: `uniform float strength; void main() { gl_FragColor = vec4(${vec3(LINE_COLOR.map((v) => v / 255))}, ${isPale ? PALE.toFixed(4) : "1.0"} * strength); }`,
});

/* ---- preparing a part ---- */

let worker = null, asked = 0;
const waiting = new Map();

function smooth(meshes) {
  worker ??= Object.assign(new Worker(new URL("./smooth.js", import.meta.url), { type: "module" }), {
    onmessage: ({ data: { id, done } }) => { waiting.get(id).resolve(done); waiting.delete(id); },
    onerror: (e) => { for (const { reject } of waiting.values()) reject(e); waiting.clear(); },
  });
  return new Promise((resolve, reject) => {
    waiting.set(++asked, { resolve, reject });
    worker.postMessage({ id: asked, meshes });
  });
}

/* Plain greys are what programs write when nobody chose a colour, so the thumbnails use one of our own instead */
function colorOf(mesh) {
  const old = mesh.material.color.clone().convertLinearToSRGB().toArray().map((v) => Math.round(v * 255));
  const is = Math.max(...old) - Math.min(...old) >= 12;
  return new Color(...(is ? old : DEFAULT_COLOR).map((v) => v / 255));
}

async function build(file, look, signal) {
  const response = await fetch(quickUrl(file), { signal });
  if (!response.ok) return null;
  const { scene: model } = await new GLTFLoader().parseAsync(await response.arrayBuffer(), "");
  model.updateMatrixWorld(true);
  const meshes = [], edges = [], shapes = new Map();
  let other = false;
  model.traverse((o) => {
    if (o.isMesh) {
      meshes.push(o);
      other ||= Boolean(o.material.map);
      if (!shapes.has(o.geometry)) shapes.set(o.geometry, shapes.size);
    } else if (o.isLineSegments) edges.push(o);
    else if (o.isPoints) other = true;
  });
  const size = (o) => (o.geometry.index?.count ?? o.geometry.attributes.position.count) / 3;
  if (!meshes.length || other || meshes.reduce((n, o) => n + size(o), 0) > MOST) return dispose(model), null;
  const outlines = !edges.length && !model.userData.scan, wire = look.startsWith("wire");
  const done = await smooth([...shapes.keys()].map((g) => ({
    points: new Float32Array(g.attributes.position.array), outlines,
    index: g.index ? new Uint32Array(g.index.array) : Uint32Array.from({ length: g.attributes.position.count }, (_, i) => i),
  })));
  const group = new Group(), drawn = new Group();
  const place = (o, geometry, material, to = group, order = 0) => {
    const mesh = new Mesh(geometry, material);
    mesh.matrixAutoUpdate = false;
    mesh.matrix.copy(o.matrixWorld);
    mesh.frustumCulled = false;
    mesh.renderOrder = order;
    to.add(mesh);
  };
  const line = (o, geometry, path) => {
    if (look === "wire-hidden") place(o, geometry, lines(path, true), drawn, 1);
    if (look !== "solid") place(o, geometry, lines(path), drawn, 2);
  };
  const strips = (points) => {
    const n = points.length / 6, from = new Float32Array(3 * n), to = new Float32Array(3 * n);
    for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) {
      from[3 * i + k] = points[6 * i + k];
      to[3 * i + k] = points[6 * i + 3 + k];
    }
    return strip({ from, to });
  };
  const ready = [...shapes.keys()].map((g, i) => {
    const { at, normals, edges: sharp } = done[i], geometry = new BufferGeometry(), { color } = g.attributes;
    geometry.setAttribute("position", new BufferAttribute(at, 3));
    geometry.setAttribute("normal", new BufferAttribute(normals, 3));
    if (color) {
      const colors = new Float32Array(at.length);
      for (let c = 0; c < at.length / 3; c++) {
        const p = g.index ? g.index.getX(c) : c;
        colors[3 * c] = color.getX(p); colors[3 * c + 1] = color.getY(p); colors[3 * c + 2] = color.getZ(p);
      }
      geometry.setAttribute("color", new BufferAttribute(colors, 3));
    }
    const rims = wire ? curved(geometry) : null;
    return { geometry, lines: sharp.length ? strips(sharp) : null, rims: rims && strip(rims) };
  });
  for (const mesh of meshes) {
    const { geometry, lines: own, rims } = ready[shapes.get(mesh.geometry)];
    place(mesh, geometry, surface(mesh.geometry.attributes.color ? null : colorOf(mesh)));
    if (own) line(mesh, own);
    if (rims) line(mesh, rims, RIM);
  }
  for (const o of edges) line(o, strips(o.index ? o.geometry.toNonIndexed().attributes.position.array : o.geometry.attributes.position.array));
  if (wire) group.traverse((o) => { if (o.material) o.material.colorWrite = false; }); // unseen, it still covers what is behind it
  return { ...frame(model, group, drawn), wire };
}

/* A narrow strip for each entry in the lists. x says which end of the line, y which side */
function strip(lists) {
  const geometry = new InstancedBufferGeometry();
  geometry.setAttribute("position", new BufferAttribute(new Float32Array([0, -1, 0, 1, -1, 0, 1, 1, 0, 0, 1, 0]), 3));
  geometry.setIndex([0, 1, 2, 0, 2, 3]);
  for (const [name, list] of Object.entries(lists)) geometry.setAttribute(name, new InstancedBufferAttribute(list, 3));
  geometry.instanceCount = Object.values(lists)[0].length / 3;
  return geometry;
}

/* The view of the thumbnail, and the upright axis that the part turns around. The axis keeps its place in the picture. */
function frame(model, group, drawn) {
  const all = new Group().add(group, drawn), box = new Box3().setFromObject(model);
  const scale = 1 / (box.getSize(new Vector3()).length() || 1);
  model.scale.setScalar(scale);
  model.position.copy(box.getCenter(new Vector3())).multiplyScalar(-scale);
  model.updateMatrixWorld(true);
  all.scale.copy(model.scale);
  all.position.copy(model.position);
  const rig = new Rig(new PerspectiveCamera(24, 1, 0.001, 100));
  const home = rig.fitAll(standing("iso"), sample(model), (measure, seen) => outermost(model, measure, seen)), axis = axisOf(model);
  const points = sample(model), seen = new Vector3(), room = []; // how large it may be drawn, by angle
  for (let i = 0; i < SIDES; i++) {
    turn({ rig, home, axis }, 2 * Math.PI * i / SIDES);
    rig.camera.updateMatrixWorld();
    let widest = 0; // as a share of half the picture
    for (let k = 0; k < points.length; k += 3) {
      seen.fromArray(points, k).project(rig.camera);
      widest = Math.max(widest, Math.abs(seen.x), Math.abs(seen.y));
    }
    room.push(Math.min(1, 0.97 / widest));
  }
  dispose(model);
  return { all, rig, home, axis, room: calmed(room) };
}

/* Without sudden changes, and nowhere more than there was */
function calmed(room) {
  const near = (list, i) => [-3, -2, -1, 0, 1, 2, 3].map((k) => list[(i + k + list.length) % list.length]);
  const least = room.map((_, i) => Math.min(...near(room, i)));
  return least.map((_, i) => near(least, i).reduce((a, b) => a + b) / 7);
}

/* ---- drawing ---- */

const canvas = document.createElement("canvas"), scene = new Scene();
let renderer = null, part = null, angle = 0;

function turn({ rig, home, axis }, by) {
  rig.jump(home);
  rig.around(rig.turned.clone().setFromAxisAngle(new Vector3(0, 0, 1), -by), axis);
  rig.apply();
}

/* `away`: 0 to 1, how far a long part has moved away to fit in from this side */
function draw(away = 0) {
  const { camera } = part.rig;
  turn(part, angle);
  const { room } = part, at = ((angle / (2 * Math.PI)) % 1 + 1) % 1 * SIDES, i = Math.floor(at);
  camera.zoom = 1 + (room[i % SIDES] * (i + 1 - at) + room[(i + 1) % SIDES] * (at - i) - 1) * away;
  const distance = camera.position.length();
  camera.near = Math.max(distance - 0.51, distance * 1e-3);
  camera.far = distance + 0.51;
  camera.updateProjectionMatrix();
  renderer.render(scene, camera);
}

function show(next, side) {
  renderer ??= new WebGLRenderer({ canvas, antialias: true, alpha: true, stencil: true });
  const pixels = Math.round(side * devicePixelRatio) * FINER, line = ((next.wire ? WIRE_WIDTH : LINE_WIDTH) / PICTURE) * pixels;
  if (canvas.width !== pixels) renderer.setSize(pixels, pixels, false);
  width.value = Math.max(1, line) / pixels;
  strength.value = Math.min(1, line);
  nearer.value = next.wire ? 1e-3 : 2e-4;
  part = next;
  scene.clear();
  scene.add(part.all);
  angle = 0;
  draw();
}

/* ---- under the pointer ---- */

const ready = new Map(), refused = new Set(); // by file and revision
let host = null; // { file(tile), isBusy() }
let over = null, timers = [], abort = null, now = null, ending = null;

/* How it looks: as its thumbnail, which has no lines if that is a scan */
const lookOf = (file) => (!file.facts.lines || prefs.thumbs === "edges" ? "edges" : prefs.thumbs);
const nameOf = (file) => `${file.id}:${file.revision}:${lookOf(file)}`;
const fits = (file) => file?.status === "ready" && !file.facts.sheet && !file.facts.picture_only && !file.facts.points && !(file.facts.triangles > MOST) && !refused.has(nameOf(file));
const frames = () => new Promise(requestAnimationFrame);

export function setup(grid, h) {
  host = h;
  grid.addEventListener("pointerover", (e) => {
    const tile = e.pointerType === "mouse" ? e.target.closest(".tile") : null;
    if (tile === over) return;
    leave();
    over = tile;
    if (tile) enter(tile);
  });
  grid.addEventListener("pointerleave", () => { over = null; leave(); });
}

function enter(tile) {
  if (!prefs.turning || calm.matches || host.isBusy()) return;
  const file = host.file(tile);
  if (!fits(file)) return;
  const name = nameOf(file), rested = new Promise((r) => timers.push(setTimeout(r, REST)));
  timers.push(setTimeout(async () => {
    try {
      if (!ready.has(name)) {
        abort = new AbortController();
        const made = await build(file, lookOf(file), abort.signal);
        if (!made) return refused.add(name);
        ready.set(name, made);
      } else ready.set(name, take(name)); // the last one used is the last one to go
      while (ready.size > KEPT) dispose(take(ready.keys().next().value).all);
    } catch (e) {
      if (e.name !== "AbortError") {
        refused.add(name);
        console.warn("This part does not turn in the list.", e);
      }
      return;
    }
    await rested;
    await ending;
    if (over === tile && !host.isBusy()) start(tile, ready.get(name));
  }, EARLY));
}

function take(name) {
  const it = ready.get(name);
  ready.delete(name);
  return it;
}

async function start(tile, next) {
  const image = tile.querySelector(".part img:last-of-type");
  if (!next || !image || image.classList.contains("coming")) return;
  const mine = now = { tile, image, spin: 0, away: 0 };
  canvas.style.opacity = 0;
  image.parentElement.append(canvas);
  show(next, canvas.getBoundingClientRect().width);
  await fade(0, 1, image);
  if (now !== mine) return;
  image.style.visibility = "hidden";
  let before = performance.now();
  const step = (t) => {
    if (now !== mine) return;
    const seconds = Math.min(0.05, Math.max(0, t - before) / 1000);
    before = t;
    mine.spin += (SPEED - mine.spin) * (1 - Math.exp(-4 * seconds));
    angle += mine.spin * seconds;
    mine.away = (mine.spin / SPEED) ** 2 * (3 - 2 * mine.spin / SPEED);
    draw(mine.away);
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

/* A wireframe lets the thumbnail below show through, so that one fades the other way at the same time */
async function fade(from, to, image) {
  await frames(); // the first drawing is there
  canvas.style.opacity = to;
  canvas.style.mixBlendMode = part.wire ? "plus-lighter" : "";
  if (part.wire) image.animate({ opacity: [to, from] }, { duration: FADE });
  await canvas.animate({ opacity: [from, to] }, { duration: FADE }).finished.catch(() => {});
}

/* Turn back the short way, stand still, and let the thumbnail take over */
function leave() {
  timers.forEach(clearTimeout);
  timers = [];
  abort?.abort();
  abort = null;
  const mine = now;
  if (!mine) return;
  now = null;
  ending = (async () => {
    const from = ((angle + Math.PI) % (2 * Math.PI)) - Math.PI, length = 200 + 120 * Math.abs(from), begin = performance.now();
    for (let share = 0; share < 1 && !mine.stopped;) {
      share = Math.min(1, (await frames() - begin) / length);
      const left = 1 - (share < 0.5 ? 4 * share ** 3 : 1 - (2 - 2 * share) ** 3 / 2);
      angle = from * left;
      if (!mine.stopped) draw(mine.away * left);
    }
    mine.image.style.visibility = "";
    if (!mine.stopped) await fade(1, 0, mine.image);
    if (!mine.stopped) canvas.remove();
    if (last === mine) last = null;
  })();
  last = mine;
}
let last = null;

/* At once, when the tile is needed for something else */
export function stop() {
  leave();
  if (last) {
    last.stopped = true;
    last.image.style.visibility = "";
    last = null;
  }
  canvas.remove();
  over = null;
}
