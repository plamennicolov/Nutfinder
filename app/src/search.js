/* Choosing how to search, in the settings and at the first start. */
import { request } from "./api.js";
import { bytes, modelText, showShare, suitsText } from "./format.js";

const $ = (id) => document.getElementById(id);
let host = null; // { toast(text), changed() }
let models = null;

const make = (tag, props = {}, ...children) => {
  const el = Object.assign(document.createElement(tag), props);
  el.append(...children);
  return el;
};

const ABOUT = {
  "embeddinggemma-2": "Also looks at the pictures, so it finds parts by what they look like, whatever their files are called. Understands whole sentences. Works together with the built-in search.",
  "mistral-multimodal-embed-1b": "Does the same with a larger model from another maker. In our tests the right part came first more often.",
};

/* A line for each way to search */
function options(box, name, chosen) {
  const line = (value, title, about, size, suits) => {
    const fits = suitsText(suits), disabled = suits?.level === "no" && value !== chosen;
    const radio = make("input", { type: "radio", name, value, disabled, checked: !disabled && value === (chosen ?? "") });
    return make("label", { className: "row" }, radio, make("span", {}, make("b", { textContent: title }), make("span", { className: "hint", textContent: about }), ...(fits ? [make("span", { className: "hint suits", textContent: fits })] : [])), make("output", { textContent: size }));
  };
  const lines = [
    line("", "Built-in search", "Compares words: names, notes, part names, texts and folders. Knows other words for the same part in English and Bulgarian, and forgives typing mistakes.", "No download"),
    ...models.map((m) => line(m.name, m.title, ABOUT[m.name] ?? "", m.here >= m.bytes ? "On this computer" : `Download ${bytes(m.bytes)}`, m.suits)),
  ];
  // Drawn again only if something changed, or the keyboard would lose its place
  const state = JSON.stringify([chosen, models]);
  if (box.dataset.state !== state) box.replaceChildren(...lines);
  box.dataset.state = state;
}

const picked = (box) => box.querySelector("input:checked")?.value || null;

async function choose(model) {
  try {
    await request("/api/search-model", { method: "POST", body: { model } });
    host.changed();
  } catch (e) {
    host.toast(e.message);
  }
}

export function setup(h) {
  host = h;
  $("s-models").onchange = () => choose(picked($("s-models")));
  $("s-model-again").onclick = () => choose(picked($("s-models")));
  $("choose").onclose = () => {
    $("body").inert = $("search").inert = false;
    if ($("choose").returnValue === "done") choose(picked($("c-models"))); };
  $("c-done").value = "done";
}

/* The first start, and once after an update from a version that did not ask */
export async function ask() {
  if ($("choose").open || ask.done || document.querySelector("dialog[open]")) return;
  ask.done = true; // closed without an answer: the next start asks again
  models = (await request("/api/library")).search.models;
  options($("c-models"), "first-model", models.find((m) => m.suits.level !== "no")?.name);
  $("body").inert = $("search").inert = true; // but the window can still be moved and closed
  $("choose").show();
}

export function show(report) {
  models = report.models;
  options($("s-models"), "model", report.chosen === "ask" ? null : report.chosen);
  const { title, hint, retry, share } = modelText(report);
  $("s-model-state").hidden = !title;
  $("s-model-text").textContent = title;
  $("s-model-hint").textContent = hint;
  showShare($("s-model-share"), share);
  $("s-model-again").hidden = !retry;
  $("s-spare").replaceChildren(...models.filter((m) => m.here && m.name !== report.chosen).map((m) => {
    const remove = make("button", { className: "btn", type: "button", textContent: "Delete the model" });
    remove.onclick = async () => {
      try {
        await request(`/api/search-model/${m.name}/remove`, { method: "POST" });
        host.toast(`${m.title} was deleted. It can be downloaded again.`);
      } catch (e) {
        host.toast(e.message);
      }
      host.changed();
    };
    return make("div", { className: "row" }, make("div", {}, make("b", { textContent: m.title }), make("span", { className: "hint", textContent: `Not in use here, takes ${bytes(m.here)}. All copies of Nutfinder on this computer share it.` })), remove);
  }));
}
