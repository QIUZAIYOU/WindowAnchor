// Keep WebView2's browser context menu off the always-on-top capture prompt too.
document.addEventListener("contextmenu", (event) => event.preventDefault());
const { invoke } = window.__TAURI__.core;
const bar = document.querySelector(".capture-float");
const recordButton = document.querySelector(".float-record");
const cancelButton = document.querySelector(".float-cancel");
const label = recordButton.querySelector("span");
const original = label.textContent;
let busy = false;
let resetTimer = null;

function resetPrompt() {
  clearTimeout(resetTimer);
  busy = false;
  recordButton.disabled = false;
  cancelButton.disabled = false;
  bar.classList.remove("is-error");
  label.textContent = original;
}

async function recordTarget() {
  if (busy) return;
  busy = true;
  recordButton.disabled = true;
  bar.classList.remove("is-error");
  label.textContent = "正在记录…";
  try {
    await invoke("record_active_target");
    resetPrompt();
  } catch (error) {
    console.error("record_active_target", error);
    bar.classList.add("is-error");
    label.textContent = "请回到主窗口重试";
    clearTimeout(resetTimer);
    resetTimer = setTimeout(resetPrompt, 2200);
    busy = false;
    recordButton.disabled = false;
  }
}

async function cancelRecording() {
  if (busy) return;
  busy = true;
  cancelButton.disabled = true;
  try {
    await invoke("cancel_capture");
    resetPrompt();
  } catch (error) {
    console.error("cancel_capture", error);
    busy = false;
    cancelButton.disabled = false;
  }
}

recordButton.addEventListener("click", recordTarget);
cancelButton.addEventListener("click", cancelRecording);
