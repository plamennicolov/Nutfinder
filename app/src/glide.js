/* Scrolling without steps, from the fine movement of two kinds of devices (see space_mouse.rs):
   - the 3D mouse scrolls the list and long pages of the settings, as fast as the cap is pushed or tilted;
   - the wheel of a Logitech mouse turns whatever is under the pointer, down to a pixel.
   The makers' own programs turn the same movement into whole steps for this app. Those are ignored. */

const FASTEST = 9000; // pixels per second
const CALM = 300; // milliseconds after the last movement until ordinary wheel events count again

/* Speed for the 3D mouse. `move` is 1 with the cap pushed as far as it goes, but a hand on the cap rarely passes 0.1.
   Towards the user, tilted to the user, or down: further down the list. */
export function capSpeed([, near, down, tilt = 0]) {
  const strongest = [near, down, tilt].reduce((a, b) => (Math.abs(b) > Math.abs(a) ? b : a));
  const steps = Math.max(0, Math.abs(strongest) * 350 - 1); // the device's own numbers; it seldom rests at exactly 0
  return Math.sign(strongest) * Math.min(FASTEST, 9 * steps ** 1.5);
}

/* A slow turn moves less, for exact work. Fitted to what Logitech's program does for Edge. `rate`: small steps a second */
export const gain = (rate) => Math.min(1, 0.2 + rate / 120);

let ignoreUntil = 0, listening = false;

function mind(now) {
  ignoreUntil = now + CALM;
  if (listening) return;
  listening = true; // from the first movement on. Chromium lets a page refuse only whole runs of wheel events, from their start
  addEventListener("wheel", (e) => {
    if (e.isTrusted && performance.now() < ignoreUntil) {
      learn(e);
      e.preventDefault();
      e.stopImmediatePropagation();
    }
  }, { passive: false, capture: true });
}

/* An element that is moved by fractions of a pixel */
class Mover {
  element = null;
  at = 0;

  by(element, distance) {
    if (element !== this.element || Math.abs(element.scrollTop - this.at) > 2) [this.element, this.at] = [element, element.scrollTop]; // moved by something else, or at the end
    this.at += distance;
    element.scrollTop = this.at;
  }
}

/* ---- 3D mouse ---- */

const cap = { wanted: 0, speed: 0, before: 0, running: false, mover: new Mover() };

export function push(move = [0, 0, 0], factor = 1) {
  const now = performance.now();
  if (move.some((v) => v)) mind(now);
  cap.wanted = capSpeed(move) * factor;
  if (!cap.wanted || cap.running) return;
  cap.running = true;
  cap.before = now;
  requestAnimationFrame(glide);
}

function glide(now) {
  const seconds = Math.min(0.05, Math.max(0, now - cap.before) / 1000);
  cap.before = now;
  cap.speed += (cap.wanted - cap.speed) * Math.min(1, seconds * 20);
  if (!cap.wanted && Math.abs(cap.speed) < 4) cap.speed = 0;
  if (cap.speed) {
    ignoreUntil = Math.max(ignoreUntil, performance.now() + CALM);
    cap.mover.by(document.querySelector("dialog[open] .pane") ?? document.querySelector("main"), cap.speed * seconds);
  }
  cap.running = Boolean(cap.wanted || cap.speed);
  if (cap.running) requestAnimationFrame(glide);
}

/* ---- Fine wheel ---- */

const wheel = { left: 0, rate: 0, last: 0, before: 0, running: false, target: null, notch: -15, steps: 0, notches: 0, mover: new Mover() };
const pointer = { x: 0, y: 0, ctrlKey: false };

export function start() {
  addEventListener("pointermove", (e) => Object.assign(pointer, { x: e.clientX, y: e.clientY, ctrlKey: e.ctrlKey }), { passive: true, capture: true });
  for (const kind of ["keydown", "keyup"]) addEventListener(kind, (e) => { pointer.ctrlKey = e.ctrlKey; }, { capture: true });
}

/* `steps`: the mouse's own small steps, up is positive */
export function turnWheel(steps) {
  const now = performance.now(), pause = now - wheel.last;
  mind(now);
  if (pause > CALM) Object.assign(wheel, { rate: 0, steps: 0, notches: 0, target: null });
  // About the last tenth of a second. The first report of a turn says nothing about its speed: take it as a slow one
  const share = Math.min(1, pause / 100);
  wheel.rate = pause > CALM ? 0 : wheel.rate * (1 - share) + (Math.abs(steps) / Math.max(pause, 4)) * 1000 * share;
  wheel.last = now;
  wheel.steps += steps;
  if (steps * wheel.left * wheel.notch < 0) wheel.left = 0; // turned back: stop at once
  wheel.left += (steps / wheel.notch) * (100 / devicePixelRatio) * gain(wheel.rate); // 100: what Windows' own three lines come to
  if (wheel.running) return;
  wheel.running = true;
  wheel.before = now;
  requestAnimationFrame(roll);
}

/* The whole notches that arrive meanwhile tell the direction and speed chosen in Logitech's program */
function learn(e) {
  if (performance.now() - wheel.last > 100 || !e.wheelDeltaY) return;
  wheel.notches += (e.deltaY * devicePixelRatio) / 100;
  if (Math.abs(wheel.notches) < 5) return;
  const notch = wheel.steps / wheel.notches;
  if (Math.abs(notch) > 2 && Math.abs(notch) < 100) wheel.notch = notch;
}

function roll(now) {
  const seconds = Math.min(0.05, Math.max(0, now - wheel.before) / 1000);
  wheel.before = now;
  let step = wheel.left * (1 - Math.exp(-18 * seconds));
  if (Math.abs(wheel.left) < 0.05) step = wheel.left;
  wheel.left -= step;
  if (step) scroll(step);
  wheel.running = Boolean(wheel.left) || now - wheel.last < 100;
  if (wheel.running) requestAnimationFrame(roll);
}

function scroll(distance) {
  const under = document.elementFromPoint(pointer.x, pointer.y);
  if (!under) return;
  // The 3D view and the drawing zoom with the wheel: let them have it first
  const event = new WheelEvent("wheel", { deltaY: distance, clientX: pointer.x, clientY: pointer.y, ctrlKey: pointer.ctrlKey, bubbles: true, cancelable: true });
  if (!under.dispatchEvent(event) || pointer.ctrlKey) return;
  if (!wheel.target?.isConnected) wheel.target = scroller(under); // stays the same for one turn, like everywhere else
  if (wheel.target) wheel.mover.by(wheel.target, distance);
}

function scroller(element) {
  for (let e = element; e && e !== document.body && e !== document.documentElement; e = e.parentElement) {
    if (e.scrollHeight > e.clientHeight && /auto|scroll/.test(getComputedStyle(e).overflowY)) return e;
    if (e.localName === "dialog") return null; // not the page behind it
  }
  return document.querySelector("main");
}
