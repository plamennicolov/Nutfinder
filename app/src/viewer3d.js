/* The 3D view of one model: turn, zoom, standard views, edges, wireframe and section cut. */
import {
  AlwaysStencilFunc, AmbientLight, BackSide, Box3, BufferAttribute, BufferGeometry, Color, DecrementWrapStencilOp,
  DirectionalLight, DoubleSide, EdgesGeometry, FramebufferTexture, FrontSide, GLTFLoader, GreaterDepth, Group, HemisphereLight, IncrementWrapStencilOp,
  InstancedBufferAttribute, InstancedBufferGeometry, LinearFilter,
  Mesh, MeshBasicMaterial, MeshStandardMaterial, NotEqualStencilFunc, OrthographicCamera, PerspectiveCamera,
  Plane, PlaneGeometry, PointsMaterial, ReplaceStencilOp, Scene, ShaderMaterial, Vector2, Vector3, WebGLRenderer, WebGLRenderTarget,
} from "./vendor/three.js";
import { Rig, standing } from "./camera.js";
import { isDrag, pair } from "./fingers.js";
import { curved, isClosed, largest, middle, roundFaces, section, smallest } from "./geometry.js";
import { LINES, Occlusion, Pace, shadowed } from "./occlusion.js";
import { isDark, prefs } from "./prefs.js";

const LINE = 0x20262f, LIGHT_LINE = 0xd5dce6; // the light one is for a wireframe on the dark background
const DIM_LINE = 0x8b96a6; // for very dark parts there
const EDGE_LIMIT = 600_000; // triangles; above this, finding outlines would freeze the window
const CONTOUR_LIMIT = 3_000_000; // triangles of round faces; above this, the smallest faces get no contour
const SMALLEST = 2.5; // line widths; a round face that looks smaller than this needs no contour
const SECTION_LIMIT = 3_000_000;
const BUILD_LINES = 60_000; // triangles; in a larger model, finding the line of the cut for every picture takes too long
const OWN_CAP_LIMIT = 200; // parts; above this, all cut faces are filled in one go and share a colour
const RIM = 2; // line widths; the light line around a shaded model on the dark background, at 100%
const PALE = 0.28;
const screen = { size: { value: new Vector2(1, 1) }, width: { value: 1.5 } }; // of the drawing and its lines, in real pixels
const HIDDEN_ORDER = 2e4; // hidden edges are drawn last, when it is known what covers them

/* What each style draws. `front`: visible edges, `back`: what is behind a surface, only paler, `through`: no surfaces at all */
export const STYLES = {
  solid: { shaded: true },
  edges: { shaded: true, front: true },
  hidden: { shaded: true, front: true, back: true },
  "wire-visible": { front: true },
  "wire-hidden": { front: true, back: true },
  "wire-all": { front: true, through: true },
};
/* The share of the height that the buttons in front of the view take up. They should not cover the model. */
export const covered = (stage) => Math.min(0.4, ((stage.closest(".stage").querySelector(".tools:not([hidden])")?.offsetHeight ?? 0) + 30) / stage.clientHeight);
const calm = matchMedia("(prefers-reduced-motion: reduce)");

export class Viewer3D {
  /* `onturn(right, up, back)` hears the directions of the view whenever they change */
  constructor(canvas, onturn) {
    this.canvas = canvas;
    this.onturn = onturn;
    this.renderer = new WebGLRenderer({ canvas, antialias: true, alpha: true, stencil: true });
    this.renderer.localClippingEnabled = true;
    this.scene = new Scene();
    this.camera = new PerspectiveCamera(24, 1, 0.001, 100); // the angle of view of the thumbnails
    this.flat = new OrthographicCamera();
    this.between = new PerspectiveCamera(); // on the way from one projection to the other
    for (const camera of [this.camera, this.flat, this.between]) camera.layers.enable(LINES);
    this.pace = new Pace();
    this.flatness = 0; // 0: perspective, 1: orthographic
    this.rig = new Rig(this.camera);
    const key = new DirectionalLight(0xffffff, 2.5), fill = new DirectionalLight(0xffffff, 0.8);
    key.position.set(-0.7, 1.4, 0.6);
    fill.position.set(1, -0.4, 0.4);
    key.target.position.z = fill.target.position.z = -3; // light falls mostly along the view
    this.lamps = new Group().add(key, fill, key.target, fill.target); // they move with the viewer, so no side is ever black
    this.scene.add(this.lamps, new HemisphereLight(0xffffff, 0x8f98a4, 1.15), new AmbientLight(0xffffff, 0.35));
    this.plane = new Plane(new Vector3(-1, 0, 0), 1);
    this.model = null;
    this.serial = 0;
    this.listen();
    new ResizeObserver(() => this.resize()).observe(canvas.parentElement);
  }

  /* `data`: the GLB file. Shows the whole model at once, without any movement. Returns false if another model was
     requested meanwhile. */
  async load(data, parallel) {
    const serial = ++this.serial;
    this.clear();
    const { scene: model } = await new GLTFLoader().parseAsync(await data, "");
    if (serial !== this.serial) {
      dispose(model);
      return false;
    }
    // Scale to a size of 1 around the origin: a screw and a building then behave the same
    model.updateMatrixWorld(true);
    const box = new Box3().setFromObject(model);
    const extent = box.getSize(new Vector3()), scale = 1 / (extent.length() || 1);
    model.scale.multiplyScalar(scale);
    model.position.copy(box.getCenter(new Vector3())).multiplyScalar(-scale);
    model.updateMatrixWorld(true);
    this.half = extent.multiplyScalar(scale / 2);
    this.triangles = 0;
    this.meshes = [];
    this.edges = null; // the real edges, which only STEP files have
    this.drawn = {}; // the kinds of lines made so far
    model.traverse((o) => {
      if (o.isMesh) {
        this.meshes.push(o);
        this.triangles += (o.geometry.index?.count ?? o.geometry.attributes.position.count) / 3;
        o.material = surface(o);
      } else if (o.isLineSegments) {
        this.edges = o;
        o.material.visible = false; // only their points are used, see strokes()
      } else if (o.isPoints) {
        o.material = dots(o);
        o.layers.set(LINES);
      }
    });
    this.pace.reset();
    this.points = sample(model);
    this.outermost = (measure, seen) => outermost(model, measure, seen);
    this.rig.middle.copy(axisOf(model));
    this.model = model;
    this.scene.add(model);
    this.resize();
    this.rig.level = prefs.orbit === "turntable";
    this.rig.parallel = parallel;
    this.flatness = parallel ? 1 : 0;
    this.rig.jump(this.rig.fitAll(standing("iso"), this.points, this.outermost, covered(this.canvas.parentElement)));
    this.draw();
    return true;
  }

