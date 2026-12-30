/* Choices of the person using the app: theme, accent colour, size of the interface, how the list looks, 3D mouse speed, and how the preview draws. Kept by the window itself. */
import { accentColors, isColor } from "./accent.js";
import { tauri } from "./api.js";

const DEFAULTS = { theme: "auto", backdrop: "mica", shaded: false, accent: "#2563eb", scale: 100, thumbs: "edges", turning: true, tileSize: 1, side: true, sideWidth: 222, folded: [], sort: "modified", moveSpeed: 100, turnSpeed: 100, rim: true, rimWidth: 100, rimDetail: 50, orbit: "free", turnTime: 20, occlusion: true, occlusionStrength: 100, opening: true, style: "edges", parallel: false, autoUpdate: true, lastUpdateCheck: 0, pane: true };
/* How the thumbnails look, as in the 3D view */
const LOOKS = ["edges", "solid", "wire-visible", "wire-hidden"];
const VALID = {
  theme: (v) => ["auto", "light", "dark"].includes(v),
  backdrop: (v) => ["mica", "solid"].includes(v), // behind the page, see background.rs
  shaded: (v) => typeof v === "boolean", // with Mica, thumbnails and parts have the shade of the sidebar behind them
  accent: isColor,
  thumbs: (v) => LOOKS.includes(v),
  turning: (v) => typeof v === "boolean", // parts turn under the pointer
  tileSize: (v) => [0, 1, 2, 3].includes(v),
  side: (v) => typeof v === "boolean", // whether folders and file types are in sight
  sideWidth: (v) => Number.isInteger(v) && v >= 160 && v <= 480, // of the sidebar, in pixels
  pane: (v) => typeof v === "boolean", // the details in the window of a single file
  folded: (v) => Array.isArray(v) && v.every((name) => ["folders", "types"].includes(name)),
  sort: (v) => ["modified", "name", "size"].includes(v),
  scale: (v) => [90, 100, 125, 150, 175, 200].includes(v),
  moveSpeed: (v) => v >= 25 && v <= 400,
  turnSpeed: (v) => v >= 25 && v <= 400,
  orbit: (v) => ["free", "turntable"].includes(v), // how a drag turns the model, see camera.js
  turnTime: (v) => v >= 5 && v <= 60, // of the model that turns by itself: seconds for a whole turn
  rim: (v) => typeof v === "boolean", // in dark mode, a light line around a solid model with edges
  rimWidth: (v) => v >= 25 && v <= 200, // its thickness, in percent
  rimDetail: (v) => v >= 0 && v <= 100, // which openings of the model get it too, see roomFor in viewer3d.js
  occlusion: (v) => typeof v === "boolean", // soft shadows in the corners of solid models, see occlusion.js
  occlusionStrength: (v) => v >= 25 && v <= 200, // in percent
  opening: (v) => typeof v === "boolean", // a file is measured while it loads, and then built up, see opening.js
  style: (v) => ["solid", "edges", "hidden", "wire-visible", "wire-hidden", "wire-all"].includes(v),
  parallel: (v) => typeof v === "boolean",
  autoUpdate: (v) => typeof v === "boolean",
  lastUpdateCheck: (v) => v >= 0,
};
const system = matchMedia("(prefers-color-scheme: dark)");

export const prefs = { ...DEFAULTS };

export function load() {
  let saved = {};
  try {
    saved = JSON.parse(localStorage.getItem("prefs")) ?? {};
  } catch { /* nothing usable was saved */ }
  // Until 0.3.0 the speeds had other names, and 225% was as fast as 100% is now
  for (const [old, key] of [["mouseMove", "moveSpeed"], ["mouseTurn", "turnSpeed"]]) {
    if (saved[old] > 0) saved[key] ??= Math.min(400, Math.max(25, Math.round(saved[old] / 2.25 / 25) * 25));
  }
  for (const key of Object.keys(DEFAULTS)) if (key in saved && VALID[key](saved[key])) prefs[key] = saved[key];
  showTheme();
  showShade();
  showAccent();
  showScale();
  appear();
}

export function set(key, value) {
  if (!VALID[key](value)) return;
  prefs[key] = value;
  localStorage.setItem("prefs", JSON.stringify(prefs));
  if (key === "theme") showTheme();
  if (key === "backdrop") keepBackground();
  if (key === "shaded") showShade();
  if (key === "accent") showAccent();
  if (key === "scale") showScale();
}

export const isDark = () => (prefs.theme === "auto" ? system.matches : prefs.theme === "dark");

function showTheme() {
  document.documentElement.dataset.theme = prefs.theme;
  tauri?.window?.getCurrentWindow().setTheme(prefs.theme === "auto" ? null : prefs.theme).catch(console.error); // the title bar
  keepBackground();
}

const PAPER = { light: [255, 255, 255], dark: [17, 19, 23] }; // --bg in style.css
export let canHaveMica = false; // only on Windows 11

/* The next start begins with this background, see background.rs */
async function keepBackground() {
  if (!tauri) return;
  try {
    canHaveMica = await tauri.core.invoke("keep_background", { color: PAPER[isDark() ? "dark" : "light"], mica: prefs.backdrop === "mica" });
    document.documentElement.toggleAttribute("data-mica", canHaveMica && prefs.backdrop === "mica");
  } catch (e) {
    console.error(e);
  }
}
const showShade = () => document.documentElement.toggleAttribute("data-shaded", prefs.shaded);

if (tauri) system.addEventListener("change", keepBackground);

/* The window comes into sight once the page is drawn in these colours, see background.rs. Windows may hold back the drawing
   of a window that nobody sees yet, so a short while is enough too. */
function appear() {
  if (!tauri) return;
  const tell = () => tauri.core.invoke("drawn").catch(console.error);
  const late = setTimeout(tell, 150);
  requestAnimationFrame(() => requestAnimationFrame(() => {
    clearTimeout(late);
    tell();
  }));
}

function showAccent() {
  for (const [name, color] of Object.entries(accentColors(prefs.accent))) document.documentElement.style.setProperty(name, color);
}

function showScale() {
  const factor = prefs.scale / 100;
  if (tauri?.webview) tauri.webview.getCurrentWebview().setZoom?.(factor)?.catch(console.error);
  else document.documentElement.style.zoom = factor;
}
