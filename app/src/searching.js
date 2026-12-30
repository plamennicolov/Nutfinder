/* Draws the line that goes up and down while a file loads, see opening.js. Runs beside the page, so that it never stands still. */
const ONCE = 1500, FADE = 450; // ms from the bottom to the top, and until it is gone
let begin = 0, fading = null, c = null, shapes = [], color = "", scale = 1;

onmessage = ({ data }) => {
  if (data === "fade") fading = performance.now();
  else {
    ({ shapes, color, scale } = data);
    c = data.canvas.getContext("2d");
    begin = performance.now();
    requestAnimationFrame(draw);
  }
};

function draw() {
  const now = performance.now(), t = (now - begin) / ONCE, left = fading === null ? 1 : Math.max(0, 1 - (now - fading) / FADE);
  c.clearRect(0, 0, c.canvas.width, c.canvas.height);
  if (!left) return postMessage("gone");
  const seen = Math.min(1, t * 8) * left, at = ((1 - Math.cos(Math.PI * t)) / 2) * (shapes.length - 1);
  const i = Math.min(shapes.length - 2, Math.floor(at)), a = shapes[i], b = shapes[i + 1];
  const place = (n) => (a[n] + (b[n] - a[n]) * (at - i)) * scale;
  c.beginPath();
  for (let n = 0; n < a.length; n += 2) c.lineTo(place(n), place(n + 1));
  c.closePath();
  c.fillStyle = c.strokeStyle = color;
  c.lineWidth = scale;
  c.globalAlpha = 0.07 * seen;
  c.fill();
  c.globalAlpha = 0.8 * seen;
  c.stroke();
  requestAnimationFrame(draw);
}
