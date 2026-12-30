/* A short message at the bottom of the window */
const box = document.getElementById("toast");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
let timer = null;

/* `time`: how long it stays, in ms. An empty text takes it away */
export function toast(text, time = 4000) {
  if (!text) {
    clearTimeout(timer);
    box.hidden = true;
    return;
  }
  box.textContent = text;
  if (box.hidden && !calm.matches) box.animate({ opacity: [0, 1], translate: ["0 12px", "0 0"] }, { duration: 200, easing: "cubic-bezier(.2, .8, .2, 1)" });
  box.hidden = false;
  clearTimeout(timer);
  if (time < Infinity) timer = setTimeout(() => { box.hidden = true; }, time);
}