  get canOutline() {
    return Boolean(this.edges) || (!this.model?.userData.scan && this.triangles > 0 && this.triangles <= EDGE_LIMIT);
  }

  /* ---- style ---- */

  /* `name`: one of STYLES. `small`: as in a thumbnail, where the triangles of a mesh would be too much */
  style(name, small = false) {
    this.look = STYLES[name];
    this.isSmall = small;
    if (!this.model) return;
    const { shaded, front, through } = this.look, wanted = new Set();
    // A CAD wireframe is made of edges and the contours of round faces; a mesh has only its triangles to show
    if (this.edges) {
      if (front) wanted.add("edges");
      if (front && !(shaded && small)) wanted.add("contours"); // a shaded thumbnail has none
    } else if (front) {
      if (!shaded && !small) wanted.add("triangles");
      else if (this.canOutline) wanted.add("corners");
      if (shaded ? this.canOutline && !small : small) wanted.add("contours");
    }
    for (const kind of wanted) this.drawn[kind] ??= this.makeLines(kind);
    for (const [kind, all] of Object.entries(this.drawn)) for (const line of all) this.paint(line, wanted.has(kind));
    for (const mesh of this.meshes) {
      mesh.material.visible = !through;
      mesh.material.colorWrite = Boolean(shaded); // an unseen surface still covers the edges behind it
    }
    this.slice(this.cutAxis, this.cutAt);
  }

  makeLines(kind) {
    if (kind === "edges") return [withHidden(attach(this.edges, strokes(this.edges.geometry.attributes.position.array)))];
    if (kind === "contours") return this.makeContours();
    return this.meshes.map((mesh) => {
      if (kind === "triangles") return withHidden(attach(mesh, new Mesh(mesh.geometry, new MeshBasicMaterial({ wireframe: true }))));
      return withHidden(attach(mesh, strokes(new EdgesGeometry(mesh.geometry, 30).attributes.position.array)));
    }).filter(Boolean);
  }

  /* A pipe has no edges along its sides, so its outer contour has to be there in a model of any size. Therefore large faces
     come first, and the tiny ones of a screw are left out while they are only a few pixels large. */
  makeContours() {
    const shapes = new Map(); // equal parts share one
    for (const { geometry, matrixWorld } of this.meshes) {
      const scale = matrixWorld.getMaxScaleOnAxis(), shape = shapes.get(geometry);
      if (shape) shape.scale = Math.max(shape.scale, scale);
      else shapes.set(geometry, { scale, faces: roundFaces(geometry) });
    }
    const all = [...shapes.values()].filter((s) => s.faces), least = smallest(all.map((s) => [s.faces, s.scale]), CONTOUR_LIMIT);
    for (const [geometry, shape] of shapes) {
      const found = shape.faces && curved(geometry, shape.faces, largest(shape.faces, least / shape.scale));
      if (!found) continue;
      geometry.computeBoundingSphere();
      shape.lines = strips(found, CONTOUR);
      shape.lines.geometry.boundingSphere = geometry.boundingSphere;
    }
    return this.meshes.map((mesh) => {
      const { lines, faces, scale } = shapes.get(mesh.geometry);
      if (!lines) return null;
      const both = withHidden(attach(mesh, new Mesh(lines.geometry, lines.material.clone())));
      Object.assign(both.front.material.uniforms, screenOf());
      const count = lines.geometry.instanceCount;
      for (const line of [both.front, both.back]) {
        line.frustumCulled = true;
        line.onBeforeRender = (renderer, scene, camera) => {
          const pixels = sizeOnScreen(line, camera) * scale;
          lines.geometry.instanceCount = Math.min(count, largest(faces, SMALLEST * screen.width.value / pixels));
        };
      }
      return both;
    }).filter(Boolean); // an STL file has no normals, so nothing says what is round
  }

  /* On the dark background the dark lines around a shaded model are lost, so its outermost line is light there.
     A thumbnail has no such line, and very dark parts have light lines anyway. */
  get hasRim() {
    return Boolean(this.model && this.look?.shaded && this.look.front && !this.isSmall && !this.dim && isDark() && prefs.rim);
  }

  /* How strong the soft shadows are. Points and wireframes have none, and neither has a thumbnail. */
  get shadows() {
    return this.model && !this.chosen && this.look?.shaded && !this.isSmall && this.meshes.length && prefs.occlusion ? prefs.occlusionStrength / 100 : 0;
  }

  paint({ front, back }, on) {
    const color = !isDark() ? LINE : !this.look.shaded ? LIGHT_LINE : this.dim ? DIM_LINE : LINE;
    front.visible = on;
    back.visible = on && Boolean(this.look.back);
    for (const { material } of [front, back]) (material.color ?? material.uniforms.color.value).set(color);
  }

  /* ---- section cut ---- */

  /* Hide everything beyond a plane. axis: x, y, z or null; at: 0 to 1 along the model */
  cut(axis, at = 0.5) {
    if (this.chosen) this.chosen = [axis, at]; // it is still being built up
    else this.slice(axis, at);
  }

