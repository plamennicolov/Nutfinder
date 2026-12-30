/* A question that needs an answer before something happens. Nothing but its button says yes: Escape, the back button of the
   mouse and a click beside it say no. */
const $ = (id) => document.getElementById(id);
const calm = matchMedia("(prefers-reduced-motion: reduce)");
let answer = null; // tells whoever asked

export const isOpen = () => $("ask").open;

export function close(yes = false) {
  if (!$("ask").open) return;
  $("ask").close();
  const tell = answer;
  answer = null;
  tell?.(yes);
}

/* `lines`: what is worth knowing. `action`: the word on the button, or nothing if there is only something to say.
   `picture`: an element. Resolves to true or false. */
export function ask({ title, lines, picture, action, grave = false }) {
  close();
  const box = $("ask"), before = document.activeElement;
  $("a-title").textContent = title;
  $("a-lines").replaceChildren(...lines.filter(Boolean).map((text) => Object.assign(document.createElement("p"), { textContent: text })));
  $("a-picture").replaceChildren(...(picture ? [picture] : []));
  $("a-picture").hidden = !picture;
  $("a-yes").hidden = !action;
  $("a-yes").textContent = action ?? "";
  $("a-yes").classList.toggle("grave", grave);
  $("a-no").textContent = action ? "Cancel" : "Close";
  $("a-yes").onclick = () => close(true);
  $("a-no").onclick = () => close();
  box.onclick = (e) => { if (e.target === box) close(); }; // beside it: everything in it is in the form
  box.oncancel = (e) => { e.preventDefault(); close(); };
  box.onclose = () => { answer?.(false); }; // however it was closed
  box.showModal();
  $("a-no").focus({ preventScroll: true }); // so that Enter alone never does it
  if (!calm.matches) box.animate({ opacity: [0, 1], transform: ["scale(.96)", "none"] }, { duration: 150, easing: "cubic-bezier(.2, .8, .2, 1)" });
  return new Promise((r) => { answer = r; }).finally(() => before?.isConnected && before.focus({ preventScroll: true }));
}
