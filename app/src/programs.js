/* The programs that open files from the gallery: what the button is called, and the page of the settings where they are chosen. */
import { request, tauri } from "./api.js";
import { TYPES, count, programFor, usualText } from "./format.js";

const $ = (id) => document.getElementById(id);
const OTHER = "?"; // no path looks like this
let run = null, told = null;
let kinds = null; // as the service describes them, once it did
let offered = {};

export function setup(runner, changed) { // shows what went wrong; is called when a button may have another name
  run = runner;
  told = changed;
  addEventListener("focus", () => refresh()); // the usual program may have been changed in Windows
}

/* What the button says for this file */
export function label(file) {
  if (!kinds) return "Open in its program";
  const name = programFor(file.path, kinds);
  return name ? `Open in ${name}` : "Choose a program to open it";
}

/* Whether a program opens this file. Until the service has answered, one probably does, so that the buttons do not change places. */
export const isKnown = (file) => !kinds || Boolean(programFor(file.path, kinds));

export async function refresh() {
  try {
    take((await request("/api/programs")).kinds);
  } catch { /* the names stay as they are */ }
}

function take(next) {
  if (JSON.stringify(next) === JSON.stringify(kinds)) return;
  kinds = next;
  show();
  told();
}

/* When the settings open. Asking Windows for all programs takes a moment, so the page is filled twice */
export async function refreshPage() {
  await refresh();
  show();
  const all = await request("/api/programs/offered").catch(() => null);
  if (!all) return;
  offered = all;
  show();
}

/* Go to the choice for this file */
export function focus(file) {
  const kind = kinds?.find((k) => ending(file.path) in k.usual)?.kind;
  const select = [...$("s-programs").querySelectorAll("select")].find((s) => s.name === kind);
  select?.scrollIntoView({ block: "center" });
  select?.focus({ preventScroll: true });
}

const ending = (path) => path.split(".").pop().toLowerCase();

function show() {
  if (!kinds) return;
  const box = $("s-programs"), state = JSON.stringify([kinds, offered]);
  if (box.dataset.state === state) return;
  box.dataset.state = state;
  if (!box.children.length) box.append(...kinds.map(row));
  kinds.forEach((kind, i) => fill(box.children[i].querySelector("select"), kind));
  const chosen = kinds.filter((kind) => kind.chosen).length;
  $("s-now-programs").textContent = chosen ? `${count(chosen, "file type")} chosen` : "As in Windows";
}

function fill(select, { kind, chosen, usual }) {
  const own = offered[kind] ?? [], paths = new Set(own.map((p) => p.path));
  const others = Object.values(offered).flat().filter((p) => p.path.includes("\\") && !paths.has(p.path) && paths.add(p.path)).sort((a, b) => a.name.localeCompare(b.name));
  // Apps from the Microsoft Store have no path, and open only the types they are made for
  const option = ({ name, path }) => new Option(name, path);
  const list = [new Option(usualText(usual), ""), ...own.map(option)];
  if (chosen && !paths.has(chosen.path)) list.push(option(chosen));
  if (others.length) {
    const group = Object.assign(document.createElement("optgroup"), { label: "For other file types" });
    group.append(...others.map(option));
    list.push(group);
  }
  list.push(new Option("Another program…", OTHER));
  select.replaceChildren(...list);
  select.value = chosen?.path ?? "";
}

function row({ kind, usual }) {
  const line = Object.assign(document.createElement("label"), { className: "row" });
  const text = document.createElement("div");
  text.append(Object.assign(document.createElement("b"), { textContent: TYPES[kind] ?? kind }),
    Object.assign(document.createElement("span"), { className: "hint", textContent: Object.keys(usual).map((e) => `.${e}`).join(", ") }));
  const select = Object.assign(document.createElement("select"), { name: kind });
  select.onchange = () => choose(kind, select);
  line.append(text, select);
  return line;
}

async function choose(kind, select) {
  const before = kinds.find((k) => k.kind === kind).chosen?.path ?? "";
  let path = select.value;
  if (path === OTHER) {
    select.value = before; // until one is picked
    path = await pickProgram();
    if (!path) return;
  }
  const done = await run(async () => take((await request("/api/programs", { method: "POST", body: { kind, path: path || null } })).kinds));
  if (!done) select.value = before;
}

async function pickProgram() {
  if (tauri) return tauri.dialog.open({ title: "Choose a program", filters: [{ name: "Programs", extensions: ["exe"] }] });
  return window.prompt("Full path of the program");
}
