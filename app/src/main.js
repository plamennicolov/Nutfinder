/* The gallery page: the grid, the status line, and what connects the other parts. */
import * as question from "./ask.js";
import { connect, isWire, request, query, tauri, thumbUrl } from "./api.js";
import { setup as setupBack } from "./back.js";
import { convert } from "./convert.js";
import * as find from "./find.js";
import { count, group, isConvertible, place, size, statusLine, stem } from "./format.js";
import { start as startGlide } from "./glide.js";
import { keepSize } from "./fingers.js";
import * as menu from "./menu.js";
import { load as loadPrefs, prefs, set } from "./prefs.js";
import * as preview from "./preview.js";
import * as programs from "./programs.js";
import { remove } from "./remove.js";
import { ask } from "./search.js";
import * as settings from "./settings.js";
import { finish } from "./startup.js";
import { toast } from "./toast.js";
import * as turning from "./turning.js";
import { checkQuietly } from "./updates.js";
import { setup as setupWindow } from "./window.js";

const $ = (id) => document.getElementById(id);
const main = document.querySelector("main");
const PAGE = 100, MOST = 500; // files asked for at a time
const SIZES = [150, 196, 260, 340]; // of the thumbnails, in pixels
const EASE = "cubic-bezier(.2, .8, .2, 1)";
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const view = { q: "", types: "", folder: "", sort: "modified", similar: null };
let files = [], total = 0, hasMore = false, loading = null, namesOnly = false, understood = [];
let status = null, dirs = [], seenChange = -1, refreshedAt = 0, foldersAt = -1;

/* ---- loading ---- */

function address(offset, limit) {
  const { q, types, folder, sort, similar } = view;
  if (similar) return `/api/similar/${similar.id}${query({ types, folder, offset, limit })}`;
  return `/api/files${query({ q, types, folder, sort, offset, limit })}`;
}

async function load({ more = false, quiet = false } = {}) {
  if (more && (loading || !hasMore)) return loading?.done;
  loading?.abort.abort();
  const abort = new AbortController();
  const mine = loading = { abort };
  mine.done = (async () => {
    if (!quiet) document.body.classList.add("loading");
    try {
      const offset = more ? files.length : 0, { q } = view;
      const wanted = quiet ? Math.max(PAGE, files.length) : PAGE; // a refresh covers everything that was loaded
      const page = await request(address(offset, Math.min(MOST, wanted)), { signal: abort.signal });
      while (page.has_more && page.results.length < wanted) {
        const next = await request(address(page.results.length, Math.min(MOST, wanted - page.results.length)), { signal: abort.signal });
        if (!next.results.length) break;
        page.results.push(...next.results);
        page.has_more = next.has_more;
      }
      const known = new Set();
      page.results = page.results.filter((f) => !known.has(f.id) && known.add(f.id)); // the order may change between two requests
      files = more ? files.concat(page.results.filter((f) => !files.some((g) => g.id === f.id))) : page.results;
      ({ total, has_more: hasMore, names_only: namesOnly = false, understood = [] } = page);
      if (page.conditions && find.text() === q) find.take(page.conditions);
      paint({ move: !more, top: !more && !quiet });
    } catch (e) {
      if (e.name === "AbortError") return;
      if (view.similar && !more) {
        toast(e.message);
        view.similar = null;
        loading = null;
        load();
      } else if (!quiet) message("The files could not be loaded", e.message);
    } finally {
      if (loading === mine) {
        loading = null;
        document.body.classList.remove("loading");
        fill();
      }
    }
  })();
  return mine.done;
}

/* Load the next page while the end of the grid is near the bottom of the window */
function fill() {
  if (hasMore && !loading && $("end").getBoundingClientRect().top < window.innerHeight + 900) load({ more: true });
}

/* ---- grid ---- */

const tiles = new Map(); // file id -> element, reused so that pictures do not flicker

/* Scans are often called Merge_01, so their project says more than their size */
function detailLine(file) {
  const project = file.ext === "revo" && file.shown.split(/[\\/]/).at(-2);
  return [project, size(file.facts)].filter(Boolean).join(" · ") || place(file.shown, dirs);
}

