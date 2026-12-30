import assert from "node:assert/strict";
import { test } from "node:test";
import { bytes, convertedText, copiesText, count, deleteText, fetchText, folderText, isConvertible, number, place, programFor, size, problemText, statusLine, suitsText, turnedPages, usualText, volume, tidyFields } from "../src/format.js";

test("file sizes", () => {
  assert.deepEqual([0, 900, 1536, 1024 ** 2, 1024 ** 2 - 1, 350 * 1024 ** 2, 3 * 1024 ** 3].map(bytes),
    ["0 B", "900 B", "1.5 KB", "1.0 MB", "1.0 MB", "350 MB", "3.0 GB"]);
});

test("dimensions show a unit only if the file has one", () => {
  assert.equal(size({ size: [127, 63.5, 34.925], unit: "mm" }), "127 × 63.5 × 34.93 mm");
  assert.equal(size({ size: [5, 2, 1], unit: null }), "5 × 2 × 1");
  assert.equal(size({}), "");
  assert.equal(number(0.00123), "0.0012");
  assert.equal(number(12345.6), "12,346");
});

test("volume", () => {
  assert.equal(volume({ volume: 190569, unit: "mm" }), "190.6 cm³");
  assert.equal(volume({ volume: 11.6, unit: null }), "11.6");
  assert.equal(volume({}), "");
});

test("place is relative to the library folder", () => {
  const dirs = ["G:\\Engine 2025", "/home/cad"];
  assert.equal(place("G:\\Engine 2025\\Axle\\a.step", dirs), "Engine 2025\\Axle");
  assert.equal(place("G:\\Engine 2025\\a.step", dirs), "Engine 2025");
  assert.equal(place("/home/cad/x/a.stl", dirs), "cad/x");
  assert.equal(place("/other/a.stl", dirs), "/other");
});

test("the status line says the most important thing", () => {
  const s = { scan_error: null, task: null, embedding: null, model: "ready", offline: [], count: { total: 1 } };
  assert.deepEqual(statusLine(s), { state: "ready", text: "1 file" });
  assert.equal(statusLine({ ...s, task: { stage: "convert", done: 1200, total: 2400 }, model: "loading" }).text, "Making thumbnails: 1,200 of 2,400");
  assert.equal(statusLine({ ...s, model: "downloading", model_bytes: [350 * 1024 ** 2, 868 * 1024 ** 2] }).text, "Downloading the search model: 350 MB of 868 MB");
  assert.equal(statusLine({ ...s, model: "downloading", model_bytes: [25, 100] }).share, 0.25);
  assert.equal(statusLine({ ...s, model: "loading" }).share, undefined);
  assert.equal(statusLine({ ...s, model: "error" }).state, "warn");
  assert.equal(statusLine({ ...s, offline: ["G:\\x"] }).state, "warn");
  assert.equal(statusLine({ ...s, scan_error: { code: "reader_missing", detail: "x" } }).text, "A part of Nutfinder is missing");
  assert.equal(count(2, "file"), "2 files");
});

test("a problem says what to do about it", () => {
  assert.match(problemText({ code: "reader_missing", detail: "gone" }).hint, /Extract the whole zip/);
  assert.match(problemText({ code: "reader_not_started", detail: "Blocked. (os error 4551)" }).hint, /antivirus.*os error 4551/);
  assert.deepEqual(problemText({ code: "scan_failed", detail: "disk full" }), { title: "Something went wrong", hint: "disk full" });
});

test("whether a model suits the computer", () => {
  const gb = 1024 ** 3;
  assert.equal(suitsText({ level: "good" }), "Suits this computer.");
  assert.match(suitsText({ level: "slow", minutes: 26 }), /up to about 26 minutes/);
  assert.match(suitsText({ level: "slow", minutes: 600 }), /up to about 10 hours/);
  assert.doesNotMatch(suitsText({ level: "slow", minutes: 0 }), /Learning/);
  assert.match(suitsText({ level: "no", reason: "memory", needs: 9 * gb, has: 8 * gb }), /about 9\.0 GB of memory, and 8\.0 GB are/);
  assert.match(suitsText({ level: "no", reason: "disk", needs: 2 * gb, has: gb }), /2\.0 GB of free space/);
});

test("sizes of the 3D copies in the settings", () => {
  const mb = 1024 ** 2, full = { plain: 6000 * mb, compact: 1200 * mb, none: 0 };
  const none = { plain: 0, compact: 0, none: 0 };
  const some = copiesText({ kind: "plain", limit_gb: 2, files: 2000, measured: 1500, full, others: none, stored: 900 * mb });
  assert.deepEqual(some.sizes, { plain: "2.0 GB of about 5.9 GB", compact: "about 1.2 GB", none: "0 B" });
  assert.match(some.note, /^About 682 of 2,000 files fit\..*1,000 files like these would need about 2\.9 GB\. Stored now: 900 MB\. Estimated from the 1,500 files/);
  const all = copiesText({ kind: "compact", limit_gb: null, files: 2, measured: 2, full: { plain: 60 * mb, compact: 20 * mb, none: 0 }, others: { plain: 9 * mb, compact: 5 * mb, none: 0 }, stored: 25 * mb });
  assert.equal(all.note, "All 2 files can open at once. 1,000 files like these would need about 9.8 GB. Files opened from STL, OBJ, PLY and 3MF take 5.0 MB. Stored now: 25 MB.");
  assert.deepEqual(all.sizes, { plain: "69 MB", compact: "25 MB", none: "0 B" });
  assert.equal(copiesText({ kind: "plain", limit_gb: 5, files: 3, measured: 0, full: { plain: null, compact: null, none: 0 }, others: none, stored: 0 }).sizes.plain, "Not known yet");
  assert.match(copiesText({ kind: "plain", limit_gb: 5, files: 0, measured: 0, full: { plain: 0, compact: 0, none: 0 }, others: none, stored: 0 }).note, /None of your files needs/);
});

