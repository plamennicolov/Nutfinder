/* What fills the time between the thumbnail of an open file and its 3D view. A measuring box grows around the part, and a line
   goes up and down in it while the model is loaded. Then this line fades, and another one builds the part from the bottom.
   All this lies exactly where the part will be: the camera is known from the outermost points of the part, which the reader
   found when it made the thumbnail (reader/src/outline.rs). Without them a file opens as if this were switched off. */
import { PerspectiveCamera } from "./vendor/three.js";
import { request } from "./api.js";
import { Rig, standing } from "./camera.js";
import { number } from "./format.js";
import { prefs } from "./prefs.js";
import { covered } from "./viewer3d.js";

const LEVELS = 48, SIDES = 64; // of the outline of a round part
const LINE_AFTER = 330; // ms from the box to the line, because most files are there by then
const BUILD = 750, SHORT = 480; // ms; the short one if nobody had to wait
const LARGE = 3_000_000; // triangles. Cutting larger models takes too long to prepare
const SLOW = 60, FIRST = 4; // ms for each picture, on average of the first ones. Then the part fades in instead
const LEARN = 200_000; // triangles. That a smaller model was slow says nothing about others
let most = LARGE; // less once a model turned out to be too slow on this computer

const $ = (id) => document.getElementById(id);
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const smooth = (t) => t * t * (3 - 2 * t);
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const path = (flat) => `M${flat.map((v, i) => v.toFixed(1) + (i % 2 ? "L" : ",")).join("").slice(0, -1)}Z`;
const make = (name, attributes = {}, text = "") => {
  const el = document.createElementNS("http://www.w3.org/2000/svg", name);
  for (const [key, value] of Object.entries(attributes)) el.setAttribute(key, value);
  el.textContent = text;
  return el;
};

/* Whether the pictures come too slowly. `times`: when each of them was drawn */
export const isSlow = (times) => times[Math.min(FIRST, times.length - 1)] - times[0] > FIRST * SLOW;

/* The outermost points as the 3D view places them: the middle of the box around the part is 0, its diagonal 1. Null if
   there is nothing to build up, as in a flat sheet */
export function shape(points) {
  const hull = points.map((v) => v / 65534), half = [0, 1, 2].map((k) => hull.reduce((far, v, i) => (i % 3 === k ? Math.max(far, Math.abs(v)) : far), 0));
  return half.every((v) => v > 0.001) ? { hull, half } : null;
}

/* The shape of the part from above at each height, without its hollows: for LEVELS heights the corners in x and y.
   `hull`: its outermost points as x, y, z */
export function outlines(hull, high) {
  const points = Array.from({ length: hull.length / 3 }, (_, i) => hull.slice(3 * i, 3 * i + 3));
  points.sort((a, b) => a[2] - b[2]);
  const heights = Array.from({ length: LEVELS + 1 }, (_, i) => high * 0.999 * ((2 * i) / LEVELS - 1));
  const angles = Array.from({ length: SIDES }, (_, i) => (2 * Math.PI * i) / SIDES);
  const far = angles.map((angle) => { // how far it reaches to this side, at each height
    const chain = [], c = Math.cos(angle), s = Math.sin(angle);
    for (const [x, y, z] of points) {
      const p = [z, x * c + y * s];
      if (chain.length && p[0] - chain.at(-1)[0] < 1e-6) {
        if (p[1] <= chain.at(-1)[1]) continue;
        chain.pop();
      }
      while (chain.length > 1 && (chain.at(-1)[1] - chain.at(-2)[1]) * (p[0] - chain.at(-2)[0]) <= (p[1] - chain.at(-2)[1]) * (chain.at(-1)[0] - chain.at(-2)[0])) chain.pop();
      chain.push(p);
    }
    let at = 0;
    return heights.map((z) => {
      while (at < chain.length - 2 && chain[at + 1][0] < z) at++;
      const [a, b] = [chain[at], chain[at + 1] ?? chain[at]], t = b[0] > a[0] ? Math.min(1, Math.max(0, (z - a[0]) / (b[0] - a[0]))) : 0;
      return a[1] + (b[1] - a[1]) * t;
    });
  });
  const sine = Math.sin(angles[1]);
  return heights.map((z, level) => angles.map((a, i) => {
    const next = (i + 1) % SIDES, b = angles[next], one = far[i][level], two = far[next][level];
    return [(one * Math.sin(b) - two * Math.sin(a)) / sine, (two * Math.cos(a) - one * Math.cos(b)) / sine, z];
  }));
}