const span = (className, ...inside) => {
  const el = Object.assign(document.createElement("span"), { className });
  el.append(...inside);
  return el;
};

function tile(file) {
  let el = tiles.get(file.id);
  const state = `${file.status}:${file.revision}:${file.shown}:${prefs.thumbs}:${JSON.stringify(file.notes)}`;
  if (el?.dataset.state === state) return el;
  el ??= document.createElement("button");
  tiles.set(file.id, el);
  if (el.querySelector("canvas")) turning.stop();
  Object.assign(el, { type: "button", className: `tile ${file.status}`, title: file.shown });
  Object.assign(el.dataset, { state, id: file.id });
  const picture = span("pic"), part = span("part");
  picture.append(part);
  if (file.status === "ready") {
    part.append(...thumbnail(thumbUrl(file, prefs.thumbs), el.querySelector(".part img:last-of-type")));
    picture.classList.toggle("wait", part.childElementCount === 1 && part.firstChild.matches(".coming"));
    picture.classList.toggle("dim", Boolean(el.querySelector(".pic.dim")));
    picture.classList.toggle("wire", isWire(file, prefs.thumbs));
  } else if (file.status === "pending") picture.classList.add("wait");
  else part.append({ online: "Only in OneDrive", failed: "Cannot be shown" }[file.status]);
  const version = file.notes?.fields.find(([name]) => name === "Version")?.[1];
  if (file.notes) picture.append(span("version", version ?? "Note"));
  // The end of a name often tells files apart, so a long one is shortened in the middle
  const name = stem(file), cut = name.length > 10 ? name.length - 6 : name.length;
  const type = document.createElement("b");
  type.textContent = file.ext.toUpperCase();
  el.replaceChildren(picture, span("name", span("", name.slice(0, cut)), span("", name.slice(cut))), span("detail", type, span("", detailLine(file))));
  return el;
}

/* The picture of a tile. It stays the same element while its address does, for example when a note is changed. A new
   version, such as a turned drawing, comes in over the old one. */
function thumbnail(src, before) {
  if (before?.getAttribute("src") === src) return [before];
  const image = Object.assign(new Image(), { className: "coming", crossOrigin: "anonymous", src, loading: "lazy", decoding: "async", alt: "", draggable: false });
  return before && !before.classList.contains("coming") ? [before, image] : [image];
}

/* Whether a part is so dark that it needs a light outline on the dark background */
const DARK = 75; // of 255, for the average of what is drawn
const small = Object.assign(document.createElement("canvas"), { width: 24, height: 24 }).getContext("2d", { willReadFrequently: true });

export function isDim(image) {
  try {
    small.clearRect(0, 0, 24, 24);
    small.drawImage(image, 0, 0, 24, 24);
    const { data } = small.getImageData(0, 0, 24, 24);
    let sum = 0, seen = 0;
    for (let i = 0; i < data.length; i += 4) {
      sum += (0.21 * data[i] + 0.72 * data[i + 1] + 0.07 * data[i + 2]) * data[i + 3];
      seen += data[i + 3];
    }
    return seen > 0 && sum / seen < DARK;
  } catch {
    return false;
  }
}

/* Let a loaded thumbnail ease in. Those that arrive together follow each other closely, in the order of the grid. One
   that arrives out of sight is simply there, so that nothing is left to do for it while the list is scrolled. */
const STEP = 12, LONGEST = 120; // ms
let nextStart = 0;

async function arrive(image) {
  const { top, bottom } = image.closest(".tile").getBoundingClientRect();
  if (bottom < 0 || top > innerHeight) image.classList.add("at-once");
  else {
    await image.decode().catch(() => {}); // or the first part of the movement would show nothing
    const now = performance.now(), start = Math.min(Math.max(now, nextStart), now + LONGEST);
    nextStart = start + STEP;
    image.style.transitionDelay = `${Math.round(start - now)}ms`;
  }
  const picture = image.closest(".pic");
  picture?.classList.toggle("dim", !picture.classList.contains("wire") && isDim(image));
  picture?.classList.remove("wait");
  image.classList.remove("coming");
  const old = image.previousElementSibling;
  if (old) {
    old.classList.add("leaving");
    setTimeout(() => old.remove(), 400);
  }
}