  /* Only the part up to a height, from 0 to 1, while a model that was just loaded is built up. null: all of it, or the
     section cut that was chosen */
  build(at) {
    if (!this.model) return;
    if (at === null) {
      const chosen = this.chosen;
      this.chosen = null;
      return chosen && this.slice(...chosen);
    }
    if (!this.chosen) {
      this.chosen = [this.cutAxis, this.cutAt];
      this.pace.reset(); // the soft shadows come at the end, and fade in as always
      this.slice("z", at);
    } else {
      this.cutAt = at;
      this.place();
      this.draw();
    }
    this.outdated = this.triangles <= BUILD_LINES;
  }

  slice(axis, at) {
    this.cutAxis = axis;
    this.cutAt = at;
    if (!this.model) return;
    if (axis) {
      this.plane.normal.set(axis === "x" ? -1 : 0, axis === "y" ? 1 : 0, axis === "z" ? -1 : 0);
      this.caps ??= this.makeCaps();
      this.place();
      for (const cap of this.caps) cap.quaternion.setFromUnitVectors(new Vector3(0, 0, 1), this.plane.normal);
    }
    const filled = Boolean(axis) && !this.look?.through;
    for (const o of [...this.caps ?? [], ...this.counters ?? []]) o.visible = filled;
    for (const cap of this.caps ?? []) cap.material.colorWrite = Boolean(this.look?.shaded);
    this.model.traverse((o) => { if (o.material) o.material.clippingPlanes = axis ? [this.plane] : null; });
    this.outdated = true;
    this.draw();
  }

  /* The plane at its place along the model, and the faces that fill the cut */
  place() {
    const half = this.half[this.cutAxis] * 1.001;
    // The tiny shift keeps the plane off faces that lie exactly in the middle
    this.plane.constant = 2 * half * this.cutAt - half + 1.3e-5;
    for (const cap of this.caps) cap.position.copy(this.plane.normal).multiplyScalar(-this.plane.constant);
  }

  /* Fill the cut: count, for each pixel, how often the view passes in and out of the part behind the plane. Where the
     count is not zero, the plane lies inside the part, and a flat face is drawn there. */
  makeCaps() {
    this.counters = [];
    const closed = this.meshes.filter((m) => isClosed(m.geometry)), caps = [], each = closed.length <= OWN_CAP_LIMIT;
    closed.forEach((mesh, i) => {
      const order = each ? i + 1 : 1;
      for (const [side, op] of [[BackSide, IncrementWrapStencilOp], [FrontSide, DecrementWrapStencilOp]]) {
        const counter = attach(mesh, new Mesh(mesh.geometry, new MeshBasicMaterial({
          side, depthWrite: false, depthTest: false, colorWrite: false, stencilWrite: true, stencilFunc: AlwaysStencilFunc,
          stencilFail: op, stencilZFail: op, stencilZPass: op, allowOverride: false,
        })));
        counter.renderOrder = order;
        this.counters.push(counter);
      }
      if (!each && i) return;
      const cap = new Mesh(new PlaneGeometry(2, 2), new MeshStandardMaterial({
        color: mesh.material.vertexColors || !each ? 0x9aa9ba : mesh.material.color, metalness: 0.05, roughness: 0.8, side: DoubleSide,
        polygonOffset: true, polygonOffsetFactor: 1.5, polygonOffsetUnits: 4, stencilWrite: true, stencilRef: 0,
        stencilFunc: NotEqualStencilFunc, stencilFail: ReplaceStencilOp, stencilZFail: ReplaceStencilOp, stencilZPass: ReplaceStencilOp, allowOverride: false,
      }));
      cap.material.onBeforeCompile = (shader) => {
        hatch(shader);
        shadowed(shader);
      };
      cap.renderOrder = order + 0.5;
      cap.onAfterRender = (renderer) => renderer.clearStencil();
      this.scene.add(cap);
      caps.push(cap);
    });
    return caps;
  }

  outlineCut() {
    this.outdated = false;
    for (const line of this.rim ? [this.rim.front, this.rim.back] : []) {
      line.removeFromParent();
      dispose(line);
    }
    this.rim = null;
    if (!this.cutAxis || !this.meshes.length || this.triangles > SECTION_LIMIT) return;
    const line = strokes(section(this.meshes, this.plane));
    line.renderOrder = 1e4;
    this.scene.add(line);
    this.rim = withHidden(line);
    this.paint(this.rim, true);
  }

  /* ---- looking around ---- */

  go(place, ms) {
    if (calm.matches) this.rig.jump(place);
    else this.rig.fly(place, ms);
    this.draw();
  }

  /* Free or on the turntable, as chosen in the settings. A leaning model straightens up. */
  orbit() {
    const { rig } = this, was = rig.level;
    rig.level = prefs.orbit === "turntable";
    if (this.model && rig.level && !was && !rig.flight) this.go(rig.levelled);
  }

  project(parallel) {
    this.rig.parallel = parallel;
    this.draw();
  }

  /* The place that shows the whole model, and while it turns by itself, the whole model all the way round */
  framing(turned) {
    const { rig } = this, share = covered(this.canvas.parentElement);
    return rig.spin ? rig.fit(turned, rig.swept(this.points), share) : rig.fitAll(turned, this.points, this.outermost, share);
  }

  /* Turn steadily until `seconds`, the time for a whole turn, is 0. If the whole model is in sight, it stays in sight all
     the way round. */
  spin(seconds) {
    if (!this.model) return;
    const { rig } = this, starts = seconds && !rig.spin && this.isWhole;
    rig.spin = seconds ? 2 * Math.PI / seconds : 0;
    if (starts) this.go(this.framing(rig.turned.clone()), 450);
    this.draw();
  }

  view(name, ms) {
    if (this.model) this.go(this.framing(standing(name)), ms);
  }

  /* Back to how the thumbnail shows it, while the view closes */
  leave(look, ms) {
    this.chosen = null;
    this.rig.spin = 0;
    this.cut(null);
    this.style(look !== "solid" && !this.canOutline ? "solid" : look, true);
    this.rig.parallel = false;
    this.view("iso", ms);
  }

