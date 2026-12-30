/* Deleting a file: ask the service whether it can be deleted, then its owner, then do it. */
import { request, thumbUrl } from "./api.js";
import { ask } from "./ask.js";
import { deleteText } from "./format.js";
import { save } from "./notes.js";
import { prefs } from "./prefs.js";
import { toast } from "./toast.js";

let busy = false;

/* Returns whether the file is in the Recycle Bin now */
export async function remove(file) {
  if (busy) return false;
  busy = true;
  const address = `/api/files/${file.id}/delete`;
  try {
    const { path, assemblies } = await request(address);
    const picture = file.status === "ready" ? Object.assign(new Image(), { src: thumbUrl(file, prefs.thumbs), alt: "", crossOrigin: "anonymous" }) : null;
    if (!(await ask({ ...deleteText(file, assemblies), picture, action: "Delete", grave: true }))) return false;
    await save(); // what was just written about the file
    const { recycled } = await request(address, { method: "POST", body: { path } });
    if (recycled) toast(`${file.name} is in the Recycle Bin`);
    else await ask({ title: "Look in the Recycle Bin", lines: [path, "The file was deleted, but Windows did not confirm that it is in the Recycle Bin."] });
    return true;
  } catch (e) {
    await ask({ title: "This file was not deleted", lines: [file.path, e.message] });
    return false;
  } finally {
    busy = false;
  }
}
