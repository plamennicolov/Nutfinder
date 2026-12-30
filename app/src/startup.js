/* What the window shows until the gallery is there: the nut of the app's icon, turning, as a quiet drawing in the colours of
   the page. Drawn without the 3D library, so that it moves before that has loaded. */

const TURN = 4500; // milliseconds for once around
const LEAN = 0.3, ROLL = Math.PI / 4; // seen a little from above; the handle points down to the right, as in the icon
const HALF = 26, SIDE = 64, BORE = 40, EDGE = 6, GRIP = 11, END = 136; // half the nut's height, then distances from its axis
const LIGHT = [-0.42, -0.62, 0.66];
const VISIBLE = 0.15, HIDDEN = 0.05; // how strong the edges are
const ROUND = 72; // pieces of a circle

const range = (n, f) => Array.from({ length: n }, (_, i) => f(i));
const circle = (r, z) => range(ROUND, (i) => { const a = (i / ROUND) * 2 * Math.PI; return [Math.cos(a) * r, Math.sin(a) * r, z]; });
const hexagon = (z) => range(6, (i) => { const a = ((i + 0.5) * Math.PI) / 3, r = SIDE / Math.cos(Math.PI / 6); return [Math.cos(a) * r, Math.sin(a) * r, z]; });
const base = range(ROUND, (i) => { const a = (i / ROUND) * 2 * Math.PI; return [SIDE, Math.cos(a) * GRIP, Math.sin(a) * GRIP]; }); // of the handle

/* Turned by `angle` around an upright axis, then leaned towards the viewer. y points down, z to the viewer */
function turner(angle) {
  const [cr, sr, ca, sa, cl, sl] = [ROLL, angle, LEAN].flatMap((a) => [Math.cos(a), Math.sin(a)]);
  return ([x, y, z]) => {
    const x1 = x * cr - y * sr, y1 = x * sr + y * cr, x2 = x1 * ca + z * sa, z2 = z * ca - x1 * sa;
    return [x2, y1 * cl + z2 * sl, z2 * cl - y1 * sl];
  };
}

const channels = (color) => color.match(/[\d.]+/g).slice(0, 3).map(Number);