  /* Show the whole model without turning it. `aspect`: of the view as it will be */
  fit({ aspect = this.camera.aspect, ms } = {}) {
    if (this.model) this.go(this.whole(aspect), ms);
  }

  whole(aspect) {
    const { camera, rig } = this, before = camera.aspect;
    camera.aspect = aspect;
    const place = this.framing(rig.turned.clone());
    camera.aspect = before;
    return place;
  }

  /* Whether it shows just the whole model, so nobody has moved or zoomed it */
  get isWhole() {
    const { rig } = this, fitted = this.whole(this.camera.aspect);
    return !rig.flight && Math.abs(rig.distance / fitted.distance - 1) < 0.002 && rig.target.distanceTo(fitted.target) < 0.002;
  }

  /* Pixels on the view cube, which is small: a drag across it turns by more than the same drag in the view */
  turn(dx, dy) {
    if (!this.model) return;
    this.rig.turn(dx * 2.5, dy * 2.5, this.rig.upsideDown);
    this.draw();
  }

  /* Movement of the 3D mouse, see src-tauri/src/space_mouse.rs */
  push(axes) {
    if (!this.model) return;
    this.rig.speed = { move: prefs.moveSpeed / 100, turn: prefs.turnSpeed / 100 };
    this.rig.push(axes);
    this.pushed = performance.now();
    this.draw();
  }

  /* 3Dconnexion's own program may turn the same movement into scrolling, which must not count twice */
  get pushing() {
    return Boolean(this.rig.space) || performance.now() - (this.pushed ?? -1e9) < 400;
  }

  listen() {
    const { canvas, rig } = this;
    let drag = null;
    const zoom = (factor, x, y) => {
      const box = canvas.getBoundingClientRect();
      rig.zoom(factor, ((x - box.x) / box.width) * 2 - 1, 1 - ((y - box.y) / box.height) * 2);
    };
    const fingers = pair(canvas, {
      begin() { drag = null; },
      change: (dx, dy, closer, x, y) => {
        rig.move(dx, dy, canvas.clientHeight);
        zoom(closer, x, y);
        this.draw();
      },
    });
    canvas.addEventListener("pointerdown", (e) => {
      if (drag || fingers.busy) return;
      canvas.setPointerCapture(e.pointerId);
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY, move: e.button !== 0 || e.shiftKey, flipped: rig.upsideDown, pivot: rig.pivot() };
      rig.flight = null;
      rig.held = true;
    });
    canvas.addEventListener("pointermove", (e) => {
      if (e.pointerId !== drag?.id) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      Object.assign(drag, { x: e.clientX, y: e.clientY });
      if (drag.move) rig.move(dx, dy, canvas.clientHeight);
      else rig.turn(dx, dy, drag.flipped, drag.pivot);
      this.draw();
    });
    for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) canvas.addEventListener(end, (e) => {
      if (e.pointerId === drag?.id) drag = null;
      if (drag || fingers.busy || !rig.held) return;
      rig.held = false;
      this.draw();
    });
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("wheel", (e) => {
      e.preventDefault();
      if (this.pushing) return;
      const pixels = e.deltaY * [1, 33, 400][e.deltaMode];
      if (isDrag(e)) rig.move(-e.deltaX, -e.deltaY, canvas.clientHeight);
      else zoom(Math.exp(Math.max(-240, Math.min(240, pixels)) * (e.ctrlKey ? 0.01 : 0.0016)), e.clientX, e.clientY);
      this.draw();
    }, { passive: false });
  }

  resize() {
    const { clientWidth: w, clientHeight: h } = this.canvas.parentElement;
    if (!w || !h) return;
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 4));
    this.renderer.setSize(w, h, false);
    this.renderer.getDrawingBufferSize(screen.size.value);
    screen.width.value = Math.max(1.5, 1.1 * this.renderer.getPixelRatio()); // thinner lines shimmer when they move
    this.camera.aspect = w / h;
    this.render(performance.now()); // at once, because the new size has emptied the canvas
  }

  /* Draw once per frame at most, and only when something changed, so an open model does not keep the GPU busy */
  draw() {
    const asked = performance.now();
    this.waiting ??= requestAnimationFrame((now) => {
      this.waiting = null;
      this.pace.measure(performance.now() - asked);
      this.render(now);
    });
  }

  render(now) {
    const flattening = this.flatten(now), more = this.rig.step(now) || flattening;
    this.rig.apply();
    if (this.outdated) this.outlineCut();
    const camera = this.aim(), wait = this.shade(now, camera);
    this.renderer.render(this.scene, camera);
    if (this.hasRim) (this.rimLight ??= new RimLight()).draw(this.renderer);
    this.onturn?.(this.rig.axis(1, 0, 0), this.rig.axis(0, 1, 0), this.rig.axis(0, 0, 1));
    clearTimeout(this.resting);
    if (more || wait === 0) this.draw();
    else if (wait) this.resting = setTimeout(() => this.draw(), wait);
  }

  /* The soft shadows for this picture, see occlusion.js. Returns ms until they need another one, or null */
  shade(now, camera) {
    const { position: p, quaternion: q, projectionMatrix: { elements: e } } = camera;
    const wait = this.pace.step(now, this.shadows, [...p, ...q, e[0], e[5], this.cutAxis, this.cutAt].join(), calm.matches);
    if (!this.pace.strength) Occlusion.none();
    else {
      camera.updateMatrixWorld();
      (this.occlusion ??= new Occlusion()).prepare(this.renderer, this.scene, camera, {
        half: this.rig.distance * this.rig.slope, planes: this.cutAxis ? [this.plane] : null, strength: this.pace.strength,
      });
    }
    return wait;
  }

  /* Glide to the chosen projection. Returns whether there is more to come. */
  flatten(now) {
    const goal = this.rig.parallel ? 1 : 0, passed = Math.min(50, now - (this.flattened ?? now));
    if (this.flatness !== goal) {
      const step = calm.matches ? 1 : passed / 300;
      this.flatness = goal ? Math.min(1, this.flatness + step) : Math.max(0, this.flatness - step);
    }
    const more = this.flatness !== goal;
    this.flattened = more ? now : undefined;
    return more;
  }

  /* The camera for the chosen projection. Near and far enclose the model tightly, for exact depths. */
  aim() {
    const { camera, flat, between, rig, flatness } = this;
    this.lamps.position.copy(camera.position);
    this.lamps.quaternion.copy(camera.quaternion);
    if (flatness === 1) {
      const high = rig.distance * rig.slope, back = rig.axis(0, 0, 1);
      flat.quaternion.copy(rig.turned);
      flat.position.copy(rig.target).addScaledVector(back, 3 - rig.target.dot(back)); // 3 in front of the model's middle
      Object.assign(flat, { left: -high * camera.aspect, right: high * camera.aspect, top: high, bottom: -high, near: 2.4, far: 3.6 });
      flat.updateProjectionMatrix();
      return flat;
    }
    // On the way, the camera backs off while its angle narrows, so the model keeps its size
    const seen = flatness ? between : camera;
    if (flatness) {
      const narrow = 1 - 0.98 * flatness * flatness * (3 - 2 * flatness);
      between.fov = (Math.atan(rig.slope * narrow) * 360) / Math.PI;
      between.aspect = camera.aspect;
      between.quaternion.copy(rig.turned);
      between.position.copy(rig.target).addScaledVector(rig.axis(0, 0, 1), rig.distance / narrow);
    }
    const distance = seen.position.length();
    seen.near = Math.max(distance - 0.6, 0.0005);
    seen.far = distance + 0.6;
    seen.updateProjectionMatrix();
    return seen;
  }

  clear() {
    this.chosen = null;
    this.cutAxis = null;
    for (const o of [this.model, this.rim?.front, this.rim?.back, ...this.caps ?? []]) {
      if (!o) continue;
      this.scene.remove(o);
      dispose(o);
    }
    this.model = this.rim = this.caps = this.counters = this.edges = null;
    this.drawn = {};
    this.meshes = [];
    this.rig.flight = this.rig.space = null;
    this.rig.spin = this.rig.spinning = 0;
    this.rig.held = false;
    this.draw();
  }

  close() {
    this.serial++;
    this.clear();
  }
}