/* `after`: ms until the thumbnail is nearly in its place. Null if the file opens without this */
export function begin(file, stage, after) {
  return prefs.opening && !calm.matches ? new Opening(file, stage, after) : null;
}

class Opening {
  constructor(file, stage, after) {
    Object.assign(this, { file, stage, moves: [], still: $("p-still"), canvas: $("p-canvas"), part: $("p-part"), over: null });
    this.ending = new AbortController(); // of the listeners
    this.measured = this.measure(after).catch((e) => console.warn("This part opens without its measurements.", e));
  }

  async measure(after) {
    const [{ points }] = await Promise.all([request(`/api/outline/${this.file.id}`), pause(after)]);
    const found = shape(points);
    if (this.stopped || this.loaded || !found) return;
    Object.assign(this, found);
    this.prepare();
    this.draw();
    pause(LINE_AFTER).then(() => { if (!this.stopped && !this.loaded) this.search(); });
  }

  animate(el, frames, options) {
    const move = el.animate(frames, { fill: "both", ...options });
    this.moves.push(move);
    return move;
  }

  /* Where things lie in the view. The camera is the one that will show the part. */
  prepare() {
    const { clientWidth: w, clientHeight: h } = this.stage, share = 1 - covered(this.stage), { hull, half } = this;
    const rig = new Rig(new PerspectiveCamera(24, w / h, 0.001, 100));
    rig.parallel = prefs.parallel;
    const view = rig.fitAll(standing("iso"), [...hull], () => [], 1 - share), measure = rig.measure(view, 1 - share), out = [0, 0];
    this.at = (x, y, z) => {
      measure(x, y, z, out);
      return [w / 2 + (out[0] / rig.slope) * (h / 2), (share * h) / 2 - (out[1] / rig.slope) * (h / 2)];
    };
    const back = rig.axis.call({ turned: view.turned }, 0, 0, 1);
    this.near = [Math.sign(back.x) || 1, Math.sign(back.y) || 1];
    Object.assign(this, { w, h });
    const corners = [-1, 1].flatMap((x) => [-1, 1].flatMap((y) => [-1, 1].map((z) => this.at(x * half[0], y * half[1], z * half[2]))));
    // A box around a round part would run far out of the view. The outline of the part itself always fits.
    const rings = outlines(hull, half[2]), area = (ring) => Math.abs(ring.reduce((sum, [x, y], i) => sum + x * ring[(i + 1) % ring.length][1] - ring[(i + 1) % ring.length][0] * y, 0)) / 2;
    this.fits = corners.every(([x, y]) => x > 4 && x < w - 4 && y > 4 && y < h - 4) || Math.max(...rings.map(area)) > 0.9 * 4 * half[0] * half[1];
    const square = (z) => [[1, 1], [1, -1], [-1, -1], [-1, 1]].map(([x, y]) => [x * half[0], y * half[1], z]);
    const shapes = this.fits ? [square(-half[2]), square(half[2])] : rings;
    this.shapes = shapes.map((shape) => shape.flatMap((p) => this.at(...p)));
  }