/* `paper` is the colour behind the drawing, `ink` that of its lines, both as rgb() */
export function draw(ctx, angle, paper, ink) {
  const at = turner(angle), [back, line] = [paper, ink].map(channels);
  const isDark = back[1] < line[1];
  const shade = (facing) => { // hardly more than the background: shadows on light paper, light on dark paper
    const [x, y, z] = at(facing), light = Math.max(0, x * LIGHT[0] + y * LIGHT[1] + z * LIGHT[2]);
    const share = 0.005 + 0.03 * (isDark ? light : 1 - light);
    return `rgb(${back.map((v, i) => Math.round(v + (line[i] - v) * share)).join(" ")})`;
  };
  const path = (points, closed = true) => {
    points.forEach((p, i) => { const [x, y] = at(p); i ? ctx.lineTo(x, y) : ctx.moveTo(x, y); });
    if (closed) ctx.closePath();
  };
  const fill = (color, ...outlines) => {
    ctx.beginPath();
    for (const o of outlines) path(o);
    ctx.fillStyle = color;
    ctx.fill("evenodd");
  };
  const stroke = (points, closed) => {
    ctx.beginPath();
    path(points, closed);
    ctx.stroke();
  };
  const pieces = (from, to, facing) => { // the round walls, those in sight
    ctx.lineWidth = 0.7;
    from.forEach((p, i) => {
      const n = (i + 1) % ROUND, middle = ((i + 0.5) / ROUND) * 2 * Math.PI, f = facing(-Math.cos(middle), -Math.sin(middle));
      if (at(f)[2] <= 0) return;
      const color = shade(f);
      fill(color, [p, from[n], to[n], to[i]]);
      ctx.strokeStyle = color; // closes the hairline between two pieces
      ctx.stroke();
    });
  };
  const pen = (alpha) => {
    ctx.lineWidth = 1.3;
    ctx.strokeStyle = `rgb(${line.join(" ")} / ${alpha})`;
  };
  ctx.lineJoin = ctx.lineCap = "round";

  const front = at([0, 0, 1])[2] >= 0 ? 1 : -1, handleIsNear = at([1, 0, 0])[2] > 0;
  const near = hexagon(front * HALF), far = hexagon(-front * HALF);
  const rim = circle(BORE + EDGE, front * HALF), mouth = circle(BORE, front * (HALF - EDGE)), exit = circle(BORE, front * (EDGE - HALF));

  const tip = at([END, 0, 0]), foot = at([SIDE, 0, 0]), slope = Math.atan2(tip[1] - foot[1], tip[0] - foot[0]);
  const bar = () => { // its two sides and the round end
    const [dx, dy] = [Math.sin(slope) * GRIP, -Math.cos(slope) * GRIP];
    ctx.beginPath();
    ctx.moveTo(foot[0] + dx, foot[1] + dy);
    ctx.lineTo(tip[0] + dx, tip[1] + dy);
    ctx.arc(tip[0], tip[1], GRIP, slope - Math.PI / 2, slope + Math.PI / 2);
    ctx.lineTo(foot[0] - dx, foot[1] - dy);
  };
  const handle = () => {
    const color = shade([0, -Math.SQRT1_2, front * Math.SQRT1_2]);
    fill(color, base);
    bar();
    ctx.fill();
    pen(VISIBLE);
    bar();
    ctx.stroke();
    const first = base.findIndex(([, y, z], i) => at([0, y, z])[2] > 0 && at([0, ...base.at(i - 1).slice(1)])[2] <= 0);
    stroke(range(ROUND / 2, (i) => base[(first + i) % ROUND]), false);
  };

  // From the far side to the near one, so that what is in front covers what is behind
  if (!handleIsNear) handle();
  pieces(mouth, exit, (x, y) => [x, y, 0]);
  pen(VISIBLE);
  stroke(exit);
  pieces(rim, mouth, (x, y) => [x * Math.SQRT1_2, y * Math.SQRT1_2, front * Math.SQRT1_2]);
  pen(VISIBLE);
  stroke(mouth);
  near.forEach((p, i) => {
    const n = (i + 1) % 6, a = ((i + 1) * Math.PI) / 3, facing = [Math.cos(a), Math.sin(a), 0];
    if (at(facing)[2] <= 0) return;
    const side = [p, near[n], far[n], far[i]];
    fill(shade(facing), side);
    pen(VISIBLE);
    stroke(side);
  });
  fill(shade([0, 0, front]), near, rim);
  pen(VISIBLE);
  stroke(near);
  stroke(rim);
  if (handleIsNear) handle();

  pen(HIDDEN);
  for (const edge of [far, exit, mouth, circle(BORE + EDGE, -front * HALF), base]) stroke(edge);
  near.forEach((p, i) => stroke([p, far[i]], false));
  bar();
  ctx.stroke();
}

/* Slower while the nut faces the viewer, quicker while it shows its side */
export const angleAt = (ms) => { const t = (ms / TURN) * 2 * Math.PI; return t - 0.25 * Math.sin(2 * t); };

const canvas = globalThis.document?.getElementById("startup");
const still = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)");
let began;

function frame(now) {
  if (!canvas.isConnected) return;
  began ??= now;
  const pixels = Math.round(canvas.clientWidth * devicePixelRatio), ctx = canvas.getContext("2d");
  canvas.width = canvas.height = pixels; // clears it too
  ctx.setTransform(pixels / 310, 0, 0, pixels / 310, pixels / 2, pixels / 2);
  draw(ctx, still.matches ? 0.5 : angleAt(now - began), getComputedStyle(canvas).outlineColor, getComputedStyle(canvas).color);
  requestAnimationFrame(frame);
}
if (canvas) requestAnimationFrame(frame);

/* The gallery has something to show */
export function finish() {
  if (!document.body.classList.contains("starting")) return;
  document.body.classList.remove("starting");
  setTimeout(() => canvas.remove(), 300); // it fades out in this time, see style.css
}