/* Draws a light line around the model in the finished picture, half on its border and half on the background next to it. It
   works on the pixels, so it is the same for exact models and for meshes, and costs the same for a screw and a car.
   Around each small opening of a grille such a line would be too much. So an opening gets the line only if a
   circle fits into it somewhere. That is found in a coarse copy of the picture. */
/* The radius of that circle as a share of the height, for a choice from 0 to 100% in the settings. At 100% every opening
   gets the line. */
export const roomFor = (detail) => (detail >= 100 ? 0 : 0.035 * (detail < 50 ? 4 : 24) ** ((50 - detail) / 50));
const CELLS = [171, 420]; // the height of the coarse copy in points: finer for smaller circles, within these limits
const ROUNDS = 8; // how often the answer is passed on through an opening, 16 points at a time

class RimLight {
  constructor() {
    const pass = (uniforms, main, more = {}) => new ShaderMaterial({
      uniforms, depthTest: false, depthWrite: false, ...more,
      vertexShader: "void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }",
      fragmentShader: main,
    });
    this.picture = { value: null };
    this.room = { value: null };
    this.circle = { value: 0 };
    this.halfWide = { value: 0 };
    this.cells = { value: new Vector2() };
    const { picture, room, circle, halfWide, cells } = this;
    // Where the model is. A thin bar must not get lost, so what covers a part of a point covers all of it
    this.shrink = pass({ picture, cells }, `
      uniform sampler2D picture;
      uniform vec2 cells;
      void main() {
        float most = 0.0;
        for (int x = 0; x < 4; x++) for (int y = 0; y < 4; y++) {
          most = max(most, texture2D(picture, (floor(gl_FragCoord.xy) + (vec2(x, y) + 0.5) / 4.0) / cells).a);
        }
        gl_FragColor = vec4(most, 0.0, 0.0, 1.0);
      }`);
    // How far the model is, to the left or right
    this.across = pass({ room, circle, cells }, `
      uniform sampler2D room;
      uniform vec2 cells;
      uniform float circle;
      void main() {
        ivec2 at = ivec2(gl_FragCoord.xy);
        int reach = int(ceil(1.2 * circle)), near = reach + 1, end = int(cells.x);
        for (int x = 0; x <= reach && near > reach; x++) {
          if (at.x >= x && texelFetch(room, at - ivec2(x, 0), 0).r > 0.5) near = x;
          if (at.x + x < end && texelFetch(room, at + ivec2(x, 0), 0).r > 0.5) near = x;
        }
        gl_FragColor = vec4(float(near) / 255.0, 0.0, 0.0, 1.0);
      }`);
    // Whether a circle around this point is free, softly, so that nothing jumps while the model turns
    this.measure = pass({ room, circle, cells }, `
      uniform sampler2D room;
      uniform vec2 cells;
      uniform float circle;
      void main() {
        ivec2 at = ivec2(gl_FragCoord.xy);
        int reach = int(ceil(1.2 * circle)), end = int(cells.y);
        float near = float(reach + 1);
        for (int y = -reach; y <= reach; y++) {
          if (at.y + y < 0 || at.y + y >= end) continue;
          near = min(near, length(vec2(round(texelFetch(room, at + ivec2(0, y), 0).r * 255.0), y)));
        }
        gl_FragColor = near < 0.5 ? vec4(1.0, 0.0, 0.0, 1.0) : vec4(0.0, smoothstep(0.8 * circle, 1.2 * circle, near), 0.0, 1.0);
      }`);
    // Passes the answer on through the whole opening, so that its border gets one even line
    this.spread = pass({ room, cells }, `
      uniform sampler2D room;
      uniform vec2 cells;
      void main() {
        ivec2 at = ivec2(gl_FragCoord.xy), end = ivec2(cells);
        vec2 here = texelFetch(room, at, 0).rg;
        for (int i = 0; i < 9 && here.r < 0.5 && here.g < 0.99; i++) {
          ivec2 way = ivec2(i % 3, i / 3) - 1;
          if (way == ivec2(0)) continue;
          for (int far = 1; far <= 16; far++) {
            ivec2 there = at + way * far;
            if (any(lessThan(there, ivec2(0))) || any(greaterThanEqual(there, end))) break;
            vec2 found = texelFetch(room, there, 0).rg;
            if (found.r > 0.5) break;
            here.g = max(here.g, found.g);
          }
        }
        gl_FragColor = vec4(here, 0.0, 1.0);
      }`);
    this.line = pass({ picture, room, circle, cells, ...screenOf(), halfWide, color: { value: new Color(LIGHT_LINE) } }, `
      uniform sampler2D picture, room;
      uniform vec2 size, cells;
      uniform float width, halfWide, circle;
      uniform vec3 color;
      void main() {
        vec2 at = gl_FragCoord.xy, outward = vec2(0.0);
        float least = texture2D(picture, at / size).a, most = least;
        for (int i = 0; i < 12; i++) {
          float angle = float(i) * 0.5235988;
          vec2 way = vec2(cos(angle), sin(angle));
          vec2 there = clamp(at + halfWide * width * way, vec2(0.5), size - 0.5); // the end of the picture is no border
          float covered = texture2D(picture, there / size).a;
          least = min(least, covered);
          most = max(most, covered);
          outward -= way * covered;
        }
        if (most == least) discard;
        outward = length(outward) > 0.01 ? normalize(outward) : vec2(0.0);
        float open = 1.0;
        if (circle > 0.0) {
          // The nearest points of the coarse copy outside the model know about this opening
          vec2 found = vec2(1.0, 0.0);
          for (int i = 0; i < 3 && found.r > 0.7; i++) {
            found = vec2(0.0);
            for (int turn = -2; turn <= 2; turn++) {
              float angle = float(turn) * 0.5;
              vec2 way = mat2(cos(angle), sin(angle), -sin(angle), cos(angle)) * outward;
              found += texture2D(room, at / size + way * (0.75 + 0.5 * float(i)) / cells).rg / 5.0;
            }
          }
          if (found.r > 0.95) discard;
          open = found.g / (1.0 - found.r);
        }
        gl_FragColor = vec4(color, (most - least) * open);
        #include <colorspace_fragment>
        gl_FragColor.rgb *= gl_FragColor.a;
      }`, { transparent: true, premultipliedAlpha: true });
    this.sheet = new Mesh(new PlaneGeometry(2, 2));
    this.sheet.frustumCulled = false;
    this.scene = new Scene().add(this.sheet);
    this.camera = new OrthographicCamera();
  }

