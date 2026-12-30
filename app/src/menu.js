/* What can be done with a file from the list or its open view, and the menu for the right mouse button. */
import { request } from "./api.js";

const $ = (id) => document.getElementById(id);
const calm = matchMedia("(prefers-reduced-motion: reduce)");
let toast = null, choose = null, from = null;

/* how: "app" for the program chosen for such files, "folder" for the folder it is in */
export async function openWith(file, how) {
  try {
    await request(`/api/files/${file.id}/open?how=${how}`, { method: "POST" });
  } catch (e) {
    if (e.code !== "no_program") toast(e.message);
    if (e.code === "no_program" || e.code === "program_missing") choose?.(file);
  }
}

export async function copyPath(file) {
  try {
    await navigator.clipboard.writeText(file.path);
    toast("Path copied");
  } catch {
    toast("The path could not be copied");
  }
}

export function setup(host) { // { toast(text), choose(file) }, the second to choose a program for such files
  ({ toast, choose } = host);
  addEventListener("pointerdown", (e) => { if (!e.target.closest("#menu")) close(); }, true);
  addEventListener("blur", close);
  addEventListener("resize", close);
  $("menu").addEventListener("keydown", (e) => {
    const all = [...$("menu").children], by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (e.key === "Escape" || e.key === "Tab") {
      const back = from;
      close();
      back?.focus({ preventScroll: true });
    } else if (by) all.at((all.indexOf(document.activeElement) + by) % all.length).focus();
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
}

/* `entries`: [text, shortcut, action]. `tile` stays marked while the menu is open */
export function open(entries, x, y, tile) {
  close();
  const box = $("menu");
  box.replaceChildren(...entries.map(([text, keys, action]) => {
    const b = Object.assign(document.createElement("button"), { type: "button", textContent: text });
    b.setAttribute("role", "menuitem");
    b.append(Object.assign(document.createElement("span"), { textContent: keys }));
    b.onclick = () => {
      close();
      action();
    };
    return b;
  }));
  box.hidden = false;
  from = tile;
  from.classList.add("held");
  box.style.left = `${Math.max(8, Math.min(x, innerWidth - box.offsetWidth - 10))}px`;
  box.style.top = `${Math.max(8, Math.min(y, innerHeight - box.offsetHeight - 10))}px`;
  if (!calm.matches) box.animate({ opacity: [0, 1], transform: ["scale(.94)", "none"] }, { duration: 130, easing: "cubic-bezier(.2, .8, .2, 1)" });
  box.firstElementChild.focus({ preventScroll: true });
}

export const isOpen = () => !$("menu").hidden;

export function close() {
  $("menu").hidden = true;
  from?.classList.remove("held");
  from = null;
}
