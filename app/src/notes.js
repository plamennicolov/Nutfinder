/* What the owner writes about a file. Saved by itself, shortly after the last change. */
import { request, tauri } from "./api.js";
import { tidyFields } from "./format.js";

const $ = (id) => document.getElementById(id);
const USUAL = ["Version", "Purpose", "Tags"];
let file = null, host = null, timer = null, saved = "";
let writing = Promise.resolve(); // changes are written one after the other

export function setup(h) {
  host = h; // { toast(text), noted(file) }
  $("n-add").onclick = () => {
    const row = addRow("", "");
    row.querySelector("input").focus();
  };
  $("p-notes").addEventListener("input", () => {
    clearTimeout(timer);
    $("n-state").textContent = "";
    $("n-lost").hidden = true;
    timer = setTimeout(save, 700);
  });
  $("p-notes").addEventListener("change", (e) => { if (e.target !== $("n-lost")) save(); });
  $("n-lost").addEventListener("input", (e) => { e.stopPropagation(); take(); });
  // The window waits for the last words, but never for long
  tauri?.window.getCurrentWindow().onCloseRequested(() => Promise.race([save(), new Promise((r) => setTimeout(r, 2000))]).catch(() => {}));
}

export function show(f) {
  save(); // of the file before
  file = f;
  const fields = [...f.notes?.fields ?? []], own = fields.map(([name]) => name);
  $("n-fields").replaceChildren();
  for (const name of USUAL) if (!own.includes(name)) fields.push([name, ""]);
  for (const [name, value] of [...fields].sort((a, b) => order(a[0]) - order(b[0]))) addRow(name, value, USUAL.includes(name));
  $("n-text").value = f.notes?.text ?? "";
  saved = JSON.stringify(read());
  $("n-state").textContent = "";
  request("/api/library").then(({ notes }) => {
    $("n-names").replaceChildren(...notes.names.filter((n) => !USUAL.includes(n)).map((n) => new Option(n, n)));
  }, () => {});
  $("n-lost").hidden = true;
  if (!f.notes) offerLost(f);
}

/* A file that was renamed and edited at once cannot be recognised. Its notes can be given back by hand. */
async function offerLost(f) {
  const { notes } = await request(`/api/files/${f.id}/lost-notes`).catch(() => ({ notes: [] }));
  if (file !== f || f.notes || !notes.length || JSON.stringify(read()) !== saved) return;
  $("n-lost").replaceChildren(new Option("Use notes of a lost file", ""), ...notes.map(({ path, fields, text }) => {
    const words = [...fields.map(([name, value]) => `${name} ${value}`), text].filter(Boolean).join(", ");
    const option = new Option(`${path.split(/[\\/]/).pop()}: ${words.length > 60 ? `${words.slice(0, 60)}…` : words}`, path);
    option.title = path;
    return option;
  }));
  $("n-lost").hidden = false;
}

async function take() {
  const mine = file, path = $("n-lost").value;
  if (!mine || !path) return;
  try {
    const answer = await request(`/api/files/${mine.id}/lost-notes`, { method: "POST", body: { path } });
    mine.notes = answer.notes;
    host.noted(mine);
    if (file === mine) show(mine);
  } catch (e) {
    host.toast(e.message);
  }
}

const order = (name) => (USUAL.includes(name) ? USUAL.indexOf(name) : USUAL.length);

function addRow(name, value, fixed = false) {
  const row = document.createElement("div");
  const label = Object.assign(document.createElement(fixed ? "label" : "input"), fixed ? { textContent: name } : { value: name, placeholder: "Name", maxLength: 60 });
  if (!fixed) {
    label.setAttribute("list", "n-names");
    label.setAttribute("aria-label", "Name of the field");
  }
  label.className = "field-name";
  const input = Object.assign(document.createElement("input"), { value, maxLength: 2000 });
  input.setAttribute("aria-label", name || "Value of the field");
  if (name === "Tags") input.placeholder = "Words with commas";
  row.append(label, input);
  $("n-fields").append(row);
  return row;
}

const read = () => ({
  fields: tidyFields([...$("n-fields").children].map((row) => [row.children[0].value ?? row.children[0].textContent, row.children[1].value])),
  text: $("n-text").value.trim(),
});

/* Done when everything up to now is written */
export function save() {
  clearTimeout(timer);
  const mine = file, now = mine && read(), text = JSON.stringify(now);
  if (mine && text !== saved) {
    saved = text;
    const before = mine.notes;
    mine.notes = now.fields.length || now.text ? now : null; // seen at once when the file is opened again
    writing = writing.then(() => write(mine, now, before));
  }
  return writing;
}

async function write(mine, now, before) {
  try {
    await request(`/api/files/${mine.id}/notes`, { method: "POST", body: now });
    host.noted(mine);
    if (file === mine && JSON.stringify(read()) === saved) $("n-state").textContent = "Saved";
  } catch (e) {
    if (file === mine) {
      saved = "";
      $("n-state").textContent = "Not saved";
    } else mine.notes = before;
    host.toast(`The notes of ${mine.name} could not be saved. ${e.message}`);
  }
}

export function close() {
  save();
  file = null;
}
