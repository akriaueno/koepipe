const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const checkButton = document.querySelector("#check-button");
const recordButton = document.querySelector("#record-button");
const recordButtonText = document.querySelector("#record-button-text");
const clearLogButton = document.querySelector("#clear-log");
const apiKeyInput = document.querySelector("#api-key-input");
const apiKeyStatus = document.querySelector("#api-key-status");
const saveApiKeyButton = document.querySelector("#save-api-key");
const languageSelect = document.querySelector("#language-select");
const providerModel = document.querySelector("#provider-model");
const settingsDatabase = document.querySelector("#settings-database");
const shortcutText = document.querySelector("#shortcut-text");
const shortcutStrip = document.querySelector("#shortcut-strip");
const log = document.querySelector("#log");

const lastResult = document.querySelector("#last-result");
const lastProvider = document.querySelector("#last-provider");
const lastLength = document.querySelector("#last-length");
const liveTranscript = document.querySelector("#live-transcript");
let pending = false;
let recording = false;
let transcribing = false;
let shortcutActive = false;
let liveText = "";

function displayStatus(status) {
  switch (status) {
    case "Inserted":
      return "Pasted";
    case "ClipboardOnly":
      return "Copied";
    default:
      return status;
  }
}

function setStatus(_text, tone = "idle") {
  document.body.dataset.tone = tone;
}

function addLog(message, tone = "") {
  const item = document.createElement("li");
  item.className = tone;
  item.textContent = `${new Date().toLocaleTimeString()}  ${message}`;
  log.prepend(item);
}

function refreshControls() {
  checkButton.disabled = pending || recording || transcribing;
  apiKeyInput.disabled = pending || recording || transcribing;
  languageSelect.disabled = pending || recording || transcribing;
  saveApiKeyButton.disabled = pending || recording || transcribing;
  recordButton.disabled = transcribing || (pending && !recording);
  recordButton.classList.toggle("recording", recording);
  recordButton.classList.toggle("transcribing", transcribing);
  recordButton.dataset.state = transcribing ? "transcribing" : recording ? "recording" : "ready";
  recordButtonText.textContent = transcribing
    ? "Transcribing..."
    : recording
      ? "Recording..."
      : "Hold Record";
  shortcutStrip.classList.toggle("active", shortcutActive || recording);
}

function setPending(isPending) {
  pending = isPending;
  refreshControls();
}

function setRecording(isRecording) {
  recording = isRecording;
  refreshControls();
}

function setTranscribing(isTranscribing) {
  transcribing = isTranscribing;
  refreshControls();
}

function setShortcutActive(isActive) {
  shortcutActive = isActive;
  refreshControls();
}

function updateProviderSettings(report) {
  apiKeyStatus.textContent = report.has_api_key ? "Saved" : "Missing";
  apiKeyStatus.classList.toggle("saved", report.has_api_key);
  apiKeyStatus.classList.toggle("missing", !report.has_api_key);
  languageSelect.value = report.language || "ja";
  providerModel.textContent = report.model;
  settingsDatabase.textContent = report.database_path;
}

function updateChecks(report) {
  for (const key of ["microphone", "clipboard", "paste_injection", "hotkey", "provider_api_key"]) {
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
  const status = displayStatus(result.status);
  lastResult.textContent = status;
  lastProvider.textContent = result.provider;
  lastLength.textContent = `${result.char_count} chars`;
  setStatus(status, result.status === "Inserted" || result.status === "ClipboardOnly" ? "ok" : "error");
  addLog(`${status}: ${result.char_count} chars from ${result.provider}`, "ok");
}

async function checkEnvironment() {
  setPending(true);
  setStatus("Checking", "busy");
  try {
    const report = await invoke("check_environment");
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
  setTranscribing(false);
  setStatus("Recording", "busy");
  liveText = "";
  liveTranscript.textContent = "-";
  addLog(`${source} recording started`);
  try {
    await invoke("start_recording");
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
  setTranscribing(true);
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
    setTranscribing(false);
    setShortcutActive(false);
    setPending(false);
  }
}

checkButton.addEventListener("click", checkEnvironment);
apiKeyInput.addEventListener("input", refreshControls);
languageSelect.addEventListener("change", refreshControls);
saveApiKeyButton.addEventListener("click", async () => {
  setPending(true);
  setStatus("Saving", "busy");
  try {
    const report = await invoke("save_provider_settings", {
      apiKey: apiKeyInput.value,
      language: languageSelect.value,
    });
    apiKeyInput.value = "";
    updateProviderSettings(report);
    addLog("Settings saved", "ok");
    await checkEnvironment();
  } catch (error) {
    addLog(String(error), "error");
    setStatus("Error", "error");
  } finally {
    setPending(false);
  }
});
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
    shortcutText.textContent = await invoke("default_shortcut");
    updateProviderSettings(await invoke("provider_settings"));
    await listen("koepipe-record-started", (event) => {
      liveText = "";
      liveTranscript.textContent = "-";
      setShortcutActive(true);
      setTranscribing(false);
      setRecording(true);
      setStatus("Recording", "busy");
      addLog(`Shortcut ${event.payload} pressed`);
    });
    await listen("koepipe-record-stopping", (event) => {
      setRecording(false);
      setTranscribing(true);
      setShortcutActive(false);
      setStatus("Transcribing", "busy");
      addLog(`Shortcut ${event.payload} released`);
    });
    await listen("koepipe-record-delta", (event) => {
      liveText += event.payload;
      liveTranscript.textContent = liveText || "-";
    });
    await listen("koepipe-record-finished", (event) => {
      applyRecordResult(event.payload);
      setRecording(false);
      setTranscribing(false);
      setShortcutActive(false);
      setPending(false);
    });
    await listen("koepipe-record-error", (event) => {
      addLog(String(event.payload), "error");
      setStatus("Error", "error");
      setRecording(false);
      setTranscribing(false);
      setShortcutActive(false);
      setPending(false);
    });
  } catch (error) {
    addLog(String(error), "error");
  }
  refreshControls();
  await checkEnvironment();
}

boot();
