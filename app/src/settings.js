/* The settings: a sheet on the right with a list of sections, each on a page of its own. */
import { ACCENTS } from "./accent.js";
import { pickFolder, request, tauri } from "./api.js";
import { ask } from "./ask.js";
import { bytes, copiesText, count, folderText, problemText } from "./format.js";
import { canHaveMica, prefs, set } from "./prefs.js";
import * as preview from "./preview.js";
import * as programs from "./programs.js";
import * as search from "./search.js";
import * as types from "./types.js";
import * as updates from "./updates.js";

const $ = (id) => document.getElementById(id);
let host = null; // { toast(text), changed() }
let library = null;

export function setup(h) {
  host = h;
  $("s-close").onclick = close;
  // A click beside the settings closes them, and does nothing else unless it is on the title bar
  let swallow = false;
  addEventListener("pointerdown", (e) => {
    swallow = false;
    if (!$("settings").open || e.target.closest("#settings, #open-settings, #status, #menu, #toast, #ask")) return;
    swallow = !e.target.closest("header, #choose");
    close();
  }, true);
  addEventListener("click", (e) => {
    if (swallow) {
      e.stopPropagation();
      e.preventDefault();
    }
    swallow = false;
  }, true);
  for (const b of $("s-list").querySelectorAll(".entry")) b.onclick = () => turnPage(b.dataset.section);
  for (const b of $("settings").querySelectorAll(".back")) b.onclick = () => turnPage("");
  updates.setup(h);
  types.setup(run);
  programs.setup(run, preview.nameProgram);
  search.setup({ toast: h.toast, changed: () => { h.poll(); refresh(); } });
  $("s-add").onclick = addFolder;
  $("s-problem-again").onclick = $("s-rescan").onclick = async () => {
    await run(() => request("/api/rescan?retry_failed=true", { method: "POST" }));
    host.toast("Looking for new and changed files");
  };
  $("s-accent").prepend(...Object.entries(ACCENTS).map(([name, color]) => {
    const b = Object.assign(document.createElement("button"), { type: "button", value: color, title: name });
    b.setAttribute("aria-label", name);
    b.style.setProperty("--c", color);
    return b;
  }));
  for (const [key, read] of CHOICES) {
    $(`s-${key}`).onclick = (e) => {
      const b = e.target.closest("button");
      if (b && read(b.value) !== prefs[key]) {
        set(key, read(b.value));
        if (key === "thumbs") h.restyle();
        if (key === "orbit") h.redraw();
      }
      showChoices();
    };
  }
  $("s-own").oninput = () => {
    set("accent", $("s-own").value);
    showChoices();
  };
  $("s-shaded").onchange = () => set("shaded", $("s-shaded").checked);
  $("s-turning").onchange = () => set("turning", $("s-turning").checked);
  $("s-rim").onchange = () => { set("rim", $("s-rim").checked); showChoices(); h.redraw(); };
  for (const id of ["s-rim-width", "s-rim-detail"]) $(id).addEventListener("input", h.redraw);
  $("s-opening").onchange = () => set("opening", $("s-opening").checked);
  $("s-shadows").onchange = () => { set("occlusion", $("s-shadows").checked); showChoices(); h.redraw(); };
  $("s-shadows-strength").addEventListener("input", h.redraw);
  $("s-pages").onchange = $("s-pages-on").onchange = savePages;
  $("s-copies").onchange = $("s-limit").onchange = saveCopies;
  for (const [id, key] of SLIDERS) $(id).oninput = () => { set(key, Number($(id).value)); showChoices(); };
}

const CHOICES = [["theme", String], ["backdrop", String], ["accent", String], ["scale", Number], ["thumbs", String], ["orbit", String]];
const SLIDERS = [["s-move", "moveSpeed"], ["s-turn", "turnSpeed"], ["s-rim-width", "rimWidth"], ["s-rim-detail", "rimDetail"], ["s-shadows-strength", "occlusionStrength"]];

function showChoices() {
  for (const [key] of CHOICES) for (const b of $(`s-${key}`).querySelectorAll("button")) b.setAttribute("aria-pressed", String(b.value === String(prefs[key])));
  const own = $("s-own").parentElement;
  own.classList.toggle("on", !Object.values(ACCENTS).includes(prefs.accent));
  own.style.setProperty("--c", prefs.accent);
  $("s-own").value = prefs.accent;
  $("s-backdrop").closest(".row").hidden = !canHaveMica;
  $("s-shaded").closest(".row").hidden = !canHaveMica || prefs.backdrop !== "mica";
  $("s-shaded").checked = prefs.shaded;
  $("s-turning").checked = prefs.turning;
  $("s-rim").checked = prefs.rim;
  for (const [id, on] of [["s-rim", prefs.rim], ["s-shadows", prefs.occlusion]]) {
    const card = $(id).closest(".card");
    card.classList.toggle("folded", !on);
    card.querySelector(".rows").inert = !on;
  }
  $("s-opening").checked = prefs.opening;
  $("s-shadows").checked = prefs.occlusion;
  $("s-now-look").textContent = { auto: "Like Windows", light: "Light", dark: "Dark" }[prefs.theme];
  for (const [id, key] of SLIDERS) {
    $(id).value = prefs[key];
    $(id).nextElementSibling.textContent = `${prefs[key]}%`;
  }
}