const headings = new Map(); // text -> element

/* `move`: what stays in the list glides to its new place. `top`: begin at the top again */
function paint({ move = false, top = false } = {}) {
  if (!files.length) return empty();
  finish();
  document.body.classList.remove("bare");
  const wanted = [], dated = view.sort === "modified" && !view.q && !view.similar;
  let before = "";
  for (const file of files) {
    const name = dated ? group(file.modified) : "";
    if (name !== before) {
      before = name;
      if (!headings.has(name)) headings.set(name, Object.assign(document.createElement("h2"), { textContent: name }));
      wanted.push(headings.get(name));
    }
    wanted.push(tile(file));
  }
  if (move) rearrange(() => arrange(wanted, top));
  else arrange(wanted, top);
  const shown = new Set(files.map((f) => f.id));
  for (const id of tiles.keys()) if (!shown.has(id)) tiles.delete(id);
  summary();
}

/* The list is a row of blocks, each a grid of its own with some full lines. The browser leaves out whole blocks that are
   far away, so scrolling costs the same however long the list is. A heading begins a block. */
const LINES = 10, GAP = [10, 8]; // lines in a block, and the space between lines and between tiles, as in style.css
let laid = [], across = 0; // the headings and tiles in order, and how many tiles are beside each other

/* As the browser counts them for the columns of .block */
function columns() {
  const width = $("grid").clientWidth;
  return Math.max(1, Math.floor((width + GAP[1]) / (Math.min(SIZES[prefs.tileSize], 0.45 * width) + GAP[1])));
}

/* Move only what is out of place */
function arrange(wanted, top) {
  const grid = $("grid"), keep = new Set(wanted), focused = document.activeElement, blocks = [];
  laid = wanted;
  across = columns();
  let room = 0;
  for (const el of wanted) {
    const isHeading = el.tagName === "H2";
    if (isHeading || !room) {
      blocks.push([]);
      room = across * LINES;
    }
    blocks.at(-1).push(el);
    if (!isHeading) room--;
  }
  // What goes, goes first, so that nothing that stays has to move for it
  for (const el of grid.querySelectorAll(".block > *")) {
    if (keep.has(el)) continue;
    if (el.contains(focused)) main.focus({ preventScroll: true });
    el.remove();
  }
  for (const el of [...grid.children]) if (!el.matches(".block")) el.remove(); // a message
  blocks.forEach((inside, k) => {
    const block = grid.children[k] ?? grid.appendChild(Object.assign(document.createElement("div"), { className: "block" }));
    let at = block.firstChild;
    for (const el of inside) {
      if (el === at) at = at.nextSibling;
      else block.insertBefore(el, at);
    }
  });
  while (grid.children.length > blocks.length) grid.lastChild.remove();
  if (keep.has(focused) && document.activeElement !== focused) focused.focus({ preventScroll: true }); // it went to another block
  measure();
  if (top) main.scrollTop = 0;
}

/* How high tiles and blocks are that were not drawn yet, or the list would shift while scrolling */
let words = 51, sure = false; // the height of a tile below its picture, until one was measured
function measure() {
  const grid = $("grid"), heading = grid.querySelector("h2");
  if (!grid.querySelector(".tile")) return;
  if (!sure) requestAnimationFrame(() => requestAnimationFrame(() => { // a new tile has its real height only once it is drawn
    const drawn = !sure && [...grid.querySelectorAll(".tile")].find((el) => { const { top, bottom } = el.getBoundingClientRect(); return bottom > 0 && top < innerHeight; });
    if (!drawn) return;
    words = drawn.getBoundingClientRect().height - drawn.getBoundingClientRect().width;
    sure = true;
    measure();
  }));
  const tile = (grid.clientWidth - GAP[1] * (across - 1)) / across + words;
  const title = heading ? measure.title ??= heading.offsetHeight + parseFloat(getComputedStyle(heading).marginTop) + parseFloat(getComputedStyle(heading).marginBottom) + GAP[0] : 0;
  grid.style.setProperty("--tall", `${tile - 8}px`); // without its padding
  for (const block of grid.children) {
    const has = block.firstChild.tagName === "H2", lines = Math.ceil((block.children.length - has) / across);
    block.style.containIntrinsicBlockSize = `${lines * (tile + GAP[0]) - GAP[0] + (has ? title : 0)}px`;
  }
}

