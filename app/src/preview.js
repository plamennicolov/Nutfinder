/* An open file: the 3D view on the left, facts and actions on the right. It covers the list, but not the title bar. */
import { isWire, modelUrl, query, request, tauri, thumbUrl } from "./api.js";
import { convert } from "./convert.js";
import * as cube from "./cube.js";
import * as fingers from "./fingers.js";
import * as glide from "./glide.js";
import { bytes, count, date, fetchText, isConvertible, number, showShare, stem, turnedPages, volume } from "./format.js";
import * as menu from "./menu.js";
import * as notes from "./notes.js";
import * as opening from "./opening.js";
import { prefs, set } from "./prefs.js";
import * as programs from "./programs.js";
import { Sheet } from "./sheet.js";
import { Viewer3D, covered } from "./viewer3d.js";

const $ = (id) => document.getElementById(id);
const dialog = $("preview"), stage = dialog.querySelector(".stage"), part = $("p-part");
let viewer = null;
let sheet = null; // the view of PDF pages and drawings
let host = null; // { remove(file), list(), more(), similar(file), toast(text), picture(id), closed(id), isDim(image) }, or with `alone` and close(), see view.js
let current = null;
let closing = false;
let frame = null; // where the thumbnail lies in the stage: { left, top, side }, in pixels
let leaving = null; // the file before slides out
let arrival = null; // of the 3D view, see opening.js
const LIGHT = 6e6; // bytes; larger models wait until nothing moves any more
const GROW = 340; // ms
const EASE = "cubic-bezier(.2, .8, .2, 1)";
const calm = matchMedia("(prefers-reduced-motion: reduce)");

export function setup(h) {
  host = h;
  if (!h.alone) notes.setup(h);
  for (const b of dialog.querySelectorAll("[data-zoom]")) b.onclick = () => (Number(b.dataset.zoom) ? sheet?.zoom(Number(b.dataset.zoom)) : sheet?.fit());
  for (const b of dialog.querySelectorAll("[data-turn]")) b.onclick = () => turn(Number(b.dataset.turn));
  $("p-close").onclick = close;
  $("p-rotate").onclick = rotate;
  $("p-prev").onclick = () => step(-1);
  $("p-next").onclick = () => step(1);
  $("p-similar").onclick = () => host.similar(current);
  $("p-folder").onclick = () => menu.openWith(current, "folder");
  $("p-app").onclick = () => menu.openWith(current, "app");
  $("p-copy").onclick = () => menu.copyPath(current);
  $("p-convert").onclick = () => convert(current);
  $("p-delete").hidden = Boolean(h.alone);
  $("p-delete").onclick = () => host.remove(current);
  $("p-home").onclick = home;
  $("p-fit").onclick = () => viewer?.fit();
  $("p-spin").onclick = () => { spins = !spins; applySpin(); };
  $("p-spin-speed").oninput = () => { set("turnTime", TIMES[$("p-spin-speed").value]); applySpin(); };
  cube.setup($("p-cube"), { turn: (dx, dy) => viewer?.turn(dx, dy), view: (side) => viewer?.view(side) });
  for (const b of dialog.querySelectorAll("[data-style]")) b.onclick = () => { set("style", b.dataset.style); applyStyle(); };
  $("p-parallel").onclick = () => { set("parallel", !prefs.parallel); applyStyle(); };
  for (const b of dialog.querySelectorAll("[data-cut]")) b.onclick = () => {
    const on = b.getAttribute("aria-pressed") !== "true";
    for (const other of dialog.querySelectorAll("[data-cut]")) other.setAttribute("aria-pressed", String(on && other === b));
    applyCut();
  };
  $("p-cut").oninput = applyCut;
  // 3Dconnexion's own program may turn the movement of the 3D mouse into scrolling as well
  dialog.addEventListener("wheel", (e) => { if (viewer?.pushing) e.preventDefault(); }, { passive: false });
  tauri?.webviewWindow.getCurrentWebviewWindow().listen("space-mouse", ({ payload }) => spaceMouse(payload));
  new ResizeObserver(() => { if (dialog.open && !closing && !$("p-still").hidden && $("p-still").naturalWidth) place($("p-still")); }).observe(stage);
}

