/* Numbers and facts as text. No page access here, so the tests can load it. */

export const TYPES = { step: "STEP", iges: "IGES", brep: "BREP", stl: "STL", "3mf": "3MF", obj: "OBJ", ply: "PLY", revo: "Revo scan", blend: "BLEND", freecad: "FreeCAD", solidworks: "SolidWorks", fusion: "Fusion", solidcraft: "SolidCraft", inventor: "Inventor", rhino: "Rhino", dxf: "DXF", pdf: "PDF" };

/* The name of the program that opens this file, or "". `kinds`: from /api/programs */
export function programFor(path, kinds) {
  const ending = path.split(".").pop().toLowerCase(), kind = kinds.find((k) => ending in k.usual);
  return kind?.chosen?.name ?? kind?.usual[ending] ?? "";
}

/* What happens to a kind of file without a choice. `usual`: the program that Windows has for each ending, or null */
export function usualText(usual) {
  const names = [...new Set(Object.values(usual).filter(Boolean))];
  return names.length ? `${names.join(", ")} (as in Windows)` : "Not chosen yet";
}

export function bytes(n) {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do { n /= 1024; i++; } while (n >= 1023.5 && i < units.length - 1);
  return `${n < 10 ? n.toFixed(1) : Math.round(n).toLocaleString("en")} ${units[i]}`;
}

export function number(v) {
  const abs = Math.abs(v);
  if (abs !== 0 && abs < 0.01) return v.toPrecision(2);
  return v.toLocaleString("en", { maximumFractionDigits: abs >= 1000 ? 0 : abs >= 100 ? 1 : 2 });
}

/* STL, OBJ and PLY files do not say which unit they use, so none is shown for them */
export function size(facts) {
  if (!facts?.size) return "";
  const sides = facts.turn % 2 ? [...facts.size].reverse() : facts.size;
  return sides.map(number).join(" × ") + (facts.unit ? ` ${facts.unit}` : "");
}

export function volume(facts) {
  if (!facts?.volume) return "";
  if (facts.unit === "mm") return `${number(facts.volume / 1000)} cm³`;
  return `${number(facts.volume)}${facts.unit ? ` ${facts.unit}³` : ""}`;
}

/* Fields of a note without empty ones */
export const tidyFields = (fields) => fields.map(([name, value]) => [name.trim(), value.trim()]).filter(([name, value]) => name && value);

export const count = (n, one, many = `${one}s`) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;

