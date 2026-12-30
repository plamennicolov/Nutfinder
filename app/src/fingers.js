/* Two fingers, on a touchpad or a touchscreen: spreading them zooms, moving them moves.

   A touchpad's spreading arrives as turns of the wheel with Ctrl held. Its moving arrives as plain turns of the wheel, which
   look like those of a fine mouse wheel. So the program tells when fingers are on the touchpad, see space_mouse.rs. */

const PAUSE = 150; // milliseconds without a movement that end it. It rolls on for a while after the fingers have left
const NARROWEST = 24; // pixels between two fingers, or tiny movements would zoom a lot

let touched = -Infinity, moved = -Infinity;

/* There are fingers on the touchpad */
export const touch = (now = performance.now()) => { touched = now; };

/* Whether this turn of the wheel is two fingers moving on a touchpad */
export function isDrag(e, now = performance.now()) {
  if (e.ctrlKey || e.isTrusted === false) return false; // the second: a fine mouse wheel, from glide.js
  const isNotch = e.wheelDeltaY && e.wheelDeltaY % 120 === 0; // of a mouse, even if a hand rests on the touchpad
  const is = now - moved < PAUSE || (now - touched < PAUSE && !isNotch) || Boolean(e.deltaX && e.deltaY); // a wheel turns one way at a time
  if (is) moved = now;
  return is;
}

/* Windows hands over the spreading of two fingers only if it may also enlarge the page (see background.rs). It must not:
   the size of the interface is a setting. */
export function keepSize() {
  addEventListener("wheel", (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false });
  addEventListener("keydown", (e) => { if (e.ctrlKey && !e.altKey && ["+", "=", "-", "_", "0"].includes(e.key)) e.preventDefault(); });
}

/* Two fingers on a touchscreen. `begin` is called when the second one comes down, and `change` with how far their middle
   has moved, how much closer they are (below 1: further apart), and where their middle is now. Other listeners for the
   same element come after this one and leave the fingers alone while `busy`, which lasts until all have left: the last
   finger would otherwise turn the part when it lifts. */
export function pair(element, { accepts = () => true, begin, change }) {
  const down = new Map();
  let two = null, busy = false;
  const measure = () => {
    const [a, b] = two.map((id) => down.get(id));
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, apart: Math.max(NARROWEST, Math.hypot(a.x - b.x, a.y - b.y)) };
  };
  element.addEventListener("pointerdown", (e) => {
    if (e.pointerType !== "touch") return;
    if (e.isPrimary) { // the first finger: nothing can be left from before
      down.clear();
      two = null;
      busy = false;
    }
    if (!accepts(e)) return;
    element.setPointerCapture(e.pointerId);
    down.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (down.size !== 2 || busy) return;
    two = [...down.keys()];
    busy = true;
    begin();
  });
  element.addEventListener("pointermove", (e) => {
    if (!down.has(e.pointerId)) return;
    const before = two && measure();
    down.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (!before) return;
    const now = measure();
    change(now.x - before.x, now.y - before.y, before.apart / now.apart, now.x, now.y);
  });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) element.addEventListener(end, (e) => {
    down.delete(e.pointerId);
    if (two?.includes(e.pointerId)) two = null;
    if (!down.size) busy = false;
  });
  return { get busy() { return busy; } };
}
