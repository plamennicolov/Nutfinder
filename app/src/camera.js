/* Where the viewer looks from: turning, moving, zooming, gliding between views, and the 3D mouse.
   The model is centred on the origin and has a size of 1. */
import { Matrix4, Quaternion, Vector3 } from "./vendor/three.js";

const X = new Vector3(1, 0, 0), Z = new Vector3(0, 0, 1);
const NEAREST = 0.004, FARTHEST = 12;
const DIRECTIONS = { iso: [0.9, -1.25, 0.85], front: [0, -1, 0], back: [0, 1, 0], right: [1, 0, 0], left: [-1, 0, 0], top: [0, 0, 1], bottom: [0, 0, -1] }; // iso as in the thumbnails
const SPACE = { move: 4.05, zoom: 7.2, turn: 9 }; // per second with the cap pushed as far as it goes, at a speed of 100%

const limit = (d) => Math.min(FARTHEST, Math.max(NEAREST, d));
const ease = (t) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
const curve = (a) => (Math.abs(a) < 0.015 ? 0 : Math.sign(a) * Math.abs(a) ** 1.25); // finer near the middle

/* The camera's orientation for a standard view, with Z up */
export function standing(name) {
  const back = new Vector3(...DIRECTIONS[name]).normalize();
  const right = name === "top" || name === "bottom" ? X.clone() : new Vector3().crossVectors(Z, back).normalize();
  return new Quaternion().setFromRotationMatrix(new Matrix4().makeBasis(right, new Vector3().crossVectors(back, right), back));
}

/* An upright view: how far it is turned around the upright axis, and how high it looks from, both in radians */
const upright = (around, height) => new Quaternion().setFromAxisAngle(Z, around).multiply(new Quaternion().setFromAxisAngle(X, Math.PI / 2 - height));

export class Rig {
  constructor(camera) {
    this.camera = camera;
    this.target = new Vector3();
    this.middle = new Vector3(); // of the model, which it turns around
    this.turned = new Quaternion();
    this.distance = 3;
    this.parallel = false; // orthographic: nothing gets smaller with distance
    this.level = false; // a turntable: the upright axis of the model stays upright, and it is never seen upside down
    this.flight = null;
    this.space = null;
    this.speed = { move: 1, turn: 1 }; // chosen in the settings
    this.spin = 0; // turning by itself: the wanted speed, in radians a second
    this.spinning = 0; // and the speed now
    this.held = false; // by the pointer or fingers, so it waits
  }

  axis(x, y, z) {
    return new Vector3(x, y, z).applyQuaternion(this.turned);
  }

  get slope() {
    return Math.tan((this.camera.fov * Math.PI) / 360);
  }

  apply() {
    this.camera.quaternion.copy(this.turned);
    this.camera.position.copy(this.target).addScaledVector(this.axis(0, 0, 1), this.distance);
  }

  /* The space that a whole turn around the upright axis takes up: circles through the points farthest from it */
  swept(points) {
    const { x, y } = this.middle, rings = new Map(), out = [];
    for (let i = 0; i < points.length; i += 3) {
      const z = points[i + 2], level = Math.round(z * 64), far = Math.hypot(points[i] - x, points[i + 1] - y);
      if (!(rings.get(level)?.[0] > far)) rings.set(level, [far, z]);
    }
    for (const [far, z] of rings.values()) for (let i = 0; i < 48; i++) out.push(x + far * Math.cos(i * Math.PI / 24), y + far * Math.sin(i * Math.PI / 24), z);
    return out;
  }

  /* Pixels. `flipped` is decided when a drag starts, so that dragging over the top does not reverse halfway, and so is
     `pivot`, the point that keeps its place in the picture. */
  turn(dx, dy, flipped = false, pivot = this.pivot()) {
    this.flight = null;
    if (this.level) return this.tip(-dx * 0.008, dy * 0.008, pivot);
    const across = new Quaternion().setFromAxisAngle(Z, (flipped ? dx : -dx) * 0.008), right = this.axis(1, 0, 0).applyQuaternion(across);
    this.around(new Quaternion().setFromAxisAngle(right, -dy * 0.008).multiply(across), pivot);
  }

  /* On the turntable: around the upright axis, and up or down until straight above or below */
  tip(around, up, pivot) {
    const now = this.place(), height = Math.max(-Math.PI / 2, Math.min(Math.PI / 2, now.height + up));
    this.around(upright(now.around + around, height).multiply(this.turned.clone().invert()), pivot);
  }