/* Its button says which program opens the file */
export function nameProgram() {
  if (!current) return;
  $("p-app").textContent = programs.label(current);
  $("p-app").hidden = Boolean(host.alone) && !programs.isKnown(current); // a window for one file has no settings to choose one in
  $("p-gallery").classList.toggle("primary", $("p-app").hidden);
}

const home = () => viewer?.view("iso");

/* The model turns by itself until the button is pressed again, also in the files after this one */
const TIMES = [60, 45, 30, 20, 15, 10, 7, 5]; // seconds for a whole turn
let spins = false;

function applySpin() {
  const time = prefs.turnTime, slider = $("p-spin-speed");
  $("p-spin").setAttribute("aria-pressed", String(spins));
  $("p-spin").title = spins ? "Stop turning (R)" : "Turn the part steadily (R)";
  $("p-spins").classList.toggle("on", spins);
  slider.disabled = !spins;
  slider.max = TIMES.length - 1;
  slider.value = TIMES.indexOf(time) < 0 ? 3 : TIMES.indexOf(time);
  slider.setAttribute("aria-valuetext", `A whole turn in ${time} seconds`);
  slider.title = `A whole turn in ${time} seconds`;
  $("p-spin-time").textContent = `${time} s`;
  viewer?.spin(spins ? time : 0);
}

export function keys(e) {
  if (e.ctrlKey || e.altKey || e.metaKey || closing) return;
  const key = e.key.toLowerCase(), slider = e.target.matches("input");
  if (sheet?.pages) {
    if (key === "f" || key === "home") sheet.fit();
    else if (key === "r") rotate();
    else if (e.key === "PageUp" || e.key === "PageDown") turn(e.key === "PageUp" ? -1 : 1);
    else if (key === "+" || key === "=" || key === "-") sheet.zoom(key === "-" ? 0.67 : 1.5);
    else if (!e.key.startsWith("Arrow")) return;
  }
  if (slider && /^(Arrow|Home)/.test(e.key)) return;
  if (e.key === "Delete" && !host.alone && !e.shiftKey) {
    if (!e.repeat && current) host.remove(current);
  } else if (e.key === "ArrowLeft") step(-1, e.repeat);
  else if (e.key === "ArrowRight") step(1, e.repeat);
  else if (sheet?.pages) { /* done above */ }
  else if (key === "f") viewer?.fit();
  else if (key === "home") home();
  else if (key === "e") nextStyle(["solid", "edges", "hidden"]);
  else if (key === "w") nextStyle(["wire-visible", "wire-hidden", "wire-all"]);
  else if (key === "p") $("p-parallel").click();
  else if (key === "r" && !e.repeat) $("p-spin").click();
  else return;
  e.preventDefault();
}

function applyStyle() {
  for (const b of dialog.querySelectorAll("[data-style]")) b.setAttribute("aria-pressed", String(b.dataset.style === prefs.style));
  const button = $("p-parallel"), text = prefs.parallel ? "Orthographic. Switch to perspective (P)" : "Perspective. Switch to orthographic (P)";
  button.setAttribute("aria-pressed", String(prefs.parallel));
  button.setAttribute("aria-label", text);
  button.title = text;
  viewer?.project(prefs.parallel);
  viewer?.style(prefs.style);
}

/* E and W step through the solid and the wireframe styles */
function nextStyle(names) {
  set("style", names[(names.indexOf(prefs.style) + 1) % names.length]);
  applyStyle();
}

/* Turn a drawing or PDF left by a quarter. The service remembers it with the notes, and turns the thumbnail. */
let rotating = false;

async function rotate() {
  if (!sheet?.pages || rotating) return;
  rotating = true;
  const file = current, before = file.facts;
  const saved = request(`/api/files/${file.id}/turn`, { method: "POST", body: { turn: ((before.turn ?? 0) + 1) % 4 } }).then(({ facts, revision }) => {
    Object.assign(file, { facts, revision });
    host.noted(file);
  });
  try {
    await sheet.rotate(saved);
    if (current === file) {
      showFacts(file);
      await load($("p-still"), file);
    }
  } catch (e) {
    host.toast(`The drawing could not be turned. ${e.message}`);
  }
  rotating = false;
}

const turn = (by) => sheet?.turn(by)?.catch(() => host.toast("This page could not be shown"));

