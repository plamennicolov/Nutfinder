/* What narrows the list: the search field, where conditions such as "under 100 mm" become labels, and the folders and file
   types on the left. */
import { query, request } from "./api.js";
import { TYPES } from "./format.js";
import { prefs, set } from "./prefs.js";

const $ = (id) => document.getElementById(id);
const PAUSE = 250; // ms after the last letter until the search begins
const EXAMPLES = ["bracket under 100 mm", "stl from last month", "assembly with more than 20 parts", "drawing newer than 2 weeks"];
const calm = matchMedia("(prefers-reduced-motion: reduce)"), narrow = matchMedia("(max-width: 860px)");
const make = (tag, props, ...children) => {
  const el = Object.assign(document.createElement(tag), props);
  el.append(...children);
  return el;
};

let host = null; // { view, change(patch), rearrange(change), columns() }

/* ---- the search field ---- */

let labels = [], committed = false, timer = null; // labels: { label, words }

export const words = () => $("q").value.trim();
/* The whole search as the service reads it */
export const text = () => [words(), ...labels.map((l) => l.words)].filter(Boolean).join(" ");

function search(whole) {
  clearTimeout(timer);
  committed = whole;
  $("clear").hidden = !text() && !host.view.similar;
  if (text() !== host.view.q || (text() && host.view.similar)) host.change({ q: text(), similar: null });
  else if (whole && last) take(last);
}

/* The service has said which words of the search are conditions. They leave the text and become labels: after a space those
   with a number, which are complete then, and the others when the search is finished. */
let last = null;

export function take(conditions) {
  last = conditions;
  const field = $("q"), known = labels.map((l) => l.words), done = committed || document.activeElement !== field;
  if (!done && !field.value.endsWith(" ")) return;
  let rest = field.value;
  for (const { label, words: some } of conditions) {
    const at = known.indexOf(some);
    if (at >= 0) {
      known.splice(at, 1);
      continue;
    }
    const pattern = new RegExp(`(^|\\s)${some.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/\s+/g, "\\s+")}(?=$|[\\s,])`, "i");
    if (!done && !/\d/.test(some) || !pattern.test(rest)) continue;
    rest = rest.replace(pattern, "$1");
    labels.push({ label, words: some });
  }
  rest = rest.replace(/\s+/g, " ").replace(/^[\s,]+/, "");
  if (done) rest = rest.replace(/^(?:and|or)$|^(?:and|or)\s|\s(?:and|or)$/gi, "").trim();
  if (rest !== field.value && labels.length) field.value = rest;
  host.view.q = text();
  paintLabels();
}

function paintLabels() {
  const { similar } = host.view, all = labels.map((l) => [l.label, () => { labels = labels.filter((o) => o !== l); }]);
  if (similar) all.push([`Similar to ${similar.name}`, null]);
  const state = JSON.stringify(all);
  if ($("labels").dataset.state !== state) $("labels").replaceChildren(...all.map(([name, remove]) => {
    const b = make("button", { type: "button", className: "label", title: "Take off" }, make("span", { textContent: name }), "×");
    b.setAttribute("aria-label", `Take off ${name}`);
    b.onclick = () => {
      remove?.();
      paintLabels();
      host.change({ q: text(), similar: null });
    };
    return b;
  }));
  $("labels").dataset.state = state;
  $("clear").hidden = !text() && !similar;
}

/* After a change from elsewhere, for example "Find similar" */
export function show() {
  if (host.view.q !== text()) {
    labels = [];
    last = null;
    $("q").value = host.view.q;
  }
  paintLabels();
}

function hints(on) {
  $("hints").hidden = !on || Boolean(text()) || Boolean(host.view.similar);
}

/* ---- folders and types ---- */

let counts = null; // { types: { step: 3 }, folders: [{ path, files, top }] }
const opened = new Set(); // folders whose own folders are in sight
let asked = 0;

const parts = (path) => path.split(/[\\/]/).filter(Boolean);
const lastPart = (path) => parts(path).pop() ?? path;
const parentOf = (path) => path.replace(/[\\/]+$/, "").replace(/[\\/][^\\/]*$/, "");

export const typeName = (type) => TYPES[type] ?? type;
export const folderName = lastPart;

export async function refresh() {
  const mine = ++asked, { types, folder } = host.view;
  const found = await request(`/api/counts${query({ types, folder })}`);
  if (mine !== asked) return;
  const roots = found.folders.filter((f) => f.top);
  if (!counts && roots.length === 1) opened.add(roots[0].path);
  counts = found;
  paint();
}

