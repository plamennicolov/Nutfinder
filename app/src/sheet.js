/* The flat view of PDF pages and drawings: move, zoom and turn pages. The service draws what is visible, always as sharp
   as the screen can show. */
import { pageUrl } from "./api.js";
import { isDrag, pair } from "./fingers.js";
import { turnedPages } from "./format.js";
import { covered } from "./viewer3d.js";

const NEAREST = 60; // times the size at which the whole page fits
const WAIT = 120; // ms without movement before the visible part is drawn again
const SPACE = { move: 2.2, zoom: 3 }; // of the 3D mouse, per second with the cap pushed as far as it goes

export class Sheet {
  constructor(element, onPage) {
    this.element = element;
    this.onPage = onPage;
    this.whole = element.appendChild(Object.assign(new Image(), { alt: "", draggable: false }));
    this.part = element.appendChild(Object.assign(new Image(), { alt: "", draggable: false, className: "part" }));
    this.stage = element.closest(".stage");
    this.pages = null;
    this.serial = 0;
    this.listen();
    new ResizeObserver(() => { if (this.pages) this.fit(); }).observe(this.stage);
  }

  /* Shows a page as a whole. `pages` are the sizes as shown, after the turn. Returns false if another file or page was requested meanwhile. */
  async show(file, pages, page = 0, ready = () => {}) {
    const serial = ++this.serial;
    const { width, height } = this.framed(pages[page]);
    const image = new Image();
    image.src = pageUrl(file, page, { turn: file.facts.turn, width: this.pixels(width, height) });
    await image.decode();
    if (serial !== this.serial) return false;
    Object.assign(this, { file, pages, page });
    ready();
    this.whole.src = image.src;
    this.fit(); // at once: the page may be moved from now on
    await this.whole.decode().catch(() => {});
    if (serial !== this.serial) return false;
    this.onPage?.(page, pages.length);
    return true;
  }

  turn(by) {
    const next = this.pages && this.page + by;
    if (this.pages?.[next]) return this.show(this.file, this.pages, next);
  }

  /* A quarter counter-clockwise, seen as a movement. `saved` resolves when the service knows about it. */
  async rotate(saved) {
    const { file, page, serial } = this, before = this.pages;
    this.pages = null; // nothing else moves the page meanwhile
    this.space = null;
    clearTimeout(this.timer);
    const pages = turnedPages(before, 1), to = this.framed(pages[page]), box = this.element.getBoundingClientRect();
    const stage = this.stage.getBoundingClientRect(), x = to.x - (box.x - stage.x + box.width / 2), y = to.y - (box.y - stage.y + box.height / 2);
    const turning = this.element.animate({ transform: ["none", `translate(${x}px, ${y}px) rotate(-90deg) scale(${to.height / box.width})`] },
      { duration: matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 240, easing: "cubic-bezier(.3, 0, .1, 1)", fill: "forwards" });
    try {
      await Promise.all([saved, turning.finished]);
      if (serial === this.serial) await this.show(file, pages, page, () => turning.cancel());
    } catch (e) {
      if (serial === this.serial) this.pages = before;
      throw e;
    } finally {
      turning.cancel();
    }
  }

  /* Size and place of the whole page, as place() in preview.js does it for the thumbnail */
  framed([w, h]) {
    const { clientWidth, clientHeight } = this.stage, room = clientHeight * (1 - covered(this.stage));
    const k = Math.min((0.9 * clientWidth) / w, (0.9 * room) / h);
    return { width: w * k, height: h * k, x: clientWidth / 2, y: room / 2 };
  }

  pixels(width, height) {
    const most = Math.sqrt(16e6 / (width * height)); // no more than 16 million in one picture
    return Math.max(1, Math.round(width * Math.min(devicePixelRatio, most)));
  }

  fit() {
    this.home = this.framed(this.pages[this.page]);
    Object.assign(this, { zoomed: 1, x: this.home.x, y: this.home.y });
    this.place();
  }

