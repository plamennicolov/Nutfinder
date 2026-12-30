/* A window for a single CAD file: the preview alone, without the gallery behind it. */
import { connectViewer, request, tauri } from "./api.js";
import { setup as setupBack } from "./back.js";
import { start as startGlide } from "./glide.js";
import { keepSize } from "./fingers.js";
import * as menu from "./menu.js";
import { load as loadPrefs, prefs, set } from "./prefs.js";
import * as preview from "./preview.js";
import * as programs from "./programs.js";
import { finish } from "./startup.js";
import { toast } from "./toast.js";

const address = `/api/files/${document.documentElement.dataset.view}`;
const $ = (id) => document.getElementById(id);
const close = () => (tauri ? tauri.window.getCurrentWindow().destroy() : window.close());

loadPrefs();
startGlide();
keepSize();
finish(); // the startup drawing belongs to the gallery
setupBack(menu.close); // there is no list to go back to
menu.setup({ toast });
$("preview").tabIndex = -1;
$("p-rotate").title = "Turn left by 90° (R)"; // nothing is remembered here
$("p-gallery").hidden = $("p-fold").hidden = false;
$("p-app").classList.remove("primary");
$("p-gallery").onclick = () => (tauri ? tauri.core.invoke("open_in_gallery") : window.open("/"));
let folding = false;
$("p-fold").onclick = async () => {
  set("pane", !prefs.pane);
  showPane();
  if (folding) return; // the movement that is under way looks again at its end
  folding = true;
  for (let shown = !prefs.pane; shown !== prefs.pane;) {
    shown = prefs.pane;
    await preview.fold(!shown);
  }
  folding = false;
};
addEventListener("keydown", (e) => {
  if (e.key === "Escape") close();
  else if (e.key.toLowerCase() === "i" && !e.ctrlKey && !e.altKey && !e.metaKey) $("p-fold").click();
  else preview.keys(e);
});
document.documentElement.classList.toggle("folded", !prefs.pane);
showPane();

function showPane() {
  const button = $("p-fold"), text = prefs.pane ? "Hide" : "Details";
  button.setAttribute("aria-expanded", String(prefs.pane));
  button.setAttribute("aria-label", prefs.pane ? "Hide the details" : "Show the details");
  button.title = `${prefs.pane ? "Hide" : "Show"} the details (I)`;
  button.querySelector("span").textContent = text;
}

preview.setup({ alone: true, toast, close, closed() {}, noted() {}, picture() {}, isDim: () => false, list: () => [], more() {} });
try {
  await connectViewer();
  programs.setup(null, preview.nameProgram); // they are chosen in the gallery
  programs.refresh();
  let file = await request(address);
  document.title = file.name;
  if (file.status === "pending") {
    preview.show(file); // its name, and that it is being prepared
    file = await request(`${address}/prepare`, { method: "POST" });
  }
  await preview.show(file);
} catch (e) {
  preview.fail(`The file could not be opened. ${e.message}`);
}