/* Buttons as numbered on the SpaceMouse Pro; on small models the right button is "Fit" */
const SPACE_BUTTONS = { 1: () => viewer?.fit(), 2: () => viewer?.view("top"), 4: () => viewer?.view("right"), 5: () => viewer?.view("front") };
let held = 0;

function spaceMouse({ move, buttons, wheel, touchpad }) {
  if (touchpad) return fingers.touch();
  if (wheel) return document.documentElement.matches(":hover") && glide.turnWheel(wheel); // other windows get it too
  if (move) glide.push(dialog.open ? undefined : move, prefs.moveSpeed / 100);
  if (sheet?.pages) return sheet.push(dialog.open && move ? move : [0, 0, 0], prefs.moveSpeed / 100);
  if (move) return viewer?.push(dialog.open && !$("p-canvas").hidden ? move : [0, 0, 0, 0, 0, 0]);
  const fresh = buttons & ~held;
  held = buttons;
  if (dialog.open) for (const [bit, action] of Object.entries(SPACE_BUTTONS)) if (fresh & (1 << bit)) action();
}

/* Put the thumbnail where the 3D view will show the model, at the same size: see fit() in camera.js. So the picture turns
   into the model without moving. */
let most = Infinity; // pixels, for pictures that would only get blurred

function place(still) {
  const box = still.drawn, share = 1 - covered(stage);
  const side = Math.min(0.9 * stage.clientWidth / box.width, 0.9 * share * stage.clientHeight / box.height, most);
  frame = { side, left: stage.clientWidth / 2 - (box.x + box.width / 2) * side, top: (share * stage.clientHeight) / 2 - (box.y + box.height / 2) * side };
  for (const [key, value] of [["left", frame.left], ["top", frame.top], ["width", side], ["height", side]]) still.style[key] = `${value}px`;
}

async function load(still, file) {
  const next = new Image(), src = thumbUrl(file, prefs.thumbs);
  next.crossOrigin = "anonymous";
  next.src = src;
  await next.decode().catch(() => {});
  if (current !== file) return false;
  still.src = src;
  await still.decode().catch(() => {});
  if (current !== file) return false;
  still.drawn = drawn(still);
  still.classList.toggle("wire", isWire(file, prefs.thumbs));
  part.classList.toggle("dim", !file.facts.sheet && !isWire(file, prefs.thumbs) && host.isDim(still));
  place(still);
  return true;
}

/* The part of a thumbnail that is not transparent, from 0 to 1 */
function drawn(image) {
  const n = 256, context = Object.assign(document.createElement("canvas"), { width: n, height: n }).getContext("2d", { willReadFrequently: true });
  const fit = n / Math.max(image.naturalWidth, image.naturalHeight), w = image.naturalWidth * fit, h = image.naturalHeight * fit;
  let left = n, top = n, right = 0, bottom = 0;
  try {
    context.drawImage(image, (n - w) / 2, (n - h) / 2, w, h);
    const { data } = context.getImageData(0, 0, n, n);
    for (let i = 3, at = 0; i < data.length; i += 4, at++) if (data[i] > 60) {
      const x = at % n, y = (at - x) / n;
      left = Math.min(left, x); right = Math.max(right, x + 1); top = Math.min(top, y); bottom = Math.max(bottom, y + 1);
    }
  } catch { /* no picture */ }
  return right > left ? { x: left / n, y: top / n, width: (right - left) / n, height: (bottom - top) / n } : { x: 0.05, y: 0.05, width: 0.9, height: 0.9 };
}

/* What puts the square of the picture in the stage exactly over a thumbnail */
function over(picture) {
  const from = picture.getBoundingClientRect(), to = stage.getBoundingClientRect(), scale = from.width / frame.side;
  return `translate(${from.left - to.left - frame.left * scale}px, ${from.top - to.top - frame.top * scale}px) scale(${scale})`;
}

/* The picture flies from its place in the list to its place in the view, while everything else fades in around it */
async function grow(id) {
  const picture = host.picture(id), moves = !calm.matches && picture && frame && !$("p-still").hidden;
  const from = moves && over(picture);
  if (moves) picture.classList.add("away");
  void dialog.offsetWidth; // or the fading would begin at its end
  dialog.classList.add("on");
  if (moves) {
    await part.animate({ transform: [from, "none"] }, { duration: GROW, easing: "cubic-bezier(.3, 0, .1, 1)" }).finished.catch(() => {});
    picture.classList.remove("away");
  }
  if (!closing) dialog.classList.add("settled");
}