  /* x and y: the middle of the page */
  place() {
    const { home, zoomed, stage } = this, w = home.width * zoomed, h = home.height * zoomed;
    // Some of the page always stays in sight
    this.x = Math.min(stage.clientWidth - 60 + w / 2, Math.max(60 - w / 2, this.x));
    this.y = Math.min(stage.clientHeight - 60 + h / 2, Math.max(60 - h / 2, this.y));
    Object.assign(this.element.style, { width: `${w}px`, height: `${h}px`, left: `${this.x - w / 2}px`, top: `${this.y - h / 2}px` });
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.sharpen(), WAIT);
  }

  async sharpen() {
    if (!this.pages) return;
    const { stage, home, zoomed, serial } = this, w = home.width * zoomed, h = home.height * zoomed;
    if (zoomed <= 1.01) return void (this.part.hidden = true);
    const x0 = this.x - w / 2, y0 = this.y - h / 2, side = 0.15; // a little more than is visible
    const left = Math.max(0, (-x0 - side * stage.clientWidth) / w), top = Math.max(0, (-y0 - side * stage.clientHeight) / h);
    const right = Math.min(1, (stage.clientWidth * (1 + side) - x0) / w), bottom = Math.min(1, (stage.clientHeight * (1 + side) - y0) / h);
    const image = new Image(), mine = this.drawing = {};
    image.src = pageUrl(this.file, this.page, { turn: this.file.facts.turn, width: this.pixels((right - left) * w, (bottom - top) * h), left, top, right, bottom });
    try {
      await image.decode();
    } catch {
      return; // the page as a whole stays visible, only less sharp
    }
    if (serial !== this.serial || mine !== this.drawing) return;
    this.part.src = image.src;
    await this.part.decode().catch(() => {});
    const percent = (v) => `${v * 100}%`;
    Object.assign(this.part.style, { left: percent(left), top: percent(top), width: percent(right - left), height: percent(bottom - top) });
    this.part.hidden = false;
  }

  /* px and py: the point of the stage that stays where it is */
  zoom(factor, px = this.stage.clientWidth / 2, py = this.stage.clientHeight / 2) {
    if (!this.pages) return;
    const next = Math.min(NEAREST, Math.max(0.5, this.zoomed * factor)), k = next / this.zoomed;
    this.zoomed = next;
    this.x = px + (this.x - px) * k;
    this.y = py + (this.y - py) * k;
    this.place();
  }

  move(dx, dy) {
    if (!this.pages) return;
    this.x += dx;
    this.y += dy;
    this.place();
  }

  /* Axes of the 3D mouse, see camera.js. Turning has no meaning here. */
  push(axes, speed) {
    this.space = this.pages && axes.slice(0, 3).some((a) => Math.abs(a) > 0.02) ? { axes, speed } : null;
    if (!this.space || this.running) return;
    let before = performance.now();
    const step = (now) => {
      this.running = Boolean(this.space);
      if (!this.space) return;
      const seconds = Math.min(0.05, (now - before) / 1000), { axes: [right, near, down], speed: s } = this.space;
      before = now;
      this.move(right * SPACE.move * s * seconds * this.stage.clientHeight, down * SPACE.move * s * seconds * this.stage.clientHeight);
      this.zoom(Math.exp(near * SPACE.zoom * s * seconds));
      requestAnimationFrame(step);
    };
    this.running = true;
    requestAnimationFrame(step);
  }

  listen() {
    let drag = null;
    const { stage } = this, onSheet = (e) => this.pages && !e.target.closest("button, .tools");
    const zoom = (factor, x, y) => {
      const box = stage.getBoundingClientRect();
      this.zoom(factor, x - box.x, y - box.y);
    };
    const fingers = pair(stage, {
      accepts: onSheet,
      begin() { drag = null; },
      change: (dx, dy, closer, x, y) => {
        this.move(dx, dy);
        zoom(1 / closer, x, y);
      },
    });
    stage.addEventListener("pointerdown", (e) => {
      if (!onSheet(e) || drag || fingers.busy) return;
      stage.setPointerCapture(e.pointerId);
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY };
    });
    stage.addEventListener("pointermove", (e) => {
      if (e.pointerId !== drag?.id) return;
      this.move(e.clientX - drag.x, e.clientY - drag.y);
      Object.assign(drag, { x: e.clientX, y: e.clientY });
    });
    for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) stage.addEventListener(end, (e) => { if (e.pointerId === drag?.id) drag = null; });
    stage.addEventListener("wheel", (e) => {
      if (!onSheet(e)) return;
      e.preventDefault();
      if (this.space) return; // 3Dconnexion's own program may turn the same movement into scrolling
      if (isDrag(e)) return this.move(-e.deltaX, -e.deltaY);
      const pixels = Math.max(-240, Math.min(240, e.deltaY * [1, 33, 400][e.deltaMode]));
      zoom(Math.exp(-pixels * (e.ctrlKey ? 0.01 : 0.002)), e.clientX, e.clientY);
    }, { passive: false });
  }

  close() {
    this.serial++;
    clearTimeout(this.timer);
    this.pages = this.space = this.drawing = null;
    this.part.hidden = true;
  }
}