/* After a change of the width or of the size of the tiles */
function relay() {
  if (!laid.length || !$("grid").querySelector(".block")) return;
  if (columns() !== across) arrange(laid);
  else measure();
}

/* Let the tiles in sight glide from where they are to where a change puts them. New ones ease in. `by`: how far the whole
   list is moved meanwhile */
function rearrange(change, by = 0, timing = { duration: 320, easing: EASE }) {
  const grid = $("grid"), before = new Map(), { bottom: end, top: begin } = main.getBoundingClientRect();
  const isFirst = !grid.querySelector(".tile");
  const near = (space) => [...grid.children].filter((block) => { const { top, bottom } = block.getBoundingClientRect(); return bottom > begin - space && top < end + space; });
  if (!calm.matches) for (const block of near(400)) for (const el of block.children) before.set(el, el.getBoundingClientRect());
  change();
  relay();
  if (calm.matches || isFirst) return;
  const moves = [], shown = near(0);
  for (const el of shown.flatMap((block) => [...block.children])) {
    const to = el.getBoundingClientRect(), from = before.get(el);
    if (to.top > end) break;
    if (to.bottom < begin) continue;
    if (!from) moves.push([el, null]);
    else if (from.left - by !== to.left || from.top !== to.top || from.width !== to.width) {
      moves.push([el, from.bottom < begin - 400 || from.top > end + 400 ? null : `translate(${from.left - to.left - by}px, ${from.top - to.top}px) scale(${el.matches(".tile") ? from.width / to.width : 1})`]);
    }
  }
  const glides = moves.map(([el, from], i) => {
    if (from) return el.animate({ transformOrigin: ["0 0", "0 0"], transform: [from, "none"] }, timing);
    return el.animate({ opacity: [0, 1], transform: ["scale(.94)", "none"] }, { duration: 240, delay: Math.min(120, 30 + 8 * i), easing: EASE, fill: "backwards" });
  });
  // A block cuts off what leaves it, and tiles come from others
  const turn = rearrange.turn = (rearrange.turn ?? 0) + 1;
  for (const block of grid.children) block.classList.toggle("open", glides.length > 0 && shown.includes(block));
  Promise.allSettled(glides.map((a) => a.finished)).then(() => {
    if (turn === rearrange.turn) for (const block of grid.querySelectorAll(".open")) block.classList.remove("open");
  });
}

function message(title, text, action) {
  finish();
  tiles.clear();
  laid = [];
  turning.stop();
  const box = document.createElement("div");
  box.className = "message";
  box.append(Object.assign(document.createElement("h2"), { textContent: title }), Object.assign(document.createElement("p"), { textContent: text }));
  if (action) box.append(action);
  document.body.classList.toggle("bare", Boolean(status && !status.has_dirs));
  $("grid").replaceChildren(box);
  summary();
}

function empty() {
  if (status && !status.has_dirs) {
    const add = Object.assign(document.createElement("button"), { className: "btn primary", type: "button", textContent: "Add a CAD folder" });
    add.onclick = () => settings.addFolder();
    message("No CAD folders yet", "Choose a folder with CAD files. Nutfinder never changes the files in it.", add);
  } else if (status?.busy) message("Looking for CAD files", "They appear here as soon as they are found.");
  else if (view.q || view.types || view.folder || view.similar) message("No matching files", ["downloading", "loading"].includes(status?.model) ? "Until the search model is ready, only words are compared: names, notes, folders and texts." : "Try other words or fewer filters.");
  else message("No CAD files found", "The chosen folders hold no files this app knows.");
}