/* Back into the list. Whatever goes wrong on the way, the view must not stay open: it would keep the mouse to itself. */
export async function close() {
  if (host.alone) return host.close();
  if (!dialog.open || closing) return;
  closing = true;
  const picture = host.picture(current.id);
  try {
    await shrink(current, picture);
  } catch (e) {
    console.error(e);
  } finally {
    picture?.classList.remove("away");
    end();
    for (const el of [part, $("p-still"), $("p-sheet")]) for (const a of el.getAnimations()) a.cancel();
  }
}

/* The part turns to the view of its thumbnail on the way to its place in the list */
async function shrink(file, picture) {
  const still = $("p-still");
  dialog.classList.remove("on", "settled");
  arrival?.stop();
  $("p-canvas").style.opacity = "";
  if (calm.matches) return;
  if (!picture || file.status !== "ready" || !still.drawn || !still.src.endsWith(thumbUrl(file, prefs.thumbs))) {
    await part.animate({ opacity: [1, 0] }, { duration: 180, fill: "forwards" }).finished.catch(() => {});
    return;
  }
  const timing = { duration: 320, easing: "cubic-bezier(.4, 0, .2, 1)", fill: "forwards" };
  const solid = !$("p-canvas").hidden && viewer?.model, flat = !$("p-sheet").hidden && sheet?.pages;
  for (const a of part.getAnimations()) a.cancel();
  place(still);
  if (solid) viewer.leave(prefs.thumbs, timing.duration);
  if (flat) {
    const before = $("p-sheet").getBoundingClientRect();
    sheet.fit();
    const after = $("p-sheet").getBoundingClientRect();
    $("p-sheet").animate({ transformOrigin: ["0 0", "0 0"], transform: [`translate(${before.left - after.left}px, ${before.top - after.top}px) scale(${before.width / after.width})`, "none"] }, timing);
  }
  picture.classList.add("away");
  if (still.hidden) {
    still.hidden = false;
    still.animate({ opacity: [0, 0, 1] }, { ...timing, easing: "linear" });
  }
  await part.animate({ transform: ["none", over(picture)] }, timing).finished.catch(() => {});
}

/* At once, because the list shows something else now */
export function dismiss() {
  if (dialog.open) end({ focus: false });
}

function end({ focus = true } = {}) {
  closing = false;
  if (!dialog.open) return;
  const id = current?.id;
  dialog.classList.remove("on", "settled");
  dialog.close();
  $("body").inert = false;
  arrival?.stop();
  spins = false;
  applySpin();
  viewer?.close();
  sheet?.close();
  notes.close();
  current = null;
  if (focus) host.closed(id);
}

function applyCut() {
  const axis = dialog.querySelector('[data-cut][aria-pressed="true"]')?.dataset.cut ?? null;
  $("p-cut").disabled = !axis;
  $("p-cuts").classList.toggle("on", Boolean(axis));
  viewer?.cut(axis, Number($("p-cut").value) / 100);
}

async function step(by, isQuick = false) {
  const list = host.list();
  let next = list.findIndex((f) => f.id === current?.id);
  if (next < 0) return;
  next += by;
  if (next >= list.length) await host.more();
  next = host.list()[next];
  if (next && current) show(next, { by, isQuick });
}

const FACTS = [
  ["Type", (f) => f.ext.toUpperCase()],
  ["Volume", (f) => volume(f.facts)],
  ["Pages", (f) => (f.facts.pages > 1 ? f.facts.pages.toLocaleString("en") : "")],
  ["Parts", (f) => (f.facts.parts > 1 ? f.facts.parts.toLocaleString("en") : "")],
  ["Faces", (f) => f.facts.faces?.toLocaleString("en")],
  ["Triangles", (f) => (f.facts.faces ? "" : f.facts.triangles?.toLocaleString("en"))], // STEP files hold none
  ["Points", (f) => f.facts.points?.toLocaleString("en")],
  ["Shown", (f) => (f.facts.thinned ? "Simplified, because the scan is very large" : "")],
  ["Point spacing", (f) => (f.facts.spacing ? `${f.facts.spacing} mm` : "")],
  ["Merged from", (f) => (f.facts.merged ? count(f.facts.merged, "scan") : "")],
  ["Scanner", (f) => f.facts.scanner],
  ["File size", (f) => bytes(f.bytes)],
  ["Changed", (f) => date(f.modified)],
];