  /* The box with its sizes. It lies between the thumbnail and the part, so that the part hides what is behind it */
  draw() {
    const { at, w, h, half } = this, [nx, ny] = this.near;
    const over = this.over = make("svg", { class: `measuring${this.fits ? " boxed" : ""}`, width: w, height: h });
    const trace = (el, delay) => {
      over.append(el);
      this.animate(el, { strokeDashoffset: [1, 0] }, { duration: 260, delay, easing: "ease-out" });
    };
    const line = (a, b, delay, name = "") => {
      const [x1, y1] = at(...a.map((v, i) => v * half[i])), [x2, y2] = at(...b.map((v, i) => v * half[i]));
      trace(make("line", { x1, y1, x2, y2, pathLength: 1, class: name }), delay);
    };
    const [cx, cy] = at(0, 0, 0), size = this.file.facts.size, unit = this.file.facts.unit ? ` ${this.file.facts.unit}` : "";
    const label = (k, x, y, ox, oy) => {
      const text = make("text", { x: Math.max(44, Math.min(w - 44, x + ox * 32)), y: Math.max(20, Math.min(h - 20, y + oy * 20)) + 4 }, `${number(size[k])}${unit}`);
      over.append(text);
      this.animate(text, { opacity: [0, 1] }, { duration: 200, delay: 240 + 60 * k });
    };
    // Across a line, away from the part
    const beside = ([ax, ay], [bx, by]) => {
      const long = Math.hypot(bx - ax, by - ay) || 1, x = (ax + bx) / 2, y = (ay + by) / 2, o = [-(by - ay) / long, (bx - ax) / long];
      return [x, y, ...(o[0] * (x - cx) + o[1] * (y - cy) < 0 ? [-o[0], -o[1]] : o)];
    };
    const real = (x, y, z) => at(x * half[0], y * half[1], z * half[2]);
    label(0, ...beside(real(-1, ny, -1), real(1, ny, -1)));
    label(1, ...beside(real(nx, -1, -1), real(nx, 1, -1)));
    if (this.fits) {
      for (const z of [-1, 1]) for (const [x, y, dx, dy] of [[nx, ny, -2 * nx, 0], [nx, ny, 0, -2 * ny], [-nx, -ny, 2 * nx, 0], [-nx, -ny, 0, 2 * ny]]) {
        line([x, y, z], [x + dx, y + dy, z], (x === -nx ? 90 : 0) + (z > 0 ? 160 : 0), x === -nx && z < 0 ? "far" : "");
      }
      for (const [x, y] of [[nx, ny], [-nx, ny], [nx, -ny], [-nx, -ny]]) line([x, y, -1], [x, y, 1], 60, x === -nx && y === -ny ? "far" : "");
      const [x, y] = [[-nx, ny], [nx, -ny]].sort((a, b) => real(...b, 0)[0] - real(...a, 0)[0])[0];
      label(2, ...beside(real(x, y, -1), real(x, y, 1)));
    } else {
      for (const [k, shape] of [[0, this.shapes[0]], [1, this.shapes.at(-1)]]) trace(make("path", { d: path(shape), pathLength: 1 }), 160 * k);
      // Its height as in a drawing, beside its widest place
      const first = this.shapes.flatMap((s) => s.filter((_, i) => i % 2 === 0)).reduce((a, b) => Math.min(a, b));
      const x = Math.max(26, first - 14), low = real(0, 0, -1)[1], top = real(0, 0, 1)[1];
      for (const y of [low, top]) trace(make("line", { x1: x - 5, x2: x + 5, y1: y, y2: y, pathLength: 1 }), 160);
      trace(make("line", { x1: x, x2: x, y1: low, y2: top, pathLength: 1 }), 60);
      label(2, Math.max(x, 44), top - 18, 0, 0);
    }
    this.still.after(over);
    this.part.classList.add("measured");
    const hide = () => { over.style.display = "none"; }, options = { passive: true, signal: this.ending.signal };
    for (const kind of ["pointerdown", "wheel"]) this.stage.addEventListener(kind, hide, options); // the part may be turned already
    new ResizeObserver((_, observer) => {
      if (this.stopped) return observer.disconnect();
      if (this.stage.clientWidth === w && this.stage.clientHeight === h) return;
      hide();
      this.endSearch();
    }).observe(this.stage);
    this.animate(this.still, { opacity: [1, 0.3] }, { duration: 300, easing: "ease-out" });
  }