function summary() {
  const words = find.words(), ranked = words && !(namesOnly || understood.length);
  $("title").textContent = view.similar ? `Similar to ${stem(view.similar)}`
    : words ? `${ranked ? "Best matches for " : ""}“${words}”`
    : view.folder ? find.folderName(view.folder) : view.types ? find.typeName(view.types) : "All files";
  $("summary").textContent = files.length && !ranked && !view.similar ? count(total, "file") : "";
  for (const b of $("sort").children) {
    b.disabled = Boolean(words || view.similar); // the best match comes first
    b.setAttribute("aria-pressed", String(!b.disabled && b.value === view.sort));
  }
}

/* ---- changing the view ---- */

function change(patch) {
  Object.assign(view, patch);
  if (preview.isOpen()) preview.dismiss();
  find.show();
  if ("folder" in patch || "types" in patch) {
    find.paint();
    find.refresh().catch(() => {});
  }
  load();
}

const findSimilar = (file) => change({ similar: file, q: "" });
const showAll = () => change({ q: "", similar: null, types: "", folder: "" });

function showSize() {
  $("grid").style.setProperty("--size", `${SIZES[prefs.tileSize]}px`);
  $("tile-size").value = prefs.tileSize;
}

/* ---- status ---- */

async function poll() {
  if (poll.off) return;
  let wait = 3000;
  try {
    const before = status;
    status = await request("/api/status");
    find.setTypes(status.types);
    const line = statusLine(status);
    $("status").dataset.state = line.state;
    $("status-text").textContent = line.text;
    showRing(line.share);
    $("status").title = [status.scan_error?.detail, status.model_error?.detail, ...status.offline.map((d) => `Cannot reach ${d}`)].filter(Boolean).join("\n") || "Open settings";
    settings.showProblem(status.scan_error);
    if (line.state === "busy") wait = 1000;
    if (line.state === "busy" || before?.busy) settings.refresh(); // its sizes are live
    if (status.model === "ask") ask();
    if (!before || before.has_dirs !== status.has_dirs || status.change !== foldersAt && Date.now() - folders.at > 2500) {
      foldersAt = status.change;
      folders.at = Date.now();
      await folders();
    }
    const modelReady = before && before.model !== "ready" && status.model === "ready";
    if (!before || modelReady && view.q) await load({ quiet: Boolean(before) });
    else if (status.change !== seenChange || before.busy !== status.busy) {
      // New thumbnails: refresh what is on screen, but not under the feet of someone reading search results
      if (!loading && Date.now() - refreshedAt > 2500 && !preview.isOpen()) {
        refreshedAt = Date.now();
        seenChange = status.change;
        if (!(view.q || view.similar) || !files.length) await load({ quiet: true });
      }
    }
  } catch (e) {
    $("status").dataset.state = "error";
    $("status-text").textContent = "The background service has stopped";
    showRing();
    $("status").title = e.message;
    if (document.body.classList.contains("starting")) message("The files could not be loaded", e.message);
  }
  if (!poll.off) poll.timer = setTimeout(poll, wait);
}

/* A small ring in the title bar fills up while something is under way */
function showRing(share) {
  $("status").classList.toggle("measured", share != null);
  $("ring").style.strokeDasharray = `${100 * (share ?? 0)} 100`;
}

folders.at = 0;
async function folders() {
  dirs = (await request("/api/library")).dirs.map((d) => d.path);
  if (view.folder && !dirs.some((d) => view.folder.startsWith(d))) view.folder = "";
  await find.refresh();
}

/* ---- start ---- */