function showFacts(file) {
  showMeasures(file);
  $("p-facts").replaceChildren(...FACTS.flatMap(([label, value]) => {
    const text = value(file);
    if (!text || text === "0") return [];
    return [Object.assign(document.createElement("dt"), { textContent: label }), Object.assign(document.createElement("dd"), { textContent: text })];
  }));
}

/* The sides of the part, large, because they are asked for most */
function showMeasures({ facts }) {
  const sides = facts.turn % 2 ? [...facts.size].reverse() : facts.size ?? [], names = sides.length === 2 ? ["Width", "Height"] : ["Width", "Depth", "Height"];
  $("p-measures").hidden = !sides.length;
  $("p-measures").replaceChildren(...sides.map((side, i) => {
    const box = document.createElement("div");
    box.append(Object.assign(document.createElement("b"), { textContent: number(side) }), Object.assign(document.createElement("span"), { textContent: names[i] + (facts.unit ? `, ${facts.unit}` : "") }));
    return box;
  }));
}

/* Four files that look alike, one click away */
async function showAlike(file) {
  $("p-alike").hidden = true;
  if (host.alone || file.status !== "ready") return;
  await pause(300); // someone may only be passing by with the arrow keys
  if (current !== file) return;
  const found = await request(`/api/similar/${file.id}${query({ limit: 5 })}`).catch(() => null);
  const like = found?.results.filter((f) => f.id !== file.id).slice(0, 4) ?? [];
  if (current !== file || !like.length) return;
  $("p-like").replaceChildren(...like.map((other) => {
    const b = Object.assign(document.createElement("button"), { type: "button", title: other.name });
    b.setAttribute("aria-label", other.name);
    const picture = Object.assign(document.createElement("span"), { className: "pic" }), inside = Object.assign(document.createElement("span"), { className: "part" });
    const image = Object.assign(new Image(), { alt: "", crossOrigin: "anonymous", src: thumbUrl(other, prefs.thumbs), onload: () => picture.classList.toggle("dim", !isWire(other, prefs.thumbs) && host.isDim(image)) });
    picture.classList.toggle("wire", isWire(other, prefs.thumbs));
    inside.append(image);
    picture.append(inside);
    b.append(picture);
    b.onclick = () => show(other, { by: 1 });
    return b;
  }));
  $("p-alike").hidden = false;
}

/* The thumbnails have another style now */
export async function restyle() {
  if (!dialog.open || !current) return;
  showAlike(current);
  if (current.status === "ready") await load($("p-still"), current);
}

/* The line at the bottom of the stage, with a progress bar if a share from 0 to 1 is given */
function say(text, share) {
  $("p-note").hidden = !text;
  $("p-note").firstElementChild.textContent = text;
  showShare($("p-share"), share);
}

const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/* The file is only in OneDrive. Let it come down while this window shows it, then show it. */
async function bring(file) {
  const address = `/api/files/${file.id}/fetch`;
  let started = false;
  try {
    say(...line({ stage: "download", done: 0, total: file.bytes }));
    await pause(400); // someone may only be passing by with the arrow keys
    if (current !== file) return;
    let state = await request(address, { method: "POST" });
    started = true;
    while (state.stage === "download" || state.stage === "prepare") {
      say(...line(state));
      await pause(250);
      if (current !== file) return;
      state = await request(address);
      if (current !== file) return;
    }
    if (state.stage === "error") return say(`OneDrive did not deliver this file. Check that OneDrive is running and connected, then open the file again. ${state.error ?? ""}`);
    if (state.stage === "stopped") return say("The download was stopped. Open the file again to continue.");
    const { notes: _, ...fresh } = await request(`/api/files/${file.id}`);
    if (current !== file) return;
    Object.assign(file, fresh);
    host.noted(file);
    await show(file, { fetched: true });
  } catch (e) {
    if (current === file) say(`The file could not be fetched from OneDrive. ${e.message}`);
  } finally {
    if (started && current !== file) request(`${address}/stop`, { method: "POST" }).catch(() => {});
  }
}