export function date(seconds) {
  return new Date(seconds * 1000).toLocaleString("en-GB", { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

/* The folder a file is in, without the library folder in front */
export function place(path, dirs) {
  const folder = path.replace(/[\\/][^\\/]*$/, "");
  const root = dirs.filter((d) => folder === d || folder.startsWith(d.replace(/[\\/]$/, "") + (d.includes("\\") ? "\\" : "/")))
    .sort((a, b) => b.length - a.length)[0];
  if (!root) return folder;
  const name = root.split(/[\\/]/).filter(Boolean).pop() ?? root;
  return name + folder.slice(root.replace(/[\\/]$/, "").length);
}

/* What the search model is doing, for the settings: { title, hint, retry, share } */
export function modelText({ chosen, state, error, device, models }) {
  const model = models.find((m) => m.name === chosen);
  if (!model) return { title: "" };
  if (state === "ready") return { title: "Ready", hint: device === "cpu" ? "Runs on the processor. New files take a few seconds each to learn, in the background." : "Runs on the graphics card." };
  if (state === "downloading") return { title: `Downloading: ${bytes(Math.min(model.here, model.bytes))} of ${bytes(model.bytes)}`, hint: "You can go on working. Until it is ready, the built-in search is used.", share: Math.min(1, model.here / model.bytes) };
  if (state === "error") {
    const why = { model_download_failed: "The download did not work. What has arrived is kept.", engine_failed: "The parts that run the model could not be installed.", vc_runtime_missing: "Windows lacks the Microsoft Visual C++ runtime, which the model needs." }[error?.code] ?? "The model could not be started.";
    return { title: "Not available, the built-in search is used", hint: `${why} ${error?.detail ?? ""}`.trim(), retry: true };
  }
  return { title: "Starting", hint: "This takes a few seconds. The first time on a computer it can take a few minutes, because the model is tried out first." };
}

/* Why the files could not be prepared: { title, hint } */
export function problemText({ code, detail }) {
  const known = {
    reader_missing: ["A part of Nutfinder is missing", "The program nutfinder-reader.exe, which reads the CAD files, is not in the folder \"reader\" next to Nutfinder.exe. Extract the whole zip into a folder of your own and start Nutfinder from there. If the program disappears again, an antivirus program may have removed it."],
    reader_not_started: ["A part of Nutfinder could not start", "Windows did not start nutfinder-reader.exe, which reads the CAD files. An antivirus program or a security setting may be blocking it."],
    no_graphics: ["Thumbnails need a newer graphics driver", ""],
  }[code];
  const [title, hint] = known ?? ["Something went wrong", ""];
  return { title, hint: [hint, code === "reader_missing" ? "" : detail].filter(Boolean).join(" ") };
}

/* One line for the status button: { state, text, share }. The share from 0 to 1 is there if it is known. */
export function statusLine(s) {
  const progress = (what, p) => ({ state: "busy", text: `${what}: ${p.done.toLocaleString("en")} of ${p.total.toLocaleString("en")}`, share: p.total ? p.done / p.total : 0 });
  if (s.scan_error) return { state: "warn", text: problemText(s.scan_error).title };
  if (s.task?.stage === "copies") return progress("Packing 3D copies", s.task);
  if (s.task?.stage === "convert") return progress("Making thumbnails", s.task);
  if (s.task?.stage === "outlines") return progress("Measuring parts", s.task);
  if (s.task?.stage === "names") return progress("Reading part names", s.task);
  if (s.task) return { state: "busy", text: "Looking for files" };
  if (s.embedding && s.embedding.total > 0) return progress("Learning files for search", s.embedding);
  if (s.model === "downloading") {
    const [here, all] = s.model_bytes ?? [0, 0];
    return { state: "busy", text: `Downloading the search model: ${bytes(here)} of ${bytes(all)}`, share: all ? here / all : 0 };
  }
  if (s.model === "loading") return { state: "busy", text: "Loading the search model" };
  if (s.offline.length) return { state: "warn", text: "A folder cannot be reached" };
  if (s.model === "error") return { state: "warn", text: "The AI model is not available" };
  return { state: "ready", text: count(s.count.total, "file") };
}

/* What the 3D copies take with each choice in the settings, and what the limit means for the chosen one */
export function copiesText({ kind, limit_gb: limitGb, files, measured, full, others, stored }) {
  const limit = limitGb == null ? Infinity : limitGb * 2 ** 30, about = measured < files ? "about " : "";
  const text = (n) => (n == null ? "Not known yet" : n > limit ? `${bytes(limit)} of ${about}${bytes(n)}` : `${n ? about : ""}${bytes(n)}`);
  const sizes = Object.fromEntries(Object.entries(full).map(([k, n]) => [k, text(n == null ? n : n + others[k])]));
  const all = full[kind], room = Math.max(0, limit - others[kind]), note = [];
  if (!files) note.push("None of your files needs a 3D copy yet.");
  else if (kind !== "none" && all != null) {
    if (all <= room) note.push(`All ${count(files, "file")} can open at once.`);
    else note.push(`About ${Math.floor((files * room) / all).toLocaleString("en")} of ${count(files, "file")} fit. Those you have not opened for longest are prepared again when needed.`);
  }
  if (measured && kind !== "none") note.push(`1,000 files like these would need about ${bytes((all / files) * 1000)}.`);
  if (others[kind]) note.push(`Files opened from STL, OBJ, PLY and 3MF take ${bytes(others[kind])}.`);
  note.push(`Stored now: ${bytes(stored)}.`);
  if (files && measured < files) note.push(`Estimated from the ${count(measured, "file")} measured so far.`);
  return { sizes, note: note.join(" ") };
}

/* Sizes of pages, which the service gives as they are in the file, after `turn` quarter turns */
export const turnedPages = (pages, turn = 0) => (turn % 2 ? pages.map(([w, h]) => [h, w]) : pages);

/* A progress bar for a share from 0 to 1, or none */
export function showShare(bar, share) {
  bar.hidden = share == null;
  bar.value = share ?? 0;
}

/* How far a file from OneDrive has come: { text, share } */
export function fetchText({ stage, done, total }) {
  if (stage === "prepare" || stage === "done" || (total && done >= total)) return { text: "Preparing the preview" };
  return { text: `Downloading from OneDrive: ${bytes(done)} of ${bytes(total)}`, share: total ? done / total : 0 };
}

/* Whether a search model suits this computer, before anything is downloaded */
export function suitsText(suits) {
  if (!suits) return "";
  const { level, reason, needs, has, minutes } = suits;
  if (reason === "disk") return `Does not fit: it needs ${bytes(needs)} of free space, and there are ${bytes(has)}.`;
  if (level === "no") return `Does not suit this computer: it needs about ${bytes(needs)} of memory, and ${bytes(has)} are installed.`;
  if (level === "good") return "Suits this computer.";
  const time = minutes > 90 ? `${Math.round(minutes / 60)} hours` : minutes > 1 ? `${minutes} minutes` : "";
  return `Works here, but slowly, because it needs a graphics card with more memory of its own.${time ? ` Learning your files can take up to about ${time}, in the background.` : ""}`;
}

/* The name without its ending, which is shown elsewhere */
export const stem = ({ name, ext }) => (name.toLowerCase().endsWith(`.${ext}`) ? name.slice(0, -ext.length - 1) : name);

/* The heading in a list by date, for a time in seconds */
export function group(seconds, now = new Date()) {
  const day = new Date(now.getFullYear(), now.getMonth(), now.getDate()), date = new Date(seconds * 1000), days = Math.ceil((day - date) / 864e5);
  if (days <= 0) return "Today";
  if (days === 1) return "Yesterday";
  if (days < 7) return "Last 7 days";
  if (days < 30) return "Last 30 days";
  return date.getFullYear() === now.getFullYear() ? "Earlier this year" : String(date.getFullYear());
}

/* What is asked before a file is deleted. `assemblies`: names of those in the same folder */
export function deleteText(file, assemblies) {
  const some = assemblies.length > 2 ? `${assemblies.slice(0, 2).join(", ")} and ${assemblies.length - 2} more` : assemblies.join(" and ");
  return {
    title: `Delete ${file.name}?`,
    lines: [
      file.path,
      "It goes to the Recycle Bin. You can restore it from there.",
      some && `In the same folder ${assemblies.length > 1 ? "are the assemblies" : "is the assembly"} ${some}. ${assemblies.length > 1 ? "They" : "It"} may need this file.`,
      /^(sldasm|iam|scasm)$/.test(file.ext) && "Only the assembly itself is deleted. Its parts are files of their own and stay.",
      file.notes && "Your notes are kept, in case the file comes back.",
    ].filter(Boolean),
  };
}

/* Whether a file holds exact shapes that can be saved as a STEP file. As is_convertible in service/src/kinds.rs */
const EXACT = /^(igs|iges|brep|brp|fcstd|f3d|f3z|sc|scprt|scasm|solidcraft|sldprt|sldasm|ipt|iam)$/;
export const isConvertible = ({ ext, status, facts }) => EXACT.test(ext) && status === "ready" && !facts?.picture_only;

/* What a new STEP file is like, and what is wrong with it. `facts`: from `step` in reader/src/convert.rs */
export function convertedText({ path, facts: f }) {
  const wrong = [
    f.changed && "Its size, volume or number of bodies differs from the original. Do not use it without checking.",
    f.missing_faces && `${count(f.missing_faces, "face")} of the original could not be read, so there are holes in it.`,
    f.broken && `${f.broken} of ${count(f.solids, "solid")} ${f.broken === 1 ? "is" : "are"} not quite closed or ${f.broken === 1 ? "has" : "have"} faces that do not fit together. Other programs may have to repair ${f.broken === 1 ? "it" : "them"}.`,
    f.surfaces && `${count(f.surfaces, "open surface")} ${f.surfaces === 1 ? "is" : "are"} in it. If the original has only solids, faces were lost.`,
    f.missing_links && `${count(f.missing_links, "part")} in other files ${f.missing_links === 1 ? "was" : "were"} not found and ${f.missing_links === 1 ? "is" : "are"} not in it.`,
    f.missing_cuts && "Holes, cuts and welds that were made in the assembly itself are not in it.",
    f.meshes && `${count(f.meshes, "body", "bodies")} made of triangles ${f.meshes === 1 ? "is" : "are"} not in it, because STEP needs exact surfaces.`,
  ].filter(Boolean);
  const content = [f.solids && count(f.solids, "solid"), f.surfaces && count(f.surfaces, "open surface")].filter(Boolean).join(" and ");
  return {
    title: wrong.length ? "Saved, but check this STEP file" : "Saved as STEP",
    lines: [
      path,
      ...wrong,
      `${content}, ${size({ size: f.size, unit: "mm" })}${f.volume ? `, ${volume({ volume: f.volume, unit: "mm" })}` : ""}.`,
      !f.changed && "Read again after saving: same size, volume and number of bodies as Nutfinder read from the original.",
    ].filter(Boolean),
  };
}

/* What the settings say about a CAD folder, below its path */
export function folderText({ files, reachable, locked, listed }) {
  return [
    reachable ? `${count(files, "file")}.` : `Cannot be reached. ${count(files, "file")} kept in the gallery.`,
    !listed && "Part of another folder.",
    locked && "Locked.",
  ].filter(Boolean).join(" ");
}
