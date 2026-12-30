/* Runs before anything is drawn. MICA is set by background.rs if Windows paints behind the page. A window for a single file says which one. A browser gets the number in the address. */
{
  const label = window.__TAURI_INTERNALS__?.metadata.currentWindow.label, asked = new URLSearchParams(location.search).get("view");
  const id = label?.match(/^view-(\d+)$/)?.[1] ?? asked;
  if (id) document.documentElement.dataset.view = id;
  document.documentElement.toggleAttribute("data-mica", window.MICA === true);
}