const line = (state) => { const { text, share } = fetchText(state); return [text, share]; };

/* The view slides to the next file. Resolves when the old one is out of sight. */
function slideOut(by) {
  const width = stage.clientWidth * 0.35;
  leaving ??= part.animate({ transform: ["none", `translateX(${-by * width}px)`], opacity: [1, 0] }, { duration: 130, easing: "ease-in", fill: "forwards" });
  return leaving.finished.catch(() => {});
}

function slideIn(by) {
  leaving?.cancel();
  leaving = null;
  if (by && !calm.matches) part.animate({ transform: [`translateX(${by * stage.clientWidth * 0.35}px)`, "none"], opacity: [0, 1] }, { duration: 240, easing: EASE });
}

/* `by`: 1 or -1 to come from the right or the left */
export async function show(file, { fetched = false, by = 0, isQuick = false } = {}) {
  if (closing) return;
  current = file;
  const isNew = !dialog.open, still = $("p-still"), slides = !isNew && by && !isQuick && !calm.matches;
  if (slides) {
    if (file.status === "ready") new Image().src = thumbUrl(file, prefs.thumbs); // on its way already
    await slideOut(by);
    if (current !== file) return;
  }
  if (isNew) {
    dialog.show();
    $("body").inert = true;
    (host.alone ? dialog : $("p-close")).focus({ preventScroll: true }); // alone, Enter should press none of the buttons
  }
  dialog.querySelector("aside").scrollTop = fetched ? dialog.querySelector("aside").scrollTop : 0;
  $("p-name").textContent = stem(file);
  $("p-path").textContent = file.path;
  $("p-convert").hidden = !isConvertible(file);
  nameProgram();
  showFacts(file);
  showAlike(file);
  const lost = file.facts.missing_faces, links = file.facts.missing_links;
  if (!host.alone && !fetched) notes.show(file); // someone may be writing while the file comes down
  $("p-unit").textContent = file.status === "long" ? `This PDF has ${count(file.facts.pages, "page")}, more than the limit in Settings. So it is not kept in the gallery.`
    : lost ? `${count(lost, "face")} of this model could not be shown.`
    : links ? missing(links, file.ext)
    : file.facts.missing_cuts ? "Holes, cuts and welds that were made in the assembly itself are not shown here."
    : file.facts.size && !file.facts.unit && file.ext === "blend" ? "This file uses Blender’s own units. They usually stand for millimetres."
    : file.facts.size && !file.facts.unit && file.ext === "dxf" ? "This drawing does not say which unit it uses."
    : file.facts.size && !file.facts.unit ? `${file.ext.toUpperCase()} files do not store a unit. It is usually millimetres.` : "";
  $("p-unit").hidden = !$("p-unit").textContent;
  const list = host.list(), at = list.findIndex((f) => f.id === file.id);
  $("p-prev").disabled = at <= 0;
  $("p-next").disabled = at < 0;

  const canvas = $("p-canvas"), flat = Boolean(file.facts.sheet), tools = $(flat ? "p-pages" : "p-tools");
  const ready = file.status === "ready" || file.status === "long", solid = ready && !file.facts.picture_only;
  canvas.hidden = $("p-sheet").hidden = $("p-tools").hidden = $("p-pages").hidden = $("p-home").hidden = $("p-spins").hidden = $("p-cube").hidden = true;
  $("p-keys").textContent = [
    !solid ? "" : flat ? "Drag to move, scroll to zoom, or use a 3D mouse. On a touchpad or touchscreen, move two fingers to move and spread them to zoom. R turns the page left, Page Up and Page Down change it."
      : "Drag to turn, right-drag to move, scroll to zoom, or use a 3D mouse. On a touchpad or touchscreen, move two fingers to move and spread them to zoom. Home goes back to the default view, F shows the whole part. E and W change the style, P the projection, R turns the part steadily.",
    host.alone ? "I hides these details, Escape closes the window." : "← and → change the file.",
  ].join(" ").trim();
  tools.hidden = !solid;
  tools.classList.add("waiting"); // it takes up its room already
  say("");
  viewer?.close();
  sheet?.close();
  arrival?.stop();
  still.hidden = true;
  frame = null;
  part.classList.remove("dim");
  if (ready && !(host.alone && solid && (!flat || file.facts.turn))) { // a file opened alone has no picture of its model or turned page
    most = solid ? Infinity : 1200;
    if (!(await load(still, file))) return;
    still.hidden = false;
  }
  slideIn(slides ? by : 0);
  const grown = isNew ? grow(file.id) : Promise.resolve();
  const mine = arrival = solid && !flat && !still.hidden && !isQuick ? opening.begin(file, stage, isNew ? 0.75 * GROW : 0) : null;
  if (!solid) {
    if (file.status === "failed") say(`This file cannot be shown. ${file.error ?? ""}`);
    else if (ready) say(file.facts.reason ? `${file.facts.reason}. This is the picture stored in the file.`.replace("..", ".") : PICTURE_ONLY[file.ext] ?? "This file has only a stored picture, no 3D shape.");
    else if (host.alone && file.status === "pending") say("Preparing the preview");
    await grown;
    if (file.status === "online" && current === file) {
      if (fetched) say("The file has arrived, but could not be prepared. Try again in a moment.");
      else await bring(file);
    }
    return;
  }
  try {
    const view = $(flat ? "p-sheet" : "p-canvas");
    const data = flat ? request(`/api/pages/${file.id}`) : download(modelUrl(file));
    data.catch(() => {}); // reported below
    let shown = false;
    const showPages = async () => {
      sheet ??= new Sheet(view, (page, all) => {
        $("p-page").textContent = `${page + 1} of ${all}`;
        $("p-turn").hidden = all < 2;
        dialog.querySelector('[data-turn="-1"]').disabled = page === 0;
        dialog.querySelector('[data-turn="1"]').disabled = page === all - 1;
      });
      if (!(await sheet.show(file, turnedPages((await data).pages, file.facts.turn))) || current !== file) return false;
      view.hidden = false;
      tools.classList.remove("waiting");
      return shown = true;
    };
    const showModel = async () => {
      viewer ??= new Viewer3D(canvas, (right, up, back) => cube.show($("p-cube"), right, up, back));
      viewer.dim = host.isDim(still) && !isWire(file, prefs.thumbs);
      if (!(await viewer.load(data, prefs.parallel)) || current !== file) return false;
      for (const name of ["edges", "hidden"]) dialog.querySelector(`[data-style="${name}"]`).disabled = !viewer.canOutline;
      applyStyle();
      applyCut();
      canvas.style.opacity = 0;
      canvas.hidden = $("p-home").hidden = $("p-spins").hidden = $("p-cube").hidden = false;
      tools.classList.remove("waiting");
      await new Promise((r) => requestAnimationFrame(() => setTimeout(r))); // let the first drawing happen
      return shown = true;
    };
    if (flat) { // the page lies exactly over its picture, only sharper
      const late = setTimeout(() => { if (current === file) say("Loading the page"); }, 600);
      const isThere = await showPages().finally(() => clearTimeout(late));
      if (!isThere) return;
      say("");
    } else {
      const late = setTimeout(() => {
        if (current === file) say(file.facts.triangles > 2_000_000 ? `Loading a large model (${count(file.facts.triangles, "triangle")})` : "Loading 3D view");
      }, 600);
      try {
        if (!((await data).byteLength < LIGHT)) await grown;
        if (current !== file || !(await showModel())) return;
      } finally {
        clearTimeout(late);
      }
      await grown;
      if (current !== file || closing) return;
      say("");
      if (mine) {
        if (!(await mine.show(viewer))) return;
      } else canvas.style.opacity = "";
      if (!mine && !calm.matches) await canvas.animate({ opacity: [0, 1] }, { duration: 160 }).finished.catch(() => {});
      if (current !== file || closing) return;
    }
    still.hidden = true;
    if (!flat) applySpin();
  } catch (e) {
    if (current !== file) return;
    mine?.stop();
    if (e.code === "online_only" && !fetched) return bring(file); // OneDrive took it away since its thumbnail was made
    console.error(e);
    const reason = await request(`/api/files/${file.id}`).then((f) => (f.status === "failed" ? f.error : ""), () => "");
    say(`${flat ? "The page" : "The 3D view"} could not be loaded. ${reason}`);
  }
}