test("fields of a note without a name or a value are left out", () => {
  assert.deepEqual(tidyFields([[" Version ", " 2 "], ["Purpose", " "], ["", "x"]]), [["Version", "2"]]);
});

test("a page that is turned by a quarter changes places of width and height", () => {
  const pages = [[210, 297], [420, 297]];
  assert.deepEqual([undefined, 0, 1, 2, 3].map((turn) => turnedPages(pages, turn)[0]), [[210, 297], [210, 297], [297, 210], [210, 297], [297, 210]]);
  assert.deepEqual(turnedPages(pages, 1)[1], [297, 420]);
});

test("a file on its way from OneDrive", () => {
  assert.deepEqual(fetchText({ stage: "download", done: 1024 ** 2, total: 4 * 1024 ** 2 }), { text: "Downloading from OneDrive: 1.0 MB of 4.0 MB", share: 0.25 });
  assert.equal(fetchText({ stage: "download", done: 0, total: 0 }).share, 0);
  assert.deepEqual(fetchText({ stage: "prepare", done: 5, total: 5 }), { text: "Preparing the preview" });
});

test("what is asked before a file is deleted", () => {
  const file = { name: "Axle.SLDPRT", ext: "sldprt", path: "D:\\cad\\Axle.SLDPRT", notes: null };
  const { title, lines } = deleteText(file, []);
  assert.equal(title, "Delete Axle.SLDPRT?");
  assert.deepEqual(lines, [file.path, "It goes to the Recycle Bin. You can restore it from there."]);
  assert.match(deleteText({ ...file, notes: { fields: [], text: "x" } }, ["a.SLDASM"]).lines.join("\n"), /is the assembly a\.SLDASM\. It may.*\nYour notes are kept/);
  assert.match(deleteText(file, ["a", "b", "c", "d"]).lines[2], /are the assemblies a, b and 2 more\. They may/);
  assert.match(deleteText({ ...file, ext: "sldasm" }, []).lines[2], /parts .* stay/);
});

test("what the settings say about a folder", () => {
  const folder = { files: 12, reachable: true, locked: false, listed: true };
  assert.equal(folderText(folder), "12 files.");
  assert.equal(folderText({ ...folder, locked: true, listed: false }), "12 files. Part of another folder. Locked.");
  assert.match(folderText({ ...folder, reachable: false }), /^Cannot be reached/);
});

test("only files with an exact shape become STEP files", () => {
  const can = (ext, more) => isConvertible({ ext, status: "ready", facts: {}, ...more });
  for (const ext of ["sldprt", "sldasm", "igs", "iges", "brep", "brp", "fcstd", "f3d", "f3z", "sc", "scprt", "scasm", "solidcraft", "ipt", "iam"]) assert.ok(can(ext), ext);
  for (const ext of ["step", "stl", "3dm", "dxf", "pdf", "slddrw", "sldblk", "scdwg"]) assert.ok(!can(ext), ext);
  assert.ok(!can("f3d", { facts: { picture_only: true } }) && !can("f3d", { status: "failed" }));
});

test("a new STEP file is described with all that is wrong with it", () => {
  const facts = { solids: 2, surfaces: 0, broken: 0, changed: false, missing_faces: 0, missing_links: 0, meshes: 0, size: [10, 20, 30], volume: 12000 };
  const text = (more) => convertedText({ path: "D:\\a.step", facts: { ...facts, ...more } });
  assert.deepEqual(text(), { title: "Saved as STEP", lines: ["D:\\a.step", "2 solids, 10 × 20 × 30 mm, 12 cm³.",
    "Read again after saving: same size, volume and number of bodies as Nutfinder read from the original."] });
  const wrong = text({ changed: true, broken: 1, missing_faces: 3, missing_links: 1, missing_cuts: true, meshes: 2, surfaces: 1 });
  assert.equal(wrong.title, "Saved, but check this STEP file");
  assert.equal(wrong.lines.length, 9);
  assert.match(wrong.lines.join(" "), /differs from the original.* 3 faces .*1 of 2 solids is not quite closed.*1 open surface is in it.* 1 part in other files was not found.*Holes, cuts.* 2 bodies made of triangles are not in it.*2 solids and 1 open surface/);
  assert.doesNotMatch(text({ solids: 0, surfaces: 1, volume: 0 }).lines.join(" "), /0 solids|cm/);
});

test("the button names the program that opens the file", () => {
  const kinds = [
    { kind: "step", chosen: { name: "SolidCraft", path: "C:\\SolidCraft.exe" }, usual: { step: null, stp: "FreeCAD" } },
    { kind: "obj", chosen: null, usual: { obj: "Blender" } },
    { kind: "stl", chosen: null, usual: { stl: null } },
  ];
  assert.deepEqual(["G:\\a.b\\Part.STP", "/x/a.obj", "a.stl", "a.unknown"].map((path) => programFor(path, kinds)), ["SolidCraft", "Blender", "", ""]);
  assert.equal(usualText({ step: "FreeCAD", stp: "FreeCAD" }), "FreeCAD (as in Windows)");
  assert.equal(usualText({ step: "FreeCAD", stp: null, x: "CAD" }), "FreeCAD, CAD (as in Windows)");
  assert.equal(usualText({ stl: null }), "Not chosen yet");
});