  resize(x, y, high) {
    for (const old of [this.picture.value, ...this.targets ?? []]) old?.dispose();
    this.picture.value = new FramebufferTexture(x, y);
    this.picture.value.minFilter = this.picture.value.magFilter = LinearFilter;
    const wide = Math.max(1, Math.round((high * x) / y));
    this.cells.value.set(wide, high);
    this.targets = [0, 1].map(() => new WebGLRenderTarget(wide, high, { depthBuffer: false }));
  }

  draw(renderer) {
    const { x, y } = screen.size.value, { picture, sheet, room, circle } = this;
    const share = roomFor(prefs.rimDetail), high = Math.round(Math.min(CELLS[1], Math.max(CELLS[0], 6 / (share || 1))));
    if (picture.value?.image.width !== x || picture.value.image.height !== y || this.cells.value.y !== high) this.resize(x, y, high);
    this.halfWide.value = (RIM / 2) * (prefs.rimWidth / 100);
    circle.value = share * high;
    const run = (material, target) => {
      sheet.material = material;
      renderer.setRenderTarget(target);
      renderer.render(this.scene, this.camera);
    };
    renderer.copyFramebufferToTexture(picture.value);
    renderer.autoClear = false;
    if (circle.value > 0) {
      let [to, from] = this.targets;
      for (const step of [this.shrink, this.across, this.measure, ...Array(ROUNDS).fill(this.spread)]) {
        run(step, to);
        room.value = to.texture;
        [from, to] = [to, from];
      }
    }
    run(this.line, null);
    renderer.autoClear = true;
  }
}

/* Fine diagonal lines on a cut face, as in a drawing, so that it is not mistaken for a real face of the part */
function hatch(shader) {
  shader.fragmentShader = shader.fragmentShader.replace("#include <opaque_fragment>", `
    float stripe = abs(fract((gl_FragCoord.x + gl_FragCoord.y) / ${(11 * devicePixelRatio).toFixed(1)}) - 0.5);
    outgoingLight *= 1.0 - 0.3 * smoothstep(0.4, 0.46, stripe);
    #include <opaque_fragment>`);
}

function attach(mesh, child) {
  mesh.add(child);
  child.updateMatrixWorld(true);
  return child;
}

/* Lines between pairs of points. The graphics card's own lines are one pixel wide, which makes them shimmer. */
function strokes(points) {
  const from = new Float32Array(points.length / 2), to = new Float32Array(points.length / 2);
  for (let i = 0; i < points.length; i += 6) for (let k = 0; k < 3; k++) {
    from[i / 2 + k] = points[i + k];
    to[i / 2 + k] = points[i + 3 + k];
  }
  return strips({ from, to }, STRAIGHT);
}