/* Folders in sight, from the top down: { path, files, depth, more } */
export function tree(folders, isOpen) {
  const below = new Map();
  for (const f of folders) {
    const key = f.top ? "" : parentOf(f.path);
    if (!below.has(key)) below.set(key, []);
    below.get(key).push(f);
  }
  const out = [], names = new Intl.Collator("en", { numeric: true, sensitivity: "base" });
  const add = (key, depth) => {
    for (const f of (below.get(key) ?? []).sort((a, b) => names.compare(lastPart(a.path), lastPart(b.path)))) {
      const own = f.path.replace(/[\\/]+$/, ""), more = below.has(own);
      out.push({ path: f.path, files: f.files, depth, more });
      if (more && isOpen(f.path)) add(own, depth + 1);
    }
  };
  add("", 0);
  return out;
}

export function paint() {
  if (!counts) return;
  const { types, folder } = host.view;
  for (let up = parentOf(folder); folder && up && up !== parentOf(up); up = parentOf(up)) opened.add(up);
  const row = (kind, value, name, n, { depth = 0, more } = {}) => {
    const b = make("button", { type: "button", className: `pick${n ? "" : " none"}`, value, title: kind === "folder" ? value : "" }, make("span", { textContent: name }), make("span", { textContent: n.toLocaleString("en") }));
    b.dataset.kind = kind;
    b.setAttribute("aria-pressed", String(host.view[kind === "folder" ? "folder" : "types"] === value));
    const line = make("div", { className: "line" }, b);
    if (kind === "folder" && value) {
      line.style.setProperty("--depth", depth);
      const arrow = make("button", { type: "button", className: "arrow", value, hidden: !more });
      arrow.innerHTML = '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M7 5l5 5-5 5"/></svg>';
      arrow.setAttribute("aria-expanded", String(opened.has(value)));
      arrow.setAttribute("aria-label", `Folders in ${name}`);
      line.prepend(arrow);
    }
    return line;
  };
  const renew = (box, state, lines) => { // a button replaced between pressing and letting go would lose the click
    const text = JSON.stringify(state);
    if (box.dataset.state === text) return;
    const focused = box.contains(document.activeElement) && [document.activeElement.className, document.activeElement.value];
    box.replaceChildren(...lines());
    box.dataset.state = text;
    if (focused) [...box.querySelectorAll("button")].find((b) => b.value === focused[1] && b.className.split(" ")[0] === focused[0].split(" ")[0])?.focus({ preventScroll: true });
  };
  const seen = tree(counts.folders, (path) => opened.has(path)), roots = counts.folders.filter((f) => f.top);
  renew($("folders"), [seen, [...opened], folder], () => [
    row("folder", "", "All folders", roots.reduce((n, f) => n + f.files, 0)),
    ...seen.map((f) => row("folder", f.path, lastPart(f.path), f.files, f))]);
  const present = Object.keys(TYPES).filter((t) => counts.types[t] || t === types || host.present?.includes(t));
  renew($("types"), [present, counts.types, types], () => [
    row("types", "", "All types", Object.values(counts.types).reduce((a, b) => a + b, 0)),
    ...present.map((t) => row("types", t, TYPES[t], counts.types[t] ?? 0))]);
  for (const [name, chosen] of [["folders", folder && lastPart(folder)], ["types", types && TYPES[types]]]) section(name).querySelector(".chosen").textContent = chosen;
}

const section = (name) => $("side").querySelector(`[data-fold="${name}"]`);

function fold(name, close) {
  const el = section(name);
  el.classList.toggle("folded", close);
  el.querySelector(".rows").inert = close;
  el.querySelector("h2 button").setAttribute("aria-expanded", String(!close));
}

function showSide(on) {
  const shown = narrow.matches ? on === "over" : prefs.side;
  $("body").classList.toggle("no-side", !shown);
  $("side").inert = !shown;
  $("filters").setAttribute("aria-expanded", String(shown));
}

/* The sidebar and everything beside it move as one, and the thumbnails glide to their new places at the same pace */
export function toggleSide() {
  if (narrow.matches) return showSide($("body").classList.contains("no-side") ? "over" : "");
  const width = $("side").offsetWidth, main = document.querySelector("main"), timing = { duration: 320, easing: "cubic-bezier(.4, 0, .2, 1)" };
  set("side", !prefs.side);
  const by = prefs.side ? -width : width;
  host.rearrange(() => showSide(), by, timing);
  (prefs.side ? $("hide") : $("filters")).focus({ preventScroll: true });
  if (calm.matches) return;
  main.classList.toggle("wide", prefs.side); // beside the sidebar that comes in, the list still reaches the edge of the window
  const moves = [$("side"), main].map((el) => el.animate({ transform: [`translateX(${by}px)`, "none"] }, timing));
  moves[1].finished.catch(() => {}).then(() => main.classList.remove("wide"));
  for (const el of [$("sort"), $("scale")]) el.animate({ transform: [`translateX(${-by}px)`, "none"] }, timing); // these stay where they are
  if (prefs.side) return;
  $("filters").animate({ opacity: [0, 0, 1] }, timing);
  for (const el of [$("title"), $("summary")]) el.animate({ transform: [`translateX(${-$("filters").offsetWidth - 14}px)`, "none"] }, timing);
}

