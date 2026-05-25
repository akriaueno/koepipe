const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const configPath = document.querySelector("#config-path");
const seconds = document.querySelector("#seconds");
const checkButton = document.querySelector("#check-button");
const recordButton = document.querySelector("#record-button");
const clearLogButton = document.querySelector("#clear-log");
const shortcutText = document.querySelector("#shortcut-text");
const statusPill = document.querySelector("#status-pill");
const statusText = document.querySelector("#status-text");
const log = document.querySelector("#log");

const lastResult = document.querySelector("#last-result");
const lastProvider = document.querySelector("#last-provider");
const lastLength = document.querySelector("#last-length");
let busy = false;
let configuredShortcut = "";

function setStatus(text, tone = "idle") {
  statusText.textContent = text;
  statusPill.className = `status-pill ${tone}`;
}

function addLog(message, tone = "") {
  const item = document.createElement("li");
  item.className = tone;
  item.textContent = `${new Date().toLocaleTimeString()}  ${message}`;
  log.prepend(item);
}

function setBusy(isBusy) {
  busy = isBusy;
  checkButton.disabled = isBusy;
  recordButton.disabled = isBusy;
}

function matchesShortcut(event, shortcut) {
  const parts = shortcut.toLowerCase().split("+");
  const key = parts.at(-1);
  const wantsCtrl = parts.includes("ctrl") || parts.includes("control");
  const wantsAlt = parts.includes("alt");
  const wantsShift = parts.includes("shift");
  const wantsMeta = parts.includes("meta") || parts.includes("cmd") || parts.includes("command");
  const pressedKey = event.code === "Space" ? "space" : event.key.toLowerCase();

  return (
    pressedKey === key &&
    event.ctrlKey === wantsCtrl &&
    event.altKey === wantsAlt &&
    event.shiftKey === wantsShift &&
    event.metaKey === wantsMeta
  );
}

function updateChecks(report) {
  for (const key of ["microphone", "clipboard", "paste_injection", "hotkey"]) {
    const row = document.querySelector(`[data-key="${key}"]`);
    const ok = Boolean(report[key]);
    row.classList.toggle("good", ok);
    row.classList.toggle("bad", !ok);
    row.querySelector("strong").textContent = ok ? "Ready" : "Missing";
  }

  if (report.missing.length === 0) {
    addLog("Environment ready", "ok");
    return;
  }

  for (const missing of report.missing) {
    addLog(missing, "error");
  }
}

function applyRecordResult(result) {
  lastResult.textContent = result.status;
  lastProvider.textContent = result.provider;
  lastLength.textContent = `${result.char_count} chars`;
  setStatus(result.status, result.status === "Inserted" ? "ok" : "error");
  addLog(`${result.status}: ${result.char_count} chars from ${result.provider}`, "ok");
}

async function checkEnvironment() {
  setBusy(true);
  setStatus("Checking", "busy");
  try {
    const report = await invoke("check_environment", {
      configPath: configPath.value,
    });
    updateChecks(report);
    setStatus(report.ready ? "Ready" : "Needs Setup", report.ready ? "ok" : "error");
  } catch (error) {
    addLog(String(error), "error");
    setStatus("Error", "error");
  } finally {
    setBusy(false);
  }
}

async function recordOnce() {
  if (busy) {
    addLog("Shortcut ignored while recording", "error");
    return;
  }

  setBusy(true);
  setStatus("Recording", "busy");
  addLog(`Recording for ${seconds.value}s`);
  try {
    const result = await invoke("record_once", {
      configPath: configPath.value,
      seconds: Number(seconds.value),
    });
    applyRecordResult(result);
  } catch (error) {
    addLog(String(error), "error");
    setStatus("Error", "error");
  } finally {
    setBusy(false);
  }
}

checkButton.addEventListener("click", checkEnvironment);
recordButton.addEventListener("click", recordOnce);
clearLogButton.addEventListener("click", () => {
  log.replaceChildren();
});

async function boot() {
  try {
    configPath.value = await invoke("default_config");
    configuredShortcut = await invoke("default_shortcut");
    shortcutText.textContent = configuredShortcut;
    await listen("koepipe://record-started", (event) => {
      setBusy(true);
      setStatus("Recording", "busy");
      addLog(`Shortcut ${event.payload} pressed`);
    });
    await listen("koepipe://record-finished", (event) => {
      applyRecordResult(event.payload);
      setBusy(false);
    });
    await listen("koepipe://record-error", (event) => {
      addLog(String(event.payload), "error");
      setStatus("Error", "error");
      setBusy(false);
    });
  } catch (error) {
    addLog(String(error), "error");
  }
  await checkEnvironment();
}

window.addEventListener("keydown", (event) => {
  if (!configuredShortcut || !matchesShortcut(event, configuredShortcut)) {
    return;
  }

  event.preventDefault();
  addLog(`Window shortcut ${configuredShortcut} pressed`);
  recordOnce();
});

boot();