/* One narrow strip for each entry in the lists. x says which end of the line, y which side. */
function strips(lists, path) {
  const geometry = new InstancedBufferGeometry();
  geometry.setAttribute("position", new BufferAttribute(new Float32Array([0, -1, 0, 1, -1, 0, 1, 1, 0, 0, 1, 0]), 3));
  geometry.setIndex([0, 1, 2, 0, 2, 3]);
  for (const [name, list] of Object.entries(lists)) geometry.setAttribute(name, new InstancedBufferAttribute(list, 3));
  geometry.instanceCount = Object.values(lists)[0].length / 3;
  const line = new Mesh(geometry, lineMaterial(path));
  line.frustumCulled = false; // its real extent is known only to the graphics card
  return line;
}

/* How many pixels a length of 1 has on the screen, where the thing is nearest to the camera */
const centre = new Vector3();
function sizeOnScreen(line, camera) {
  const { center, radius } = line.geometry.boundingSphere, flat = (camera.projectionMatrix.elements[5] * screen.size.value.y) / 2;
  if (camera.isOrthographicCamera) return flat;
  const depth = -centre.copy(center).applyMatrix4(line.matrixWorld).applyMatrix4(camera.matrixWorldInverse).z - radius * line.matrixWorld.getMaxScaleOnAxis();
  return flat / Math.max(depth, camera.near);
}

/* A second copy of the lines that shows only where something covers them, and paler */
function withHidden(front) {
  const back = new Mesh(front.geometry, front.material.clone());
  Object.assign(back.material, { depthFunc: GreaterDepth, depthWrite: false, transparent: true, opacity: PALE });
  // Where pale lines overlap, only the first one is drawn: together they would look brighter
  Object.assign(back.material, { stencilWrite: true, stencilRef: 1, stencilFunc: NotEqualStencilFunc, stencilZPass: ReplaceStencilOp });
  if (back.material.uniforms) Object.assign(back.material.uniforms, screenOf(), { opacity: { value: PALE } }); // the copy must follow the screen too
  back.renderOrder = HIDDEN_ORDER;
  back.position.copy(front.position);
  back.quaternion.copy(front.quaternion);
  back.scale.copy(front.scale);
  back.frustumCulled = front.frustumCulled;
  front.parent.add(back);
  for (const line of [front, back]) line.layers.set(LINES);
  back.updateMatrixWorld(true);
  return { front, back };
}

const screenOf = () => ({ size: screen.size, width: screen.width });

/* What a strip follows: a function that gives the two ends as seen from the camera, or false if there is no line */
const STRAIGHT = `
  attribute vec3 from, to;
  bool ends(out vec3 a, out vec3 b) {
    a = place(from);
    b = place(to);
    return true;
  }`;

/* The line on which a curved face turns away from the camera, see curved() */
const CONTOUR = `
  attribute vec3 p0, p1, p2, n0, n1, n2;
  float facing(vec3 p, vec3 n) { return isOrthographic ? n.z : -dot(p, n); }
  // Where the surface between a and b is seen edge-on. The second half moves the point from the flat triangle out to the round face.
  vec3 turning(vec3 a, vec3 na, float fa, vec3 b, vec3 nb, float fb) {
    float t = fa / (fa - fb);
    vec3 q = mix(a, b, t);
    return q - 0.5 * mix(dot(q - a, na) * na, dot(q - b, nb) * nb, t);
  }
  bool ends(out vec3 one, out vec3 two) {
    outward = normalize(normalMatrix * (n0 + n1 + n2));
    vec3 a = place(p0), b = place(p1), c = place(p2);
    vec3 na = normalize(normalMatrix * n0), nb = normalize(normalMatrix * n1), nc = normalize(normalMatrix * n2);
    float fa = facing(a, na), fb = facing(b, nb), fc = facing(c, nc);
    bool ab = (fa >= 0.0) != (fb >= 0.0), bc = (fb >= 0.0) != (fc >= 0.0), ca = (fc >= 0.0) != (fa >= 0.0);
    if (!ab && !bc) return false; // the line crosses two sides of a triangle, or none
    one = ab ? turning(a, na, fa, b, nb, fb) : turning(b, nb, fb, c, nc, fc);
    two = ca ? turning(c, nc, fc, a, na, fa) : turning(b, nb, fb, c, nc, fc);
    return true;
  }`;

function lineMaterial(path) {
  return new ShaderMaterial({
    uniforms: { ...screenOf(), color: { value: new Color() }, opacity: { value: 1 } }, clipping: true, side: DoubleSide,
    vertexShader: `
      uniform vec2 size;
      uniform float width;
      #include <clipping_planes_pars_vertex>
      vec3 outward = vec3(0.0); // away from the surface, for a contour
      vec3 place(vec3 p) { return (modelViewMatrix * vec4(p, 1.0)).xyz; }
      ${path}
      void main() {
        vec3 a, b;
        gl_Position = vec4(0.0, 0.0, 2.0, 1.0); // out of sight
        vec4 mvPosition = vec4(0.0, 0.0, 0.0, 1.0);
        if (ends(a, b)) {
          if (!isOrthographic) { // what is behind the camera has no place on the screen
            float near = projectionMatrix[3][2] / (1.0 - projectionMatrix[2][2]) * 1.0001;
            if (a.z > near && b.z < near) a = mix(b, a, (near - b.z) / (a.z - b.z));
            else if (b.z > near && a.z < near) b = mix(a, b, (near - a.z) / (b.z - a.z));
          }
          vec4 from2 = projectionMatrix * vec4(a, 1.0), to2 = projectionMatrix * vec4(b, 1.0);
          if (from2.w > 0.0 && to2.w > 0.0) {
            bool first = position.x < 0.5;
            vec2 along = (to2.xy / to2.w - from2.xy / from2.w) * size;
            along = length(along) > 1e-4 ? normalize(along) : vec2(1.0, 0.0);
            // The round surface next to a contour rises steeply and would hide half of it, so it lies mostly outside
            vec2 across = vec2(-along.y, along.x);
            float out2 = clamp(4.0 * dot(across, outward.xy), -1.0, 1.0) * 0.6;
            vec2 shift = across * (position.y + out2) + along * (first ? -0.5 : 0.5); // half as long at the ends, to close corners
            mvPosition.xyz = first ? a : b;
            gl_Position = first ? from2 : to2;
            gl_Position.xy += shift * width / size * gl_Position.w;
          }
        }
        #include <clipping_planes_vertex>
      }`,
    fragmentShader: `
      uniform vec3 color;
      uniform float opacity;
      #include <clipping_planes_pars_fragment>
      void main() {
        #include <clipping_planes_fragment>
        gl_FragColor = vec4(color, opacity);
        #include <colorspace_fragment>
      }`,
  });
}

