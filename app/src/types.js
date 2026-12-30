/* The section of the settings about opening CAD files from Explorer. Windows only. */
import { tauri } from "./api.js";
import { TYPES, count } from "./format.js";

const $ = (id) => document.getElementById(id);
let run = null;

export function setup(runner) {
  run = runner; // shows what went wrong
  $("s-types").onchange = async () => {
    const chosen = [...$("s-types").querySelectorAll("input:checked")].map((box) => box.value);
    await run(() => tauri.core.invoke("set_file_types", { kinds: chosen }));
    await refresh();
  };
  $("s-icons").onchange = async () => {
    await run(() => tauri.core.invoke("set_icons", { on: $("s-icons").checked }));
    await refresh();
  };
  $("s-usual").onclick = () => run(() => tauri.core.invoke("choose_usual_program"));
  addEventListener("focus", () => { if ($("settings").open) refresh(); }); // back from Windows' own settings
}

const usual = ({ program, is_usual: isUsual }) => (isUsual ? "Opens with Nutfinder" : program ? `Opens with ${program}` : "No program chosen yet");

export async function refresh() {
  const types = await tauri?.core.invoke("file_types").catch(() => null);
  $("s-tab-windows").hidden = !types;
  if (!types) return;
  const { kinds, icons } = types, on = kinds.filter((kind) => kind.is_on);
  if ($("s-types").children.length !== kinds.length) $("s-types").replaceChildren(...kinds.map(row));
  kinds.forEach((kind, i) => {
    const line = $("s-types").children[i];
    line.querySelector(".hint").textContent = `${kind.endings.map((e) => `.${e}`).join(", ")} · ${usual(kind)}`;
    line.querySelector("input").checked = kind.is_on;
  });
  $("s-usual").disabled = $("s-icons").disabled = !on.length;
  $("s-icons").checked = icons;
  $("s-now-windows").textContent = on.length ? count(on.length, "file type") : "Off";
}

function row({ kind }) {
  const line = Object.assign(document.createElement("label"), { className: "row" });
  const text = document.createElement("div");
  text.append(Object.assign(document.createElement("b"), { textContent: TYPES[kind] ?? kind }), Object.assign(document.createElement("span"), { className: "hint" }));
  const box = Object.assign(document.createElement("input"), { type: "checkbox", className: "switch", value: kind });
  box.setAttribute("role", "switch");
  line.append(text, box);
  return line;
}
