// The page and its scripts must fit together: every id a script asks for exists, and nothing comes from the internet.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const SRC = new URL("../src/", import.meta.url);
const html = readFileSync(new URL("index.html", SRC), "utf8");
const scripts = readdirSync(SRC).filter((f) => f.endsWith(".js"));

test("every id used in the scripts exists in the page", () => {
  const ids = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]));
  assert.equal(new Set(html.match(/\bid="[^"]+"/g)).size, html.match(/\bid="[^"]+"/g).length, "an id is used twice");
  for (const f of scripts) {
    const code = readFileSync(new URL(f, SRC), "utf8");
    for (const [, id] of code.matchAll(/\$\("([^"]+)"\)/g)) assert.ok(ids.has(id), `${f} uses missing id ${id}`);
  }
});

test("nothing is loaded from the internet", () => {
  for (const f of ["index.html", "style.css", ...scripts]) {
    const code = readFileSync(new URL(f, SRC), "utf8").replaceAll("http://www.w3.org/2000/svg", "");
    assert.doesNotMatch(code, /https?:\/\//, f);
  }
});
