/* Everything that follows from the chosen accent colour. No page access here, so the tests can load it. */

export const ACCENTS = { Blue: "#2563eb", Indigo: "#4f46e5", Violet: "#7c3aed", Magenta: "#be185d", Red: "#dc2626", Orange: "#c2410c", Graphite: "#475569" };
export const isColor = (v) => /^#[0-9a-f]{6}$/.test(v);

const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const hex = (rgb) => `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;
const mix = (a, b, share) => hex(channels(a).map((v, i) => v + (channels(b)[i] - v) * share));
const light = (color) => channels(color).reduce((sum, v, i) => sum + [0.2126, 0.7152, 0.0722][i] * (v / 255 <= 0.04045 ? v / 3294.6 : ((v / 255 + 0.055) / 1.055) ** 2.4), 0);
/* As the guidelines for readable text measure it, from 1 to 21 */
export function contrast(a, b) {
  const [low, high] = [light(a), light(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}
/* Towards `to` until it stands out enough from `ground` */
function apart(color, ground, to, enough) {
  let out = color;
  for (let share = 0.05; share <= 1 && contrast(out, ground) < enough; share += 0.05) out = mix(color, to, share);
  return out;
}

const WHITE = "#ffffff", BLACK = "#000000", INK = "#15181d";
const over = (fill) => (contrast(fill, WHITE) >= 3.5 ? WHITE : INK);

/* The names of the style sheet's colours, once for light and once for dark mode: fills and the text on them, a fill under
   the pointer, the title bar with its text, and text in the accent colour */
export function accentColors(accent) {
  const out = {};
  for (const [mode, ground, to] of [["light", "#f0f2f5", BLACK], ["dark", "#262b33", WHITE]]) {
    const fill = apart(accent, ground, to, mode === "light" ? 1.25 : 1.6), on = over(fill);
    const bar = mode === "dark" && over(accent) === WHITE ? mix(accent, BLACK, 0.18) : accent, onBar = over(bar);
    const all = { fill, on, press: mix(fill, on === WHITE ? BLACK : WHITE, 0.16), bar, "on-bar": onBar, text: apart(accent, ground, to, 4.5) };
    for (const [name, color] of Object.entries(all)) out[`--${name}-${mode}`] = color;
  }
  return out;
}