  /* How the view would stand on the turntable. Straight from above, only its right side says how far it is turned. */
  place(turned = this.turned) {
    const right = new Vector3(1, 0, 0).applyQuaternion(turned), back = new Vector3(0, 0, 1).applyQuaternion(turned);
    if (Math.abs(right.z) > 1e-4 || new Vector3(0, 1, 0).applyQuaternion(turned).z < -1e-4) {
      const across = new Vector3().crossVectors(Z, back);
      if (across.length() > 1e-3) right.copy(across);
    }
    return { around: Math.atan2(right.y, right.x), height: Math.asin(Math.max(-1, Math.min(1, back.z))) };
  }

  /* The same view, but upright */
  get levelled() {
    const { around, height } = this.place();
    return { turned: upright(around, height), target: this.target.clone(), distance: this.distance };
  }

  around(turn, pivot) {
    this.turned.premultiply(turn).normalize();
    this.target.sub(pivot).applyQuaternion(turn).add(pivot);
  }

  get upsideDown() {
    return this.axis(0, 1, 0).z < -1e-6;
  }

  move(dx, dy, height) {
    this.flight = null;
    const k = (2 * this.distance * this.slope) / height;
    this.target.add(this.axis(-dx * k, dy * k, 0));
  }

  /* x and y: the pointer from -1 to 1; what is under it stays there */
  zoom(factor, x = 0, y = 0) {
    this.flight = null;
    const next = limit(this.distance * factor), k = (this.distance - next) * this.slope;
    this.target.add(this.axis(x * this.camera.aspect * k, y * k, 0));
    this.distance = next;
  }

  /* The same for a model with many points: `some` is a selection of them, `outermost(measure)` looks at all, see
     viewer3d.js. The selection alone would miss corners, and the model would sit a little beside its thumbnail. */
  fitAll(turned, some, outermost, covered = 0) {
    for (let round = 0; ; round++) {
      const view = this.fit(turned, some, covered);
      if (round === 4) return view;
      const measure = this.measure(view, covered), seen = [-Infinity, -Infinity, -Infinity, -Infinity], side = [0, 0];
      for (let i = 0; i < some.length; i += 3) {
        measure(some[i], some[i + 1], some[i + 2], side);
        seen[0] = Math.max(seen[0], side[0]); seen[1] = Math.max(seen[1], -side[0]);
        seen[2] = Math.max(seen[2], side[1]); seen[3] = Math.max(seen[3], -side[1]);
      }
      const missed = outermost(measure, seen.map((v) => v + this.slope * 1e-3));
      if (!missed.length) return view;
      some.push(...missed);
    }
  }

  /* Where a point lies in the picture, from the middle of the free part of it */
  measure({ turned, target, distance }, covered) {
    const [r, u, b] = [[1, 0, 0], [0, 1, 0], [0, 0, 1]].map((v) => new Vector3(...v).applyQuaternion(turned));
    const sx = target.dot(r), sy = target.dot(u) + covered * this.slope * distance, { parallel } = this;
    return (x, y, z, out) => {
      const depth = parallel ? distance : distance - (x * b.x + y * b.y + z * b.z);
      out[0] = (x * r.x + y * r.y + z * r.z - sx) / depth;
      out[1] = (x * u.x + y * u.y + z * u.z - sy) / depth;
    };
  }

  /* Orientation, target and distance that show all points. `covered`: the share of the height, from the bottom, that
     buttons take up. place() in preview.js puts the thumbnail in the same spot. */
  fit(turned, points, covered = 0) {
    const [right, up, back] = [[1, 0, 0], [0, 1, 0], [0, 0, 1]].map((v) => new Vector3(...v).applyQuaternion(turned));
    const { parallel } = this, high = this.slope * 0.9 * (1 - covered), wide = this.slope * 0.9 * this.camera.aspect;
    let sx = 0, sy = 0, distance = 1;
    const p = new Vector3();
    for (let round = 0; round < 6; round++) { // distance and centring depend on each other
      distance = 1e-3;
      for (let i = 0; i < points.length; i += 3) {
        p.fromArray(points, i);
        const z = parallel ? 0 : p.dot(back);
        distance = Math.max(distance, Math.abs(p.dot(right) - sx) / wide + z, Math.abs(p.dot(up) - sy) / high + z, z + 1e-3);
      }
      let left = Infinity, most = -Infinity, low = Infinity, top = -Infinity;
      for (let i = 0; i < points.length; i += 3) {
        p.fromArray(points, i);
        const depth = distance - (parallel ? 0 : p.dot(back)), x = (p.dot(right) - sx) / depth, y = (p.dot(up) - sy) / depth;
        left = Math.min(left, x); most = Math.max(most, x); low = Math.min(low, y); top = Math.max(top, y);
      }
      sx += ((left + most) * distance) / 2;
      sy += ((low + top) * distance) / 2;
    }
    return { turned, distance: limit(distance), target: right.multiplyScalar(sx).addScaledVector(up, sy - covered * this.slope * distance) };
  }