/* Whether a thing in the model is part of its shape. The lines that the viewer adds are strips, not places. */
const hasPoints = (o) => Boolean(o.geometry) && !o.isLineSegments && !o.geometry.isInstancedBufferGeometry;

/* Up to 20,000 points of the model in world space, to fit it into the window */
export function sample(model) {
  const all = [], out = [], v = new Vector3();
  model.traverse((o) => { if (hasPoints(o)) all.push(o); });
  const every = Math.max(1, Math.floor(all.reduce((n, o) => n + o.geometry.attributes.position.count, 0) / 20_000));
  for (const o of all) {
    const p = o.geometry.attributes.position;
    for (let i = 0; i < p.count; i += every) out.push(...v.fromBufferAttribute(p, i).applyMatrix4(o.matrixWorld).toArray());
  }
  return out;
}

/* The middle of the model as something that turns around an upright axis. The origin of a file says nothing about it, as it is
   often set anywhere. */
export function axisOf(model) {
  const all = [], v = new Vector3(), box = new Box3().setFromObject(model);
  model.traverse((o) => { if (hasPoints(o)) all.push(o); });
  const xyz = new Float32Array(3 * all.reduce((n, o) => n + o.geometry.attributes.position.count, 0));
  let at = 0;
  for (const { geometry: { attributes: { position: p } }, matrixWorld } of all) for (let i = 0; i < p.count; i++, at += 3) v.fromBufferAttribute(p, i).applyMatrix4(matrixWorld).toArray(xyz, at);
  const [x, y] = xyz.length ? middle(xyz) : [0, 0];
  return new Vector3(x, y, (box.min.z + box.max.z) / 2 || 0);
}

/* The outermost of all points on the four sides, as far as they lie outside of `seen` */
export function outermost(model, measure, seen) {
  const best = [...seen], found = [null, null, null, null], side = [0, 0];
  model.traverse((o) => {
    if (!hasPoints(o)) return;
    const p = o.geometry.attributes.position, m = o.matrixWorld.elements;
    for (let i = 0; i < p.count; i++) {
      const a = p.getX(i), b = p.getY(i), c = p.getZ(i);
      const x = m[0] * a + m[4] * b + m[8] * c + m[12], y = m[1] * a + m[5] * b + m[9] * c + m[13], z = m[2] * a + m[6] * b + m[10] * c + m[14];
      measure(x, y, z, side);
      if (side[0] > best[0]) { best[0] = side[0]; found[0] = [x, y, z]; }
      if (-side[0] > best[1]) { best[1] = -side[0]; found[1] = [x, y, z]; }
      if (side[1] > best[2]) { best[2] = side[1]; found[2] = [x, y, z]; }
      if (-side[1] > best[3]) { best[3] = -side[1]; found[3] = [x, y, z]; }
    }
  });
  return found.filter(Boolean).flat();
}

/* Points, shaded like a surface where the file says which way each one faces. When seen from near, they grow until they
   touch each other. */
function dots(points) {
  const { color, normal } = points.geometry.attributes, spacing = { value: 1.5 * (Number(points.userData.spacing) || 0) };
  const material = new PointsMaterial({ size: 2, sizeAttenuation: false, vertexColors: Boolean(color), color: color ? 0xffffff : normal ? 0x9aa9ba : 0x4b6584 });
  if (normal) material.onBeforeCompile = (shader) => {
    shader.uniforms.spacing = spacing;
    shader.vertexShader = shader.vertexShader
      .replace("void main() {", "uniform float spacing;\nvarying float vLight;\nvoid main() {")
      .replace("#include <logdepthbuf_vertex>", `gl_PointSize = clamp(spacing * length(modelViewMatrix[0].xyz) * projectionMatrix[1][1] * scale / gl_Position.w, size, max(size, 40.0));
        #include <logdepthbuf_vertex>`)
      .replace("#include <project_vertex>", `#include <project_vertex>
        vec3 n = normalize(normalMatrix * normal);
        if (n.z < 0.0) n = -n; // both sides of a surface look the same
        vLight = 0.3 + 0.95 * max(dot(n, normalize(vec3(0.3, 0.6, 0.75))), 0.0);`);
    shader.fragmentShader = shader.fragmentShader
      .replace("void main() {", "varying float vLight;\nvoid main() {")
      .replace("#include <color_fragment>", "#include <color_fragment>\ndiffuseColor.rgb *= vLight;");
  };
  return material;
}

function surface(mesh) {
  const old = [mesh.material].flat()[0], hasColors = Boolean(mesh.geometry.attributes.color);
  const color = new Color(0x9aa9ba), hsl = old?.color?.getHSL({}) ?? { s: 0 };
  if (hasColors) color.set(0xffffff);
  else if (old?.map || hsl.s > 0.06) color.copy(old.color); // plain greys are exporter defaults; use our own
  const material = new MeshStandardMaterial({
    color, map: old?.map ?? null, vertexColors: hasColors, flatShading: !mesh.geometry.attributes.normal,
    metalness: 0.05, roughness: 0.65, side: DoubleSide, polygonOffset: true, polygonOffsetFactor: 1.5, polygonOffsetUnits: 4,
  });
  material.onBeforeCompile = shadowed;
  return material;
}

export function dispose(root) {
  root.traverse((o) => {
    o.geometry?.dispose();
    for (const m of [o.material].flat()) {
      m?.map?.dispose();
      m?.dispose();
    }
  });
}