const closed = (program) => `${program} keeps the shape in its own closed format. This is the picture stored in the file.`;
/* Parts of an assembly that are files of their own */
const missing = (links, ext) => /^(sldasm|iam)$/.test(ext) ? `${count(links, "part")} of this assembly ${links === 1 ? "was" : "were"} not found, or could not be read.`
  : `${count(links, "linked part")} of this assembly ${links === 1 ? "is" : "are"} not stored in the file.${ext === "f3d" || ext === "f3z" ? " An F3Z export includes them." : ""}`;

const PICTURE_ONLY = {
  ...Object.fromEntries(["slddrw", "sldblk"].map((e) => [e, closed("SolidWorks")])),
};

async function download(url) {
  const response = await fetch(url);
  if (!response.ok) {
    const { detail } = await response.json().catch(() => ({}));
    throw Object.assign(new Error(`Error ${response.status}`), { code: detail?.code });
  }
  return response.arrayBuffer();
}

/* For a file of which nothing is known */
export function fail(text) {
  if (!dialog.open) dialog.show();
  dialog.classList.add("on");
  $("p-app").parentElement.classList.toggle("unknown", !current);
  say(text);
}

/* Hide the details or bring them back, beside a file that is open alone. The view takes up all the room while something
   moves, so that it changes its size only once and nothing jumps. */