  jump({ turned, target, distance }) {
    this.flight = null;
    this.turned.copy(turned);
    this.target.copy(target);
    this.distance = distance;
  }

  /* Glide to a view. A small change takes less time than half a turn. */
  fly(to, ms = 260 + 90 * this.turned.angleTo(to.turned)) {
    this.flight = { to, ms, from: { isLevel: this.turned.angleTo(this.levelled.turned) < 1e-3, turned: this.turned.clone(), target: this.target.clone(), distance: this.distance } };
  }

  /* Axes of the 3D mouse: right, towards the user, down; pushing first, then turning. Like holding the model in the hand. */
  push(axes) {
    this.space = axes.some((a) => curve(a)) ? axes.map(curve) : null;
    if (this.space) this.flight = null;
  }

  /* Move on in time. Returns whether there is more to come. */
  step(now) {
    const seconds = Math.min(0.05, (now - (this.before ?? now)) / 1000);
    if (this.flight) {
      const { from, to, ms } = this.flight;
      this.flight.since ??= now;
      const t = Math.min(1, (now - this.flight.since) / ms), k = ease(t);
      if (this.level && from.isLevel) {
        const a = this.place(from.turned), b = this.place(to.turned), way = b.around - a.around;
        this.turned.copy(upright(a.around + Math.atan2(Math.sin(way), Math.cos(way)) * k, a.height + (b.height - a.height) * k));
      } else this.turned.copy(from.turned).slerp(to.turned, k);
      this.target.lerpVectors(from.target, to.target, k);
      this.distance = from.distance * (to.distance / from.distance) ** k;
      if (t === 1) this.flight = null;
    } else if (this.space) this.drift(seconds);
    if (this.flight || this.space || this.held) this.spinning = 0;
    else if (this.spin || this.spinning) {
      this.spinning += (this.spin - this.spinning) * (1 - Math.exp(-7 * seconds)); // starts and stops softly
      if (!this.spin && this.spinning < 0.004) this.spinning = 0;
      this.around(new Quaternion().setFromAxisAngle(Z, -this.spinning * seconds), this.pivot());
    }
    const more = Boolean(this.flight || this.space || this.spinning || (this.spin && !this.held));
    this.before = more ? now : undefined;
    return more;
  }

  drift(seconds) {
    const [right, near, down, tiltX, tiltNear, tiltDown] = this.space;
    const spin = new Vector3(tiltX, -tiltDown, tiltNear).applyQuaternion(this.turned), speed = spin.length(), far = SPACE.turn * this.speed.turn * seconds;
    if (this.level) {
      if (tiltX || tiltDown) this.tip(tiltDown * far, tiltX * far, this.pivot()); // it cannot lean to the side
    } else if (speed) {
      this.around(new Quaternion().setFromAxisAngle(spin.divideScalar(speed), -speed * far), this.pivot());
    }
    const k = 2 * this.slope * this.distance * SPACE.move * this.speed.move * seconds;
    this.target.add(this.axis(-right * k, down * k, 0));
    this.distance = limit(this.distance * Math.exp(-near * SPACE.zoom * this.speed.move * seconds));
  }

  /* Turn around the middle of the model while it is in view, and around the middle of the picture when zoomed in */
  pivot() {
    const seen = this.middle.clone().sub(this.target).applyQuaternion(this.turned.clone().invert());
    const depth = this.distance - (this.parallel ? 0 : seen.z), high = depth * this.slope;
    const inside = depth > 0 && Math.abs(seen.y) < high && Math.abs(seen.x) < high * this.camera.aspect;
    return (inside ? this.middle : this.target).clone();
  }
}
