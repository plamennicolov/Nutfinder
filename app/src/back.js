/* The back button of the mouse. The program of a mouse may send Alt+Left or the "browser back" key instead. */

/* Set up before everything else that listens: what is under the pointer must not see the button, or an open menu would
   close by itself and the next thing with it. */
export function setup(back) {
  for (const kind of ["pointerdown", "mousedown", "mouseup", "auxclick"]) {
    addEventListener(kind, (e) => {
      if (e.button !== 3) return;
      e.stopImmediatePropagation();
      if (kind === "pointerdown") return; // to prevent it would also hold back the others
      e.preventDefault(); // or the web view would leave the page
      if (kind === "mouseup" && !e.buttons) back(); // not while another button is held to turn a part
    }, true);
  }
  addEventListener("keydown", (e) => {
    if (e.key !== "BrowserBack" && !(e.key === "ArrowLeft" && e.altKey && !e.ctrlKey && !e.shiftKey)) return;
    e.stopImmediatePropagation();
    e.preventDefault();
    if (!e.repeat) back();
  }, true);
}