function wire() {
  view.sort = prefs.sort;
  showSize();
  setupWindow();
  setupBack(back);
  menu.setup({ toast, choose: settings.chooseProgram });
  find.setup({ view, change, rearrange, columns });
  turning.setup($("grid"), { file: fileOf, isBusy: () => preview.isOpen() || menu.isOpen() || document.body.classList.contains("loading") });
  $("home").onclick = showAll;
  $("sort").onclick = (e) => {
    if (!e.target.value || e.target.value === view.sort) return;
    set("sort", e.target.value);
    change({ sort: e.target.value });
  };
  $("tile-size").oninput = () => {
    turning.stop();
    set("tileSize", Number($("tile-size").value));
    rearrange(showSize);
    fill();
  };
  $("status").onclick = $("open-settings").onclick = () => settings.toggle();
  $("grid").onclick = (e) => {
    const file = fileOf(e.target.closest(".tile"));
    if (file) open(file);
  };
  $("grid").oncontextmenu = (e) => {
    const el = e.target.closest(".tile"), file = fileOf(el);
    if (!file) return;
    e.preventDefault();
    turning.stop();
    const box = el.getBoundingClientRect(), byKey = e.button !== 2;
    menu.open([
      ["Open", "Enter", () => open(file)],
      ...(file.status === "ready" ? [["Find similar", "S", () => findSimilar(file)]] : []),
      [programs.label(file), "", () => menu.openWith(file, "app")],
      ["Show in folder", "", () => menu.openWith(file, "folder")],
      ["Copy path", "Ctrl C", () => menu.copyPath(file)],
      ...(isConvertible(file) ? [["Convert to STEP…", "", () => convert(file)]] : []),
      ["Delete", "Del", () => removeFile(file)],
    ], byKey ? box.left + 40 : e.clientX, byKey ? box.top + 40 : e.clientY, el);
  };
  $("grid").addEventListener("load", (e) => { if (e.target.matches(".part img.coming")) arrive(e.target); }, true);
  $("grid").addEventListener("error", (e) => {
    if (e.target.tagName !== "IMG") return;
    e.target.closest(".pic").classList.remove("wait");
    e.target.remove();
  }, true);
  main.addEventListener("scroll", fill, { passive: true });
  addEventListener("resize", fill);
  new ResizeObserver(relay).observe($("grid"));
  addEventListener("keydown", keys);
  const noted = (file) => {
    files = files.map((f) => (f.id === file.id ? { ...f, status: file.status, notes: file.notes, facts: file.facts, revision: file.revision } : f));
    if (tiles.has(file.id)) paint();
  };
  const installing = () => {
    clearTimeout(poll.timer);
    poll.off = true;
  };
  const installFailed = (e) => {
    toast(String(e?.message ?? e));
    if (poll.off) setTimeout(() => location.reload(), 3500); // the old version goes on with a new service
  };
  settings.setup({ toast, restyle: () => { turning.stop(); if (files.length) paint(); preview.restyle(); }, redraw: preview.redraw, poll: () => { clearTimeout(poll.timer); poll(); }, installing, installFailed, changed: () => { change({ q: "", similar: null }); } });
  preview.setup({
    remove: removeFile, list: () => files, more: () => load({ more: true }), similar: findSimilar, toast, noted,
    picture: (id) => {
      const el = tiles.get(id);
      if (!el?.isConnected) return null;
      el.scrollIntoView({ block: "nearest" });
      return el.querySelector(".pic");
    },
    closed: (id) => (tiles.get(id) ?? main).focus({ preventScroll: true }),
    isDim,
  });
  tauri?.webviewWindow.getCurrentWebviewWindow().listen("show-file", showWanted);
  tauri?.webview.getCurrentWebview().onDragDropEvent(async ({ payload }) => {
    if (payload.type !== "drop") return;
    const found = (await request("/api/folders", { method: "POST", body: { paths: payload.paths } })).folders;
    if (!found.length) return toast("Drop a folder here to add it to the gallery");
    for (const path of found) await settings.addFolder(path);
  });
}

const fileOf = (el) => files.find((f) => String(f.id) === el?.dataset.id);

function open(file) {
  turning.stop();
  preview.show(file);
}

/* Ask, move the file to the Recycle Bin, and close the gap. An open file makes way for the one after it */
async function removeFile(file) {
  const had = tiles.get(file.id)?.contains(document.activeElement);
  const beside = () => { const at = files.findIndex((f) => f.id === file.id); return at < 0 ? null : files[at + 1] ?? files[at - 1]; };
  const before = beside();
  if (!(await remove(file))) return;
  const next = beside() ?? files.find((f) => f.id === before?.id); // a refresh may have been faster
  if (files.some((f) => f.id === file.id)) {
    files = files.filter((f) => f.id !== file.id);
    total--;
  }
  turning.stop();
  paint({ move: true });
  if (preview.isOpen(file)) {
    if (next) preview.show(next, { by: 1 });
    else preview.dismiss();
  }
  if (had && next) tiles.get(next.id)?.focus({ preventScroll: true });
  fill();
}

