const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const configPath = document.querySelector("#config-path");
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
const liveTranscript = document.querySelector("#live-transcript");
let pending = false;
let recording = false;
let configuredShortcut = "";
let liveText = "";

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

function refreshControls() {
  checkButton.disabled = pending || recording;
  configPath.disabled = pending || recording;
  recordButton.disabled = pending && !recording;
  recordButton.classList.toggle("recording", recording);
  recordButton.textContent = recording ? "Release to Stop" : "Hold Record";
}

function setPending(isPending) {
  pending = isPending;
  refreshControls();
}

function setRecording(isRecording) {
  recording = isRecording;
  refreshControls();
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
  setStatus(result.status, result.status === "Inserted" || result.status === "ClipboardOnly" ? "ok" : "error");
  addLog(`${result.status}: ${result.char_count} chars from ${result.provider}`, "ok");
}

async function checkEnvironment() {
  setPending(true);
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
    setPending(false);
  }
}

async function startHold(source) {
  if (recording || pending) {
    return;
  }

  setPending(true);
  setStatus("Recording", "busy");
  liveText = "";
  liveTranscript.textContent = "-";
  addLog(`${source} recording started`);
  try {
    await invoke("start_recording", {
      configPath: configPath.value,
    });
    setRecording(true);
  } catch (error) {
    addLog(String(error), "error");
    setStatus("Error", "error");
  } finally {
    setPending(false);
  }
}

async function stopHold(source) {
  if (!recording || pending) {
    return;
  }

  setPending(true);
  setStatus("Transcribing", "busy");
  addLog(`${source} recording stopped`);
  try {
    const result = await invoke("stop_recording");
    applyRecordResult(result);
  } catch (error) {
    addLog(String(error), "error");
    setStatus("Error", "error");
  } finally {
    setRecording(false);
    setPending(false);
  }
}

checkButton.addEventListener("click", checkEnvironment);
recordButton.addEventListener("pointerdown", (event) => {
  event.preventDefault();
  recordButton.setPointerCapture(event.pointerId);
  startHold("Button");
});
recordButton.addEventListener("pointerup", (event) => {
  event.preventDefault();
  stopHold("Button");
});
recordButton.addEventListener("pointercancel", () => {
  stopHold("Button");
});
recordButton.addEventListener("keydown", (event) => {
  if ((event.key === " " || event.key === "Enter") && !event.repeat) {
    event.preventDefault();
    startHold("Button");
  }
});
recordButton.addEventListener("keyup", (event) => {
  if (event.key === " " || event.key === "Enter") {
    event.preventDefault();
    stopHold("Button");
  }
});
recordButton.addEventListener("contextmenu", (event) => event.preventDefault());
clearLogButton.addEventListener("click", () => {
  log.replaceChildren();
});

async function boot() {
  try {
    configPath.value = await invoke("default_config");
    configuredShortcut = await invoke("default_shortcut");
    shortcutText.textContent = configuredShortcut;
    await listen("koepipe://record-started", (event) => {
      liveText = "";
      liveTranscript.textContent = "-";
      setRecording(true);
      setStatus("Recording", "busy");
      addLog(`Shortcut ${event.payload} pressed`);
    });
    await listen("koepipe://record-stopping", (event) => {
      setStatus("Transcribing", "busy");
      addLog(`Shortcut ${event.payload} released`);
    });
    await listen("koepipe://record-delta", (event) => {
      liveText += event.payload;
      liveTranscript.textContent = liveText || "-";
    });
    await listen("koepipe://record-finished", (event) => {
      applyRecordResult(event.payload);
      setRecording(false);
      setPending(false);
    });
    await listen("koepipe://record-error", (event) => {
      addLog(String(event.payload), "error");
      setStatus("Error", "error");
      setRecording(false);
      setPending(false);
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
  if (!event.repeat) {
    startHold(`Window shortcut ${configuredShortcut}`);
  }
});

window.addEventListener("keyup", (event) => {
  if (!configuredShortcut || !matchesShortcut(event, configuredShortcut)) {
    return;
  }

  event.preventDefault();
  stopHold(`Window shortcut ${configuredShortcut}`);
});

boot();