export async function fold(hide) {
  const root = document.documentElement, side = $("p-side"), timing = { duration: 320, easing: "cubic-bezier(.4, 0, .2, 1)", fill: "forwards" };
  const narrow = getComputedStyle(side).position !== "absolute";
  if (narrow || calm.matches || !dialog.open) {
    root.classList.toggle("folded", hide);
    return;
  }
  const flat = !$("p-sheet").hidden && sheet?.pages, still = $("p-still"), page = flat ? $("p-sheet") : still;
  const solid = !$("p-canvas").hidden && viewer?.model, whole = solid && viewer.isWhole;
  const moving = [solid ? part : page, ...stage.querySelectorAll(":scope > :not(#p-part)")].filter((el) => !el.hidden);
  const arrange = (isFolded) => {
    root.classList.toggle("folded", isFolded);
    if (flat) sheet.fit();
    else if (!still.hidden) place(still);
    return { width: stage.clientWidth, boxes: moving.map((el) => el.getBoundingClientRect()) };
  };
  const slim = arrange(false), wide = arrange(true), way = (a, b) => (hide ? [a, b] : [b, a]), height = stage.clientHeight;
  root.classList.add("folding");
  const moves = moving.map((el, i) => {
    const from = slim.boxes[i], to = wide.boxes[i], scale = from.width / to.width;
    if (el === part) return el.animate({ transform: way(`translateX(${(slim.width - wide.width) / 2}px)`, "none") }, timing);
    if (el === page) return el.animate({ transformOrigin: ["0 0", "0 0"], transform: way(`translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${scale})`, "none") }, timing);
    const across = el.matches(".tools") ? (from.left + from.right - to.left - to.right) / 2 : from.left - to.left; // its buttons are in the middle of it
    return el.animate({ translate: way(`${across}px ${from.top - to.top}px`, "0px 0px") }, timing);
  });
  const { top, right: gap, bottom, left } = getComputedStyle(stage, "::before"), ends = way(`${wide.width - slim.width}px`, gap);
  moves.push(side.animate({ transform: way("none", "translateX(100%)") }, timing),
    stage.animate({ right: ends }, { ...timing, pseudoElement: "::before" }),
    stage.animate({ clipPath: ends.map((right) => `inset(${top} ${right} ${bottom} ${left} round 14px)`) }, timing));
  if (whole) viewer.fit({ aspect: (hide ? wide : slim).width / height, ms: timing.duration });
  await Promise.all(moves.map((m) => m.finished)).catch(() => {});
  arrange(hide);
  if (solid) viewer.resize();
  if (flat && hide) sheet.show(sheet.file, sheet.pages, sheet.page).catch(() => {}); // it is larger now, so draw it sharper
  root.classList.remove("folding");
  for (const m of moves) m.cancel();
}

/* Whether a file is open, or this one */
export const isOpen = (file) => dialog.open && (!file || current?.id === file.id);

/* After a change in how the 3D view draws */
export const redraw = () => { viewer?.orbit(); viewer?.draw(); };