async function run(action) {
  try {
    await action();
    return true;
  } catch (e) {
    host.toast(e.message);
    return false;
  }
}

const calm = matchMedia("(prefers-reduced-motion: reduce)");

const EASE = "cubic-bezier(.2, .8, .2, 1)";
let page = ""; // the section whose page is open

/* A page comes in from the right over the list, which moves aside a little. Back is the other way round. */
function turnPage(to, { still = false } = {}) {
  if (to === page) return;
  const find = (name) => $(name ? `s-in-${name}` : "s-list"), old = find(page), next = find(to), was = page, back = !to;
  page = to;
  for (const el of [old, next]) for (const a of el.getAnimations()) a.cancel();
  next.hidden = next.inert = false;
  next.scrollTop = to ? 0 : next.scrollTop;
  if (still || calm.matches) old.hidden = true;
  else {
    const [over, under] = back ? [old, next] : [next, old], timing = { duration: 280, easing: EASE }, way = (...at) => (back ? at.reverse() : at);
    old.inert = true;
    [over.style.zIndex, under.style.zIndex] = [1, 0];
    over.animate({ transform: way("translateX(60%)", "none"), opacity: way(0, 1, 1) }, timing);
    under.animate({ transform: way("none", "translateX(-28%)"), opacity: way(1, 0, 0) }, timing).finished.then(() => { if (old !== find(page)) old.hidden = true; }, () => {});
  }
  (back ? $(`s-tab-${was}`) : next.querySelector(".back")).focus({ preventScroll: true });
}

/* One step back: to the list, and from there out */
export const back = () => (page ? turnPage("") : close());

export async function close() {
  if (!$("settings").open) return;
  const had = $("settings").contains(document.activeElement);
  if (!calm.matches) await $("settings").animate({ transform: ["none", "translateX(100%)"] }, { duration: 180, easing: "ease-in" }).finished.catch(() => {});
  $("settings").close();
  if (had) $("open-settings").focus({ preventScroll: true });
}

export const toggle = () => ($("settings").open ? close() : open());

export async function open(section) {
  const isNew = !$("settings").open;
  if (isNew) {
    $("settings").show();
    if (!calm.matches) $("settings").animate({ transform: ["translateX(100%)", "none"] }, { duration: 260, easing: EASE });
  }
  if (isNew || typeof section === "string") turnPage(typeof section === "string" ? section : "", { still: isNew });
  showChoices();
  const mouse = await tauri?.core.invoke("space_mouse_connected").catch(() => false);
  $("s-now-mouse").textContent = mouse ? "Connected" : "Not found";
  $("s-mouse").textContent = mouse ? "Connected" : "No 3D mouse found";
  $("s-mouse-hint").textContent = mouse ? "It moves the model in the preview." : "Plug one in and open Settings again.";
  updates.refresh();
  types.refresh();
  programs.refreshPage();
  await refresh();
}

/* From the button of a file that no program opens yet */
export async function chooseProgram(file) {
  await open("programs");
  programs.focus(file);
}

/* Why the files could not be prepared, above the list of sections */
export function showProblem(error) {
  $("s-problem").hidden = !error;
  if (!error) return;
  const { title, hint } = problemText(error);
  // Only what changed, or a screen reader would say it again and again
  if ($("s-problem-title").textContent !== title) $("s-problem-title").textContent = title;
  if ($("s-problem-hint").textContent !== hint) $("s-problem-hint").textContent = hint;
  $("s-problem-again").hidden = error.code === "reader_missing"; // it is looked for only at the start
}

export async function refresh() {
  if (!$("settings").open) return;
  await run(async () => { library = await request("/api/library"); });
  if (!library) return;
  renew($("s-dirs"), library.dirs, () => library.dirs.map((d) => {
    const li = Object.assign(document.createElement("li"), { className: "row" });
    const text = document.createElement("div");
    text.append(Object.assign(document.createElement("b"), { textContent: d.path }),
      Object.assign(document.createElement("span"), { className: "hint", textContent: folderText(d) }));
    const buttons = Object.assign(document.createElement("div"), { className: "amount" });
    buttons.append(lockButton(d));
    li.append(text, buttons);
    if (!d.listed) return li;
    const remove = Object.assign(document.createElement("button"), { className: "btn", type: "button", textContent: "Take out" });
    remove.title = "Stop showing this folder. The folder and its files stay as they are.";
    remove.onclick = () => save(listed().filter((p) => p !== d.path));
    buttons.append(remove);
    return li;
  }));
  showCopies(library.copies);
  showLong(library);
  $("s-last").textContent = library.last_scan ?? "Not yet";
  $("s-used").textContent = $("s-now-space").textContent = bytes(library.index_bytes);
  $("s-now-folders").textContent = count(listed().length, "folder");
  $("s-now-search").textContent = library.search.models.find((m) => m.name === library.search.chosen)?.title ?? "Built-in search";
  $("s-place").textContent = library.index_dir;
  $("s-notes").textContent = library.notes.files ? `Notes for ${count(library.notes.files, "file")}` : "No notes yet";
  $("s-notes-place").textContent = library.notes.path;
  search.show(library.search);
  $("s-failed-box").hidden = !library.failed.length;
  $("s-failed-title").textContent = `${count(library.failed.length, "file")} cannot be shown`;
  renew($("s-failed"), library.failed, () => library.failed.map((f) => {
    const li = document.createElement("li");
    li.append(Object.assign(document.createElement("b"), { textContent: f.path }), Object.assign(document.createElement("span"), { className: "hint", textContent: f.error }));
    return li;
  }));
}

