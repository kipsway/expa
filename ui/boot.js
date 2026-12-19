import init from "./ui_wasm.js";

init().catch((err) => {
  const bar = document.getElementById("notice-bar");
  if (bar) {
    bar.hidden = false;
    bar.textContent = "Ошибка загрузки WASM-интерфейса: " + String(err);
  }
  if (window.ipc && window.ipc.postMessage) {
    window.ipc.postMessage(
      JSON.stringify({ type: "ui_boot_error", message: String(err) })
    );
  }
});
