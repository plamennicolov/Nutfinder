import assert from "node:assert/strict";
import { test } from "node:test";

const store = new Map();
globalThis.window = {};
globalThis.matchMedia = () => ({ matches: true });
globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) };
globalThis.document = { documentElement: { dataset: {}, toggleAttribute() {}, style: { setProperty(name, value) { this[name] = value; } } } };
const { isDark, load, prefs, set } = await import("../src/prefs.js");

test("choices are kept, and unusable ones are ignored", () => {
  store.set("prefs", "nonsense");
  load();
  assert.deepEqual(prefs, { theme: "auto", backdrop: "mica", shaded: false, accent: "#2563eb", scale: 100, thumbs: "edges", turning: true, tileSize: 1, side: true, sideWidth: 222, folded: [], sort: "modified", moveSpeed: 100, turnSpeed: 100, rim: true, rimWidth: 100, rimDetail: 50, orbit: "free", turnTime: 20, occlusion: true, occlusionStrength: 100, opening: true, style: "edges", parallel: false, autoUpdate: true, lastUpdateCheck: 0, pane: true });
  assert.equal(isDark(), true); // like the system
  set("theme", "light");
  set("backdrop", "solid");
  set("backdrop", "glass");
  set("shaded", true);
  set("shaded", "no");
  set("scale", 150);
  set("scale", 5000);
  set("sideWidth", 300);
  set("sideWidth", 900);
  set("accent", "#c2410c");
  set("accent", "red; }");
  set("thumbs", "wire-hidden");
  set("thumbs", "wire-all");
  set("folded", ["types"]);
  set("folded", ["other"]);
  set("turnSpeed", 250);
  set("rim", false);
  set("rimWidth", 50);
  set("rimWidth", 0);
  set("rimDetail", 0);
  set("rimDetail", 110);
  set("orbit", "turntable");
  set("orbit", "sideways");
  set("turnTime", 10);
  set("turnTime", 1);
  set("occlusion", false);
  set("occlusionStrength", 150);
  set("occlusionStrength", 1000);
  set("opening", false);
  set("opening", 1);
  assert.deepEqual(JSON.parse(store.get("prefs")), { theme: "light", backdrop: "solid", shaded: true, accent: "#c2410c", scale: 150, thumbs: "wire-hidden", turning: true, tileSize: 1, side: true, sideWidth: 300, folded: ["types"], sort: "modified", moveSpeed: 100, turnSpeed: 250, rim: false, rimWidth: 50, rimDetail: 0, orbit: "turntable", turnTime: 10, occlusion: false, occlusionStrength: 150, opening: false, style: "edges", parallel: false, autoUpdate: true, lastUpdateCheck: 0, pane: true });
  assert.equal(isDark(), false);
  assert.equal(document.documentElement.dataset.theme, "light");
  assert.equal(document.documentElement.style.zoom, 1.5);
});

test("a 3D mouse speed saved by an older version stays as fast", () => {
  store.set("prefs", '{"theme":"dark","mouseMove":225,"mouseTurn":400}');
  for (let start = 0; start < 2; start++) {
    load();
    assert.deepEqual([prefs.moveSpeed, prefs.turnSpeed], [100, 175]);
  }
  set("turnSpeed", 200); // from here on, only the new values are kept
  load();
  assert.deepEqual([prefs.moveSpeed, prefs.turnSpeed], [100, 200]);
  assert.ok(!store.get("prefs").includes("mouse"));
});
