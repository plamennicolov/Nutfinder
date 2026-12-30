/* A short message at the bottom of the window */
const box = document.getElementById("toast");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
let timer = null;

export function toast(text) {
  box.textContent = text;
  if (box.hidden && !calm.matches) box.animate({ opacity: [0, 1], translate: ["0 12px", "0 0"] }, { duration: 200, easing: "cubic-bezier(.2, .8, .2, 1)" });
  box.hidden = false;
  clearTimeout(timer);
  timer = setTimeout(() => { box.hidden = true; }, 4000);
}