/* What is on top closes, or goes one step back. False if only the list is there */
function back() {
  if (question.isOpen()) question.close();
  else if (menu.isOpen()) menu.close();
  else if ($("choose").open) $("choose").close();
  else if ($("settings").open) settings.back();
  else if (preview.isOpen()) preview.close();
  else return false;
  return true;
}

function keys(e) {
  if (e.defaultPrevented) return;
  const field = e.target.matches("input:not([type=range], [type=radio], [type=checkbox]), textarea, select");
  if (e.key === "Escape") {
    if (!back() && !field && (view.q || view.similar)) change({ q: "", similar: null });
    return;
  }
  if (field || $("choose").open || question.isOpen()) return;
  if (e.key === "/" || (e.ctrlKey && e.key.toLowerCase() === "k")) {
    e.preventDefault();
    $("q").select();
    return;
  }
  if (e.ctrlKey && e.key.toLowerCase() === "b" && !preview.isOpen()) {
    e.preventDefault();
    find.toggleSide();
    return;
  }
  if ($("settings").contains(e.target)) return;
  if (preview.isOpen()) return preview.keys(e);
  const file = fileOf(e.target.closest(".tile"));
  if (!file) return;
  if (e.key.startsWith("Arrow")) moveFocus(e);
  else if (e.ctrlKey && e.key.toLowerCase() === "c" && !String(getSelection())) menu.copyPath(file);
  else if (e.key === "Delete" && !e.repeat && !e.ctrlKey && !e.altKey && !e.shiftKey) removeFile(file);
  else if (!e.ctrlKey && !e.altKey && e.key.toLowerCase() === "s" && file.status === "ready") findSimilar(file);
  else return;
  e.preventDefault();
}

/* To the tile beside this one, or to the nearest one in the line above or below */
function moveFocus(e) {
  const all = [...$("grid").querySelectorAll(".tile")], i = all.indexOf(e.target), here = e.target.getBoundingClientRect();
  const by = /Left|Up/.test(e.key) ? -1 : 1;
  let to = all[i + by];
  if (/Up|Down/.test(e.key)) {
    let line = null, best = Infinity;
    to = null;
    for (let k = i + by; all[k]; k += by) {
      const box = all[k].getBoundingClientRect(), beside = Math.abs(box.left - here.left);
      if (Math.abs(box.top - here.top) < 5) continue;
      line ??= box.top;
      if (Math.abs(box.top - line) > 5) break;
      if (beside < best) [best, to] = [beside, all[k]];
    }
  }
  to?.focus();
}

const START_ERRORS = {
  root_not_writable: "The app cannot write to its own folder. Move it to a normal folder.",
};

/* A file that was sent here from its own window */
let connected = false;

async function showWanted() {
  const path = connected && await tauri?.core.invoke("wanted_file");
  if (!path) return;
  try {
    if ($("settings").open) await settings.close();
    const file = await request(`/api/file-at${query({ path })}`);
    open(file);
  } catch (e) {
    toast(e.message);
  }
}

async function start() {
  loadPrefs();
  wire();
  startGlide();
  keepSize();
  main.focus({ preventScroll: true });
  try {
    await connect();
    connected = true;
    poll();
    programs.refresh();
    showWanted();
    setTimeout(checkQuietly, 8000);
  } catch (e) {
    stopped(e);
  }
}

function stopped(e) {
  clearTimeout(poll.timer);
  poll.off = true;
  for (const d of document.querySelectorAll("dialog[open]")) d.close();
  $("status").dataset.state = "error";
  $("status-text").textContent = "Not running";
  showRing();
  const again = Object.assign(document.createElement("button"), { className: "btn primary", type: "button", textContent: "Start again" });
  again.onclick = async () => { await tauri.core.invoke("start_gallery"); location.reload(); };
  message("The app is not running", `${START_ERRORS[e?.code] ?? "The background service did not start."} ${e?.detail ?? e?.message ?? ""}`, tauri && again);
}

start();
