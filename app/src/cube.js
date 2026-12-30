/* The cube in the corner of the 3D view. It shows the direction of view, turns the part when it is dragged, and a click on
   a side turns there. */

const SIDES = {
  top: "", bottom: "rotateX(180deg)", front: "rotateX(-90deg)", right: "rotateZ(-90deg) rotateX(-90deg)",
  back: "rotateZ(180deg) rotateX(-90deg)", left: "rotateZ(90deg) rotateX(-90deg)",
};
const HALF = 32, START = 4; // pixels: half the cube, and how far the pointer moves before it is a drag

export function setup(box, { turn, view }) {
  const body = box.firstElementChild;
  body.replaceChildren(...Object.entries(SIDES).map(([side, place]) => {
    const b = Object.assign(document.createElement("button"), { type: "button", value: side, textContent: side[0].toUpperCase() + side.slice(1) });
    b.style.transform = `${place} translateZ(${HALF}px)`;
    return b;
  }));
  let held = null, dragged = false;
  box.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || held) return;
    held = { id: e.pointerId, x: e.clientX, y: e.clientY };
    dragged = false;
  });
  box.addEventListener("pointermove", (e) => {
    if (e.pointerId !== held?.id) return;
    const dx = e.clientX - held.x, dy = e.clientY - held.y;
    if (!dragged) {
      if (Math.hypot(dx, dy) < START) return;
      dragged = true;
      box.setPointerCapture(held.id);
      box.classList.add("held");
    }
    Object.assign(held, { x: e.clientX, y: e.clientY });
    turn(dx, dy);
  });
  for (const end of ["pointerup", "pointercancel"]) addEventListener(end, (e) => {
    if (e.pointerId !== held?.id) return;
    held = null;
    box.classList.remove("held");
  }, true);
  box.onclick = (e) => { if (!dragged && e.target.value) view(e.target.value); };
}

/* `right`, `up` and `back` (towards the viewer): the directions of the screen, in the axes of the part */
export function show(box, right, up, back) {
  const rows = [right.toArray(), up.toArray(), back.toArray()], sign = [1, -1, 1]; // on a page, y points down
  const columns = [0, 1, 2].map((c) => [...rows.map((row, r) => (row[c] * sign[r] * sign[c]).toFixed(5)), 0]);
  box.firstElementChild.style.transform = `matrix3d(${columns.flat().join()},0,0,0,1)`;
}