/* Width of the sidebar. The thumbnails glide only when another number of them fits beside each other. */
const USUAL = 222;
let widest = () => 480;

function showWidth(px) {
  const width = Math.round(Math.max(160, Math.min(480, widest(), px)));
  const apply = (v) => $("body").style.setProperty("--side-width", `${v}px`), before = $("grip").ariaValueNow ?? USUAL;
  if (width === +before) return width;
  const old = host.columns();
  apply(width);
  if (host.columns() !== old) {
    apply(before);
    host.rearrange(() => apply(width));
  }
  $("grip").ariaValueNow = width;
  return width;
}

function setupGrip() {
  const grip = $("grip"), side = $("side");
  widest = () => Math.floor(innerWidth * 0.45);
  grip.ariaValueNow = prefs.sideWidth;
  $("body").style.setProperty("--side-width", `${prefs.sideWidth}px`);
  let pull = null; // { x, from, zoom, to, frame }
  const end = (keep) => {
    if (!pull) return;
    cancelAnimationFrame(pull.frame);
    const width = showWidth(keep ? pull.to : pull.from);
    if (keep && pull.to !== pull.from) set("sideWidth", width);
    pull = null;
    grip.classList.remove("on");
    document.documentElement.classList.remove("pulling");
  };
  grip.onpointerdown = (e) => {
    if (e.button) return;
    e.preventDefault(); // no text gets selected
    grip.focus({ preventScroll: true }); // for Escape
    grip.setPointerCapture(e.pointerId);
    const from = side.offsetWidth;
    pull = { x: e.clientX, from, to: from, zoom: side.getBoundingClientRect().width / from, frame: 0 };
    grip.classList.add("on");
    document.documentElement.classList.add("pulling");
  };
  grip.onpointermove = (e) => {
    if (!pull) return;
    pull.to = pull.from + (e.clientX - pull.x) / pull.zoom;
    cancelAnimationFrame(pull.frame);
    pull.frame = requestAnimationFrame(() => pull && showWidth(pull.to));
  };
  grip.onpointerup = () => end(true);
  grip.onlostpointercapture = grip.onpointercancel = () => end(false);
  grip.ondblclick = () => set("sideWidth", showWidth(USUAL));
  grip.onkeydown = (e) => {
    const step = { ArrowLeft: -16, ArrowRight: 16 }[e.key];
    if (e.key === "Escape" && pull) end(false);
    else if (step || e.key === "Home") set("sideWidth", showWidth(step ? side.offsetWidth + step : USUAL));
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
}

/* `present`: the types the gallery has at all */
export function setTypes(present) {
  if (host.present?.join() === present.join()) return;
  host.present = present;
  paint();
}

export function setup(h) {
  host = h;
  $("search").onsubmit = (e) => {
    e.preventDefault();
    hints(false);
    search(true);
    $("q").blur();
  };
  $("q").oninput = () => {
    committed = false;
    hints(true);
    clearTimeout(timer);
    timer = setTimeout(search, PAUSE, false);
    $("clear").hidden = false;
  };
  $("q").onfocus = () => hints(true);
  $("q").onblur = () => search(true);
  $("q").onkeydown = (e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      hints(false);
      $("q").blur();
    } else if (e.key === "Backspace" && !$("q").value && labels.length) {
      const { words: some } = labels.pop();
      $("q").value = `${some} `; // back into the text, to be changed
      paintLabels();
      e.preventDefault();
      $("q").oninput();
    }
  };
  $("clear").onclick = () => {
    labels = [];
    last = null;
    $("q").value = "";
    host.change({ q: "", similar: null });
    $("q").focus();
  };
  $("search").addEventListener("pointerdown", (e) => { if (e.target.closest("#hints, #clear, #labels")) e.preventDefault(); }); // the field keeps the keyboard
  $("hints").append(...EXAMPLES.map((example) => {
    const b = make("button", { type: "button", textContent: example, tabIndex: -1 });
    b.onclick = () => {
      $("q").value = example;
      hints(false);
      search(true);
    };
    return b;
  }));
  addEventListener("pointerdown", (e) => {
    if (!e.target.closest("#search")) hints(false);
    if (narrow.matches && !e.target.closest("#side, #filters")) showSide();
  });
  $("side").onclick = (e) => {
    const b = e.target.closest("button");
    if (!b?.closest("section")) return;
    const name = b.closest("section").dataset.fold;
    if (b.matches(".arrow")) {
      if (!opened.delete(b.value)) opened.add(b.value);
      paint();
    } else if (b.matches(".pick")) host.change({ [b.dataset.kind]: b.value });
    else {
      const close = !prefs.folded.includes(name);
      set("folded", close ? [...prefs.folded, name] : prefs.folded.filter((n) => n !== name));
      fold(name, close);
    }
  };
  for (const name of prefs.folded) fold(name, true);
  $("filters").onclick = $("hide").onclick = toggleSide;
  setupGrip();
  narrow.addEventListener("change", () => showSide());
  showSide();
}