  /* The line that goes up and down. A worker draws it, because reading a large model keeps this window busy */
  search() {
    const { w, h } = this, scale = devicePixelRatio;
    const canvas = Object.assign(document.createElement("canvas"), { className: `searching${this.fits ? " boxed" : ""}`, width: w * scale, height: h * scale });
    this.over.after(canvas);
    this.searching = canvas;
    const color = getComputedStyle(canvas).color, drawing = canvas.transferControlToOffscreen();
    this.worker = Object.assign(new Worker(new URL("./searching.js", import.meta.url), { type: "module" }), { onmessage: () => this.endSearch() });
    this.worker.postMessage({ canvas: drawing, shapes: this.shapes, color, scale }, [drawing]);
  }

  endSearch() {
    this.worker?.terminate();
    this.searching?.remove();
    this.worker = this.searching = null;
  }

  /* The loaded part comes into sight. Resolves false if another file was opened or this one closed meanwhile */
  async show(viewer) {
    await Promise.race([this.measured, pause(100)]); // a small model can be the first to arrive
    if (this.stopped) return false;
    this.loaded = true;
    const { canvas } = this, waited = Boolean(this.worker), builds = this.over && viewer.triangles <= most;
    if (builds) {
      viewer.build(0);
      await new Promise((r) => requestAnimationFrame(() => setTimeout(r))); // cutting needs some preparation in a large model
      if (this.stopped) return false;
    }
    this.worker?.postMessage("fade"); // it goes on while it fades, and a new one begins at the bottom
    canvas.style.opacity = "";
    if (!builds || !(await this.build(viewer, waited ? BUILD : SHORT))) {
      if (this.stopped) return false;
      viewer.build(null);
      if (this.over) this.animate(this.still, { opacity: [0.3, 0] }, { duration: 160 });
      await this.animate(canvas, { opacity: [0, 1] }, { duration: 160 }).finished.catch(() => {});
    }
    if (this.stopped) return false;
    if (this.over) this.animate(this.over, { opacity: 0 }, { duration: 260 }).finished.then(() => this.leave(), () => {});
    return true;
  }

  /* Resolves false if it was stopped, or if this computer draws the model too slowly for it */
  async build(viewer, ms) {
    const { shapes } = this, level = make("path", { class: "level" }), last = shapes.length - 1, times = [];
    this.over.append(level);
    const appear = this.animate(level, { opacity: [0, 0.8] }, { duration: 120 });
    const fade = this.animate(this.still, { opacity: [0.3, 0.3, 0], offset: [0, 0.5, 1] }, { duration: ms });
    for (let share = 0; share < 1;) {
      times.push(await new Promise(requestAnimationFrame));
      if (this.stopped) return false;
      if (isSlow(times)) {
        if (viewer.triangles > LEARN) most = Math.min(most, viewer.triangles - 1);
        for (const move of [appear, fade]) move.cancel();
        level.remove();
        return false;
      }
      share = Math.min(1, (times.at(-1) - times[0]) / ms);
      const k = smooth(share), i = Math.min(last - 1, Math.floor(k * last)), t = k * last - i;
      level.setAttribute("d", path(shapes[i].map((v, n) => v + (shapes[i + 1][n] - v) * t)));
      viewer.build(k);
    }
    viewer.build(null);
    return true;
  }

  /* Nothing of it stays behind */
  leave() {
    this.ending.abort();
    this.endSearch();
    this.over?.remove();
    this.over = null;
    this.part.classList.remove("measured");
  }

  stop() {
    if (this.stopped) return;
    this.stopped = true;
    this.leave();
    for (const move of this.moves) move.cancel();
  }
}
