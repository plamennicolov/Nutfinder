/* Saving a file as a STEP file: ask where, let the service make it, then say what became of it. */
import { pickTarget, request, tauri } from "./api.js";
import { ask } from "./ask.js";
import { convertedText, stem } from "./format.js";
import { toast } from "./toast.js";

const busy = new Set(); // ids of files

export async function convert(file) {
  if (busy.has(file.id)) return toast(`${file.name} is still being converted`);
  busy.add(file.id);
  try {
    const path = await pickTarget(`${stem(file)}.step`);
    if (!path) return;
    toast(`Converting ${file.name} to STEP`, Infinity);
    const made = await request(`/api/files/${file.id}/convert`, { method: "POST", body: { path } });
    toast("");
    if (await ask({ ...convertedText(made), action: tauri && "Open" })) await tauri.core.invoke("open_file", { path: made.path });
  } catch (e) {
    toast("");
    await ask({ title: "No STEP file was saved", lines: [file.path, String(e?.message ?? e)] });
  } finally {
    busy.delete(file.id);
  }
}