const listed = () => (library?.dirs ?? []).filter((d) => d.listed).map((d) => d.path);

/* The files in a locked folder cannot be deleted. To lock takes one click, to unlock a second thought */
function lockButton(d) {
  const text = d.locked ? "Locked. Its files cannot be deleted. Click to unlock." : "Not locked. Click to lock, so that its files cannot be deleted.";
  const b = Object.assign(document.createElement("button"), { className: "btn lock", type: "button", title: text });
  b.setAttribute("aria-label", `Lock ${d.path}`);
  b.setAttribute("aria-pressed", String(d.locked));
  b.innerHTML = `<svg viewBox="0 0 20 20" aria-hidden="true"><path class="body" d="M4.5 9h11v8h-11z"/><path d="${d.locked ? "M7 9V6.5a3 3 0 016 0V9" : "M7 9V5.5a3 3 0 015.8-1"}"/></svg>`;
  b.onclick = async () => {
    const lines = [d.path, "Files in it and in its subfolders can then be deleted from Nutfinder. Each time you are asked first."];
    if (d.locked && !(await ask({ title: "Unlock this folder?", lines, action: "Unlock" }))) return;
    await run(() => request("/api/locks", { method: "POST", body: { path: d.path, locked: !d.locked } }));
    await refresh();
    [...$("s-dirs").querySelectorAll(".lock")].find((other) => other.getAttribute("aria-label") === `Lock ${d.path}`)?.focus({ preventScroll: true });
  };
  return b;
}

/* Draw a list again only if something in it changed. This runs every second while the app is busy, and a button that is
   replaced between pressing and letting go loses the click. */
function renew(box, what, make) {
  const state = JSON.stringify(what);
  if (box.dataset.state !== state) box.replaceChildren(...make());
  box.dataset.state = state;
}

function showCopies(copies) {
  const { sizes, note } = copiesText(copies), limit = $("s-limit"), value = String(copies.limit_gb ?? "");
  for (const label of $("s-copies").children) {
    const radio = label.querySelector("input");
    radio.checked = radio.value === copies.kind;
    label.querySelector("output").textContent = sizes[radio.value];
  }
  if (![...limit.options].some((o) => o.value === value)) limit.add(new Option(`${value} GB`, value)); // set by hand in config.json
  if (limit.value !== value) limit.value = value;
  limit.disabled = copies.kind === "none";
  $("s-copies-note").textContent = note;
}

function showLong({ pdf_pages: most, long }) {
  const pages = $("s-pages");
  $("s-pages-on").checked = most != null;
  pages.disabled = most == null;
  if (document.activeElement !== pages) pages.value = most ?? (pages.value || 10); // not under someone's fingers
  $("s-long-box").hidden = !long.length;
  $("s-long-title").textContent = `${count(long.length, "PDF file")} left out`;
  renew($("s-long"), long, () => long.map((f) => {
    const li = document.createElement("li");
    li.append(Object.assign(document.createElement("b"), { textContent: f.path }), Object.assign(document.createElement("span"), { className: "hint", textContent: count(f.pages, "page") }));
    return li;
  }));
}

async function savePages() {
  const field = $("s-pages"), on = $("s-pages-on").checked;
  if (on && !field.disabled && !field.checkValidity()) return void field.reportValidity();
  const pages = on ? field.valueAsNumber || 10 : null;
  if (await run(() => request("/api/pdf-pages", { method: "POST", body: { pages } }))) host.toast(on ? `PDFs over ${count(pages, "page")} are left out` : "All PDFs are shown");
  await refresh();
}

async function saveCopies() {
  const kind = $("s-copies").querySelector("input:checked").value, limit = $("s-limit").value;
  if (await run(() => request("/api/copies", { method: "POST", body: { kind, limit_gb: limit ? Number(limit) : null } }))) host.toast("Saved. The stored copies are changed over in the background.");
  await refresh();
}

export async function save(dirs) {
  if (await run(() => request("/api/library", { method: "POST", body: { source_dirs: dirs } }))) {
    host.changed();
    await refresh();
  }
}

export async function addFolder(path) {
  const picked = typeof path === "string" ? path : await pickFolder();
  if (!picked) return;
  await run(async () => { library = await request("/api/library"); });
  await save([...listed(), picked.trim().replace(/^"|"$/g, "")]);
}
