/* Talks to the service. In the window its address comes from the program; in a browser it is this page's own. */

export const tauri = window.__TAURI__;
let base = "";

export async function connect() {
  while (tauri) {
    const address = await tauri.core.invoke("gallery_address"); // throws if the service did not start
    if (address) {
      base = address;
      return;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
}

/* A window for a single file, see view.js */
export async function connectViewer() {
  base = tauri ? await tauri.core.invoke("viewer_address") : "/view";
}

const MESSAGES = {
  folder_not_found: "That folder does not exist",
  folder_contains_index: "The app keeps its own files there, so it cannot be used as a CAD folder",
  not_searchable_yet: "This file has not been prepared for search yet. Try again in a moment.",
  not_in_gallery: "This file is not in the gallery. Add its folder in Settings to find it there.",
  file_missing: "The file is no longer there",
  file_not_found: "The file is no longer in the gallery",
  update_limited: "GitHub refuses requests for now. Try again in an hour.",
  update_no_releases: "There are no releases on GitHub yet.",
  update_no_answer: "GitHub could not be reached.",
  update_not_installed: "This copy of the app was not installed from a release, so it cannot update itself.",
  update_up_to_date: "This is the newest version.",
  notes_not_free: "These notes belong to a file that is there again",
  delete_locked: "This folder is locked, so nothing in it can be deleted. You can unlock it in Settings, CAD folders:",
  delete_scan: "This scan is part of a project of Revo Metro or Revo Scan. Delete it there, so that the project stays whole.",
  delete_online: "This file is only in OneDrive, so it cannot go into the Recycle Bin of this PC. Delete it in OneDrive.",
  delete_changed: "The file was changed after Nutfinder last looked at it. Look at it again before you delete it.",
  delete_no_bin: "There is no Recycle Bin for this drive, or it is switched off. Nutfinder deletes nothing for good. You can do that in Explorer.",
  delete_too_large: "The file is larger than the Recycle Bin of its drive. Nutfinder deletes nothing for good. You can do that in Explorer.",
  delete_bin_full: "The Recycle Bin of this drive is too full. To make room, Windows would remove older files from it for good. Empty it first, or make it larger.",
  delete_in_use: "Another program has the file open. Close it there and try again.",
  delete_denied: "Windows does not allow you to delete this file.",
  delete_failed: "Windows could not move the file to the Recycle Bin.",
  convert_exists: "There is already a file with this name in that folder. Nutfinder replaces nothing, so choose another name.",
  convert_online: "This file is only in OneDrive. Open it first, so that it is downloaded.",
  convert_not_step: "The new file needs a name that ends in .step or .stp.",
  convert_not_saved: "The new file could not be written there.",
  no_program: "No program is chosen for this file type yet",
  program_missing: "The program chosen for this file type is no longer there. Choose another one.",
  program_failed: "The program could not be started.",
  not_a_program: "That is not a program that can open files from here",
  windows_only: "This works on Windows only",
};

export async function request(path, { method = "GET", body, signal } = {}) {
  // Sent as plain text, because the browser would ask the program for permission first if it were called JSON
  const response = await fetch(base + path, { method, signal, body: body && JSON.stringify(body) });
  if (response.ok) return response.json();
  const detail = (await response.json().catch(() => null))?.detail ?? {};
  // The usual text alone would hide why there was no connection
  const reason = ["update_no_answer", "program_failed", "convert_not_saved"].includes(detail.code) && detail.detail ? ` ${detail.detail}` : "";
  const place = detail.code === "delete_locked" ? ` ${detail.path}` : "";
  const error = new Error((MESSAGES[detail.code] ?? detail.detail ?? `Error ${response.status}`) + reason + place);
  error.code = detail.code;
  throw error;
}

export const query = (params) => {
  const used = Object.entries(params).filter(([, v]) => v !== "" && v != null);
  return used.length ? `?${new URLSearchParams(used)}` : "";
};
/* `look`: one of LOOKS in prefs.js. Drawings, scans and stored pictures look the same in each */
const LOOK_NAMES = { solid: "plain", "wire-visible": "wire", "wire-hidden": "hidden" };
export const thumbUrl = (file, look = "edges") => `${base}/thumb/${file.id}${query({ v: file.revision, style: file.facts?.lines ? LOOK_NAMES[look] ?? "" : "" })}`;
/* Whether its thumbnail consists of lines alone. They are dark, and style.css makes them light on dark */
export const isWire = (file, look) => Boolean(file.facts?.lines) && look.startsWith("wire");
export const pageUrl = (file, page, area) => `${base}/api/pages/${file.id}/${page}${query({ ...area, v: file.revision })}`;
export const modelUrl = (file) => `${base}/api/model/${file.id}`;
export const quickUrl = (file) => `${base}/api/model/${file.id}${query({ quick: true, v: file.revision })}`;

/* Where to save a new STEP file. `name`: the one to begin with */
export async function pickTarget(name) {
  if (tauri) return tauri.dialog.save({ title: "Save as STEP", defaultPath: name, filters: [{ name: "STEP", extensions: ["step", "stp"] }] });
  return window.prompt("Full path of the new STEP file", name);
}

export async function pickFolder() {
  if (tauri) return tauri.dialog.open({ directory: true, title: "Choose a CAD folder" });
  return window.prompt("Full path of the CAD folder");
}
