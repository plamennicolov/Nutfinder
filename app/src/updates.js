/* The Updates section of the settings, and the quiet updates in the background */
import { request, tauri } from "./api.js";
import { bytes, showShare } from "./format.js";
import { prefs, set } from "./prefs.js";

const $ = (id) => document.getElementById(id);
const HOUR = 3600 * 1000;
let host = null, busy = false;

export function setup(h) {
  host = h;
  $("s-auto").onchange = async () => {
    set("autoUpdate", $("s-auto").checked);
    if (prefs.autoUpdate) set("lastUpdateCheck", 0), checkQuietly();
    else await request("/api/updates/later", { method: "POST" }).then(paint, () => {});
  };
  setInterval(checkQuietly, HOUR);
  $("s-check").onclick = check;
  $("s-install").onclick = install;
  $("s-coffee").onclick = () => request("/api/support", { method: "POST" }).catch((e) => { $("s-coffee-note").textContent = e.message; });
}

export async function refresh() {
  $("s-auto").checked = prefs.autoUpdate;
  if (!busy) paint(await request("/api/updates").catch(() => null));
}

function paint(state) {
  if (!state) return;
  $("s-version").textContent = `Version ${state.current}`;
  $("s-now-updates").textContent = state.new ? `${state.new.version} is available` : `Version ${state.current}`;
  if (state.checked && !state.new) $("s-update-note").textContent = "This is the newest version.";
  else if (!state.checked && !$("s-update-note").textContent) $("s-update-note").textContent = "Not checked since the app started.";
  $("s-new").hidden = !state.new;
  $("s-tab-updates").toggleAttribute("data-mark", Boolean(state.new));
  $("open-settings").toggleAttribute("data-mark", Boolean(state.new));
  if (!state.new) return;
  $("s-update-note").textContent = "";
  $("s-new-title").textContent = `Version ${state.new.version} is available`;
  $("s-new-size").textContent = state.state === "ready" ? "Downloaded and checked." : `${bytes(state.new.bytes)}, from ${state.new.published}`;
  const list = document.createElement("ul");
  list.append(...state.new.news.map((text) => Object.assign(document.createElement("li"), { textContent: text.replace(/\*\*|`/g, "") })));
  $("s-news").replaceChildren(list);
  $("s-news").hidden = !state.new.news.length;
}

async function check() {
  $("s-check").disabled = true;
  $("s-update-note").textContent = "Asking GitHub";
  try {
    paint(await request("/api/updates/check", { method: "POST" }));
    set("lastUpdateCheck", Date.now());
  } catch (e) {
    $("s-update-note").textContent = e.message;
  }
  $("s-check").disabled = false;
}

/* Every six hours at most: look for a new version, download it and leave it for the next start of the app */
let told = null;

export async function checkQuietly() {
  if (!tauri || busy || !prefs.autoUpdate || Date.now() - prefs.lastUpdateCheck < 6 * HOUR) return;
  try {
    let state = await request("/api/updates/check", { method: "POST" });
    set("lastUpdateCheck", Date.now());
    paint(state);
    if (!state.new) return;
    state = await fetched();
    if (busy || state.state !== "ready") return;
    if (!prefs.autoUpdate) await request("/api/updates/later", { method: "POST" }); // switched off meanwhile
    else if (told !== state.new.version) host.toast(`Version ${state.new.version} is ready. It is installed the next time Nutfinder starts.`);
    told = state.new.version;
    paint(state);
  } catch { /* without a connection it is tried again later */ }
}

/* Download the new version. Returns the state at the end. */
async function fetched(progress = () => {}) {
  let state = await request("/api/updates/download", { method: "POST" });
  while (state.state === "downloading") {
    progress(state);
    await new Promise((r) => setTimeout(r, 500));
    state = await request("/api/updates");
  }
  return state;
}

async function install() {
  const button = $("s-install"), note = $("s-new-size");
  busy = button.disabled = true;
  try {
    const state = await fetched((s) => {
      note.textContent = `Downloading: ${bytes(Math.min(s.done, s.new.bytes))} of ${bytes(s.new.bytes)}`;
      showShare($("s-new-share"), Math.min(1, s.done / s.new.bytes));
    });
    showShare($("s-new-share"));
    if (state.state !== "ready") throw new Error(`The update could not be downloaded. ${state.error?.detail ?? ""}`);
    note.textContent = "Installing. The app starts again in a moment.";
    host.installing();
    await tauri.core.invoke("install_update");
  } catch (e) {
    showShare($("s-new-share"));
    note.textContent = "Nothing was changed.";
    host.installFailed(e);
  }
  busy = button.disabled = false;
}
