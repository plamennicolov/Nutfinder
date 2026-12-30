/* The title bar is part of the page, so its three buttons are too. Dragging it and double clicks are Tauri's work, see
   data-tauri-drag-region in index.html. */
import { tauri } from "./api.js";

const $ = (id) => document.getElementById(id);

export function setup() {
  const own = tauri?.window?.getCurrentWindow();
  if (!own?.minimize) return; // in a browser
  $("window").hidden = false;
  $("w-small").onclick = () => own.minimize();
  $("w-large").onclick = () => own.toggleMaximize();
  $("w-close").onclick = () => own.close(); // lets notes.js write the last words first
  const paint = async () => {
    const large = await own.isMaximized(), text = large ? "Restore" : "Maximize";
    $("w-large").classList.toggle("on", large);
    $("w-large").title = text;
    $("w-large").setAttribute("aria-label", text);
  };
  own.onResized(paint);
  paint();
}
