const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const state = {
  mode: "projects", // "projects" | "single"
  workspaceRoot: "",
  projects: [],
  singles: [],
  activeProjectSlug: null,
  dspParams: null,
  saveRawBackup: true,
  isRecording: false,
  previewUrl: null,
};

const els = {
  shareDialog: document.getElementById("shareDialog"),
  shareOpenBtn: document.getElementById("shareOpenBtn"),
  shareClose: document.getElementById("shareClose"),
  shareQr: document.getElementById("shareQr"),
  shareAddress: document.getElementById("shareAddress"),
  shareExpiry: document.getElementById("shareExpiry"),
  shareStartBtn: document.getElementById("shareStartBtn"),
  shareRefreshBtn: document.getElementById("shareRefreshBtn"),
  shareStopBtn: document.getElementById("shareStopBtn"),
  shareMessage: document.getElementById("shareMessage"),
  sharedDeviceList: document.getElementById("sharedDeviceList"),
  inputStatus: document.getElementById("inputStatus"),
  inputLevel: document.getElementById("inputLevel"),
  retryMic: document.getElementById("retryMic"),
  chainOffset: document.getElementById("chainOffset"),
  chainHeading: document.getElementById("chainHeading"),
  previewTuning: document.getElementById("previewTuning"),
  channel: document.getElementById("channel"),
  autoCut: document.getElementById("autoCut"),
  autoPace: document.getElementById("autoPace"),
  paceReadout: document.getElementById("paceReadout"),
  restartBar: document.getElementById("restartBar"),
  markRetake: document.getElementById("markRetake"),
  undoMark: document.getElementById("undoMark"),
  markCount: document.getElementById("markCount"),
  focusHint: document.getElementById("focusHint"),
  slFocus: document.getElementById("slFocus"),
  valFocus: document.getElementById("valFocus"),
  slEar: document.getElementById("slEar"),
  valEar: document.getElementById("valEar"),
  chainDialog: document.getElementById("chainDialog"),
  chainClose: document.getElementById("chainClose"),
  chainSource: document.getElementById("chainSource"),
  chainProfile: document.getElementById("chainProfile"),
  chainStart: document.getElementById("chainStart"),
  chainBypass: document.getElementById("chainBypass"),
  chainAudio: document.getElementById("chainAudio"),
  chainControls: document.getElementById("chainControls"),
  chainMessage: document.getElementById("chainMessage"),
  chainUse: document.getElementById("chainUse"),
  chainExport: document.getElementById("chainExport"),
  exportFolder: document.getElementById("exportFolder"),
  liveDot: document.getElementById("liveDot"),
  srBadge: document.getElementById("srBadge"),
  tabProjects: document.getElementById("tabProjects"),
  tabSingle: document.getElementById("tabSingle"),
  micSelect: document.getElementById("micSelect"),
  outSelect: document.getElementById("outSelect"),
  openRootBtn: document.getElementById("openRootBtn"),
  projectsSidebar: document.getElementById("projectsSidebar"),
  singleSidebar: document.getElementById("singleSidebar"),
  newProjectToggle: document.getElementById("newProjectToggle"),
  newProjectBox: document.getElementById("newProjectBox"),
  newProjectInput: document.getElementById("newProjectInput"),
  newProjectFolder: document.getElementById("newProjectFolder"),
  pickProjectFolderBtn: document.getElementById("pickProjectFolderBtn"),
  clearProjectFolderBtn: document.getElementById("clearProjectFolderBtn"),
  createProjectBtn: document.getElementById("createProjectBtn"),
  projectList: document.getElementById("projectList"),
  singleList: document.getElementById("singleList"),
  rawBackupToggle: document.getElementById("rawBackupToggle"),
  workspaceRootInput: document.getElementById("workspaceRootInput"),
  pickWorkspaceBtn: document.getElementById("pickWorkspaceBtn"),
  saveRootBtn: document.getElementById("saveRootBtn"),
  presetSelect: document.getElementById("presetSelect"),
  bypassBtn: document.getElementById("bypassBtn"),
  tuneToggleBtn: document.getElementById("tuneToggleBtn"),
  tuneDrawer: document.getElementById("tuneDrawer"),
  gatePill: document.getElementById("gatePill"),
  grPill: document.getElementById("grPill"),
  peakPill: document.getElementById("peakPill"),
  targetKicker: document.getElementById("targetKicker"),
  targetTitle: document.getElementById("targetTitle"),
  timerDisplay: document.getElementById("timerDisplay"),
  waveCanvas: document.getElementById("waveCanvas"),
  vuFill: document.getElementById("vuFill"),
  takeLabelInput: document.getElementById("takeLabelInput"),
  recordBtn: document.getElementById("recordBtn"),
  recordBtnText: document.getElementById("recordBtnText"),
  statusMessage: document.getElementById("statusMessage"),
  chunksHeader: document.getElementById("chunksHeader"),
  openProjectFolderBtn: document.getElementById("openProjectFolderBtn"),
  chunksList: document.getElementById("chunksList"),
  customOption: document.getElementById("customOption"),
  outputLevel: document.getElementById("outputLevel"),
  testBtn: document.getElementById("testBtn"),
  endTest: document.getElementById("endTest"),
  testStatus: document.getElementById("testStatus"),
  slAi: document.getElementById("slAi"),
  chainAi: document.getElementById("chainAi"),
  slImpact: document.getElementById("slImpact"),
  valImpact: document.getElementById("valImpact"),
  slEss: document.getElementById("slEss"),
  valEss: document.getElementById("valEss"),
  monitorBtn: document.getElementById("monitorBtn"),
  monitorRoute: document.getElementById("monitorRoute"),
  virtualMicBtn: document.getElementById("virtualMicBtn"),
  virtualMicRoute: document.getElementById("virtualMicRoute"),
  player: document.getElementById("player"),
  previewLabel: document.getElementById("previewLabel"),
  compareBtn: document.getElementById("compareBtn"),
  closePlayer: document.getElementById("closePlayer"),
  previewAudio: document.getElementById("previewAudio"),
  slGain: document.getElementById("slGain"),
  slWarmth: document.getElementById("slWarmth"),
  slMud: document.getElementById("slMud"),
  slPresence: document.getElementById("slPresence"),
  slNoise: document.getElementById("slNoise"),
  slBreath: document.getElementById("slBreath"),
  slGate: document.getElementById("slGate"),
  slComp: document.getElementById("slComp"),
  slSub: document.getElementById("slSub"),
  slSmooth: document.getElementById("slSmooth"),
  valGain: document.getElementById("valGain"),
  valWarmth: document.getElementById("valWarmth"),
  valMud: document.getElementById("valMud"),
  valPresence: document.getElementById("valPresence"),
  valNoise: document.getElementById("valNoise"),
  valBreath: document.getElementById("valBreath"),
  valGate: document.getElementById("valGate"),
  valComp: document.getElementById("valComp"),
  valSub: document.getElementById("valSub"),
  valSmooth: document.getElementById("valSmooth"),
};

async function refreshShareStatus() {
  let status = await invoke("local_share_status");
  if (status.active && status.pairingExpiresAt <= Math.floor(Date.now() / 1000) + 10) {
    await invoke("start_local_share");
    status = await invoke("local_share_status");
  }
  els.shareQr.innerHTML = status.qrSvg || "Start sharing to create a QR code.";
  els.shareAddress.textContent = status.url || "";
  els.shareExpiry.textContent = status.pairingExpiresAt
    ? `Pairing code refreshes at ${new Date(status.pairingExpiresAt * 1000).toLocaleTimeString()}` : "";
  els.shareStartBtn.classList.toggle("hidden", status.active);
  els.shareRefreshBtn.classList.toggle("hidden", !status.active);
  els.shareStopBtn.classList.toggle("hidden", !status.active);
  const devices = status.devices || [];
  els.sharedDeviceList.innerHTML = devices.length ? devices.map(device =>
    `<div class="shared-device"><span><strong>${escapeHtml(device.name)}</strong><small>${escapeHtml(device.fingerprint.slice(0, 16))}… · ${escapeHtml(new Date(device.connectedAt).toLocaleString())}</small></span><button data-revoke="${escapeHtml(device.fingerprint)}" class="small-btn">Remove</button></div>`
  ).join("") : "<span>No paired devices</span>";
  els.sharedDeviceList.querySelectorAll("[data-revoke]").forEach(button => button.addEventListener("click", async () => {
    try { await invoke("revoke_shared_device", { fingerprint: button.dataset.revoke }); await refreshShareStatus(); }
    catch (error) { els.shareMessage.textContent = String(error); }
  }));
}

const waveCtx = els.waveCanvas.getContext("2d");

function formatDuration(sec) {
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  const tenths = Math.floor((sec % 1) * 10);
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${tenths}`;
}

function setStatus(msg) {
  els.statusMessage.textContent = msg;
}

function activeProject() {
  return state.projects.find((p) => p.slug === state.activeProjectSlug) || null;
}

function syncSlidersFromParams(p) {
  if (!p) return;
  els.presetSelect.value = p.preset_id;
  els.bypassBtn.textContent = p.bypass ? "DSP: BYPASS" : "DSP: ON";
  els.bypassBtn.classList.toggle("bypassed", p.bypass);

  els.slGain.value = p.input_gain_db;
  els.slWarmth.value = p.warmth_115hz_db;
  els.slMud.value = p.mud_cut_320hz_db;
  els.slPresence.value = p.presence_3500hz_db;
  els.slFocus.value = Math.round((p.voice_focus ?? 0.78) * 100);
  els.valFocus.textContent = els.slFocus.value + "%";
  els.focusHint.textContent = p.close_rms>0
    ? "Voice Focus calibrated · " + Math.round(20*Math.log10(p.close_rms)) + " dBFS. Lower Focus if words fade."
    : "Voice Focus adapts automatically. Test Mic learns your speaking level.";
  els.slEar.value = Math.round(p.earphone * 100);
  els.valEar.textContent = els.slEar.value + "%";
  els.slAi.value = Math.round(p.ai_mix * 100);
  els.slNoise.disabled = els.slGate.disabled = p.ai_mix > 0;
  els.slAi.disabled = !!p.bypass;
  els.slImpact.value = Math.round(p.impact_reduction * 100);
  els.valImpact.textContent = els.slImpact.value + "%";
  els.slEss.value = Math.round(p.de_esser * 100);
  els.valEss.textContent = els.slEss.value + "%";
  els.slNoise.value = Math.round(p.noise_reduction * 100);
  els.valNoise.textContent = els.slNoise.value + "%";
  els.slBreath.value = Math.round(p.breath_suppression * 100);
  els.valBreath.textContent = els.slBreath.value + "%";
  els.slGate.value = p.gate_open_db;
  els.slComp.value = p.comp_threshold_db;
  els.slSub.value = Math.round(p.sub_warmth_mix * 100);
  els.slSmooth.value = Math.round((p.smooth_voice ?? 0) * 100);

  els.valGain.textContent = `${p.input_gain_db >= 0 ? "+" : ""}${p.input_gain_db.toFixed(1)} dB`;
  els.valWarmth.textContent = `${p.warmth_115hz_db >= 0 ? "+" : ""}${p.warmth_115hz_db.toFixed(1)} dB`;
  els.valMud.textContent = `${p.mud_cut_320hz_db >= 0 ? "+" : ""}${p.mud_cut_320hz_db.toFixed(1)} dB`;
  els.valPresence.textContent = `${p.presence_3500hz_db >= 0 ? "+" : ""}${p.presence_3500hz_db.toFixed(1)} dB`;
  els.valGate.textContent = `${p.gate_open_db.toFixed(0)} dB`;
  els.valComp.textContent = `${p.comp_threshold_db.toFixed(0)} dB`;
  els.valSub.textContent = `${Math.round(p.sub_warmth_mix * 100)}%`;
  els.valSmooth.textContent = `${Math.round((p.smooth_voice ?? 0) * 100)}%`;
}

function renderAll() {
  // Mode tabs
  const isProj = state.mode === "projects";
  els.tabProjects.classList.toggle("active", isProj);
  els.tabSingle.classList.toggle("active", !isProj);
  els.projectsSidebar.classList.toggle("hidden", !isProj);
  els.singleSidebar.classList.toggle("hidden", isProj);

  els.workspaceRootInput.value = state.workspaceRoot;
  els.rawBackupToggle.checked = state.saveRawBackup;

  // Render projects list
  els.projectList.innerHTML = "";
  if (state.projects.length === 0) {
    els.projectList.innerHTML = `<div class="empty-state">No projects yet.<br/>Click <b>+ New</b> to start.</div>`;
  } else {
    for (const proj of state.projects) {
      const div = document.createElement("div");
      div.className = `project-item ${proj.slug === state.activeProjectSlug ? "active" : ""}`;
      div.innerHTML = `
        <div class="item-title">${escapeHtml(proj.name)}</div>
        <div class="item-meta">
          <span>${proj.chunks.length} chunk${proj.chunks.length === 1 ? "" : "s"}</span>
          <span>${proj.slug}</span>
        </div>
      `;
      div.addEventListener("click", () => {
        if (state.isRecording) return;
        state.activeProjectSlug = proj.slug;
        renderAll();
      });
      els.projectList.appendChild(div);
    }
  }

  // Render single voiceovers sidebar
  els.singleList.innerHTML = "";
  if (state.singles.length === 0) {
    els.singleList.innerHTML = `<div class="empty-state">No single takes yet.</div>`;
  } else {
    for (const rec of state.singles) {
      const div = document.createElement("div");
      div.className = "single-item";
      div.innerHTML = `
        <div class="item-title">${escapeHtml(rec.title)}</div>
        <div class="item-meta">
          <span>${formatDuration(rec.duration_sec)}</span>
          <span>${rec.peak_dbfs.toFixed(1)} dB</span>
        </div>
      `;
      div.addEventListener("click", () => playPreview(rec));
      els.singleList.appendChild(div);
    }
  }

  const project = isProj ? activeProject() : null;
  els.targetKicker.textContent = "";
  els.targetTitle.textContent = isProj ? project?.name || "Choose project" : "";
  els.takeLabelInput.placeholder = "Title (optional)";
  els.recordBtnText.textContent = state.isRecording ? "Stop" : "Record";
  const takes = isProj ? project?.chunks || [] : state.singles;
  els.chunksHeader.textContent = "Recordings · " + takes.length;
  els.openProjectFolderBtn.classList.toggle("hidden", isProj && !project);
  renderChunksList(takes,isProj,project?.slug);
  updatePacingControls();
  if (!testing) showTest(false);
  els.recordBtn.classList.toggle("recording", state.isRecording);
  els.liveDot.classList.toggle("recording", state.isRecording);
  syncSlidersFromParams(state.dspParams);
}

function renderChunksList(items, isProjectChunk, projectSlug) {
  els.chunksList.innerHTML = "";
  if (!items || items.length === 0) {
    els.chunksList.innerHTML = `<div class="empty-state">${
      isProjectChunk
        ? "No recordings yet."
        : "No recordings yet."
    }</div>`;
    return;
  }

  for (const item of items) {
    const row = document.createElement("div");
    row.className = "chunk-row";
    const title = isProjectChunk ? item.label : item.title;
    row.innerHTML = `
      <div class="chunk-info">
        <div class="chunk-name" title="${escapeHtml(item.filename)}">${escapeHtml(title)}</div>
        <div class="chunk-sub">${formatDuration(item.duration_sec)} · ${item.sample_rate/1000} kHz</div>
      </div>
      <div class="chunk-actions">
        <button class="small-btn play-btn">▶ Studio</button>
        ${item.master ? '<button class="small-btn master-btn">▶ Master</button>' : ""}
        <button class="small-btn chain-btn" title="Reprocess this take with a voice profile">Voice Chain</button>
        <button class="small-btn dir-btn">Folder</button>
        <button class="danger-btn del-btn" aria-label="Delete recording" title="Delete recording">✕</button>
      </div>
    `;

    row.querySelector(".chain-btn").addEventListener("click", () => openChain(item));
    if (item.master) {
      const m = item.master;
      const line = document.createElement("div");
      line.className = "master-summary";
      line.textContent = [m.wpm ? Math.round(m.wpm) + " WPM" : "", m.cuts + " edits", ...m.review].filter(Boolean).join(" · ");
      row.querySelector(".chunk-info").appendChild(line);
      row.querySelector(".master-btn").addEventListener("click", () => playPreview(item, false, false, true));
    }
    row.querySelector(".play-btn").addEventListener("click", () => playPreview(item));
    row.querySelector(".dir-btn").addEventListener("click", () => invoke("open_in_folder", { path: item.path }));
    row.querySelector(".del-btn").addEventListener("click", async () => {
      if (state.isRecording || !window.confirm("Delete this recording and its backups?")) return;
      try {
        if (isProjectChunk) {
          const updated = await invoke("delete_chunk", { projectSlug, chunkId: item.id });
          const idx = state.projects.findIndex((p) => p.slug === updated.slug);
          if (idx >= 0) state.projects[idx] = updated;
        } else {
          state.singles = await invoke("delete_single_voiceover", { recordId: item.id });
        }
        if (previewItem?.path === item.path) closePreview();
        setStatus(`Deleted ${item.filename}`);
        renderAll();
      } catch (err) {
        setStatus(`Delete failed: ${err}`);
      }
    });

    els.chunksList.appendChild(row);
  }
}

let previewItem = null;
let previewRaw = false;
let previewRequest = 0;
let starting = false;
let testing = false;
let monitoring = false;
let changingTest = false;
let customProfile = null;
const customKey = "deepvoice.custom.v1";

function rememberProfile(params) {
  if (params.preset_id === "custom") {
    customProfile = {...params, bypass:false};
    els.customOption.disabled = false;
  }
  try {
    if (params.preset_id === "custom") window.localStorage?.setItem(customKey,JSON.stringify(customProfile));
    window.localStorage?.setItem("deepvoice.profile",params.preset_id);
    window.localStorage?.setItem("deepvoice.ai",String(params.ai_mix));
  } catch { setStatus("Settings will last for this session only"); }
}

function referenceKey(name) {return "deepvoice.focus.v1." + name;}
function micReference(name = activeMic || els.micSelect.value) {
  if (!name) return 0;
  try {
    const value = Number(window.localStorage?.getItem(referenceKey(name)));
    return value >= 0.003 && value <= 0.35 ? value : 0;
  } catch {return 0;}
}
let lastMeter = 0;
let activeMic = "";
let reconnecting = null;
let lastSignal = 0;
let testPeak = -100;
let slowTestNotice = false;

async function populateDeviceSelect(selectEl, cmd, emptyText) {
  const devices = await invoke(cmd);
  const previous = selectEl.value;
  selectEl.innerHTML = "";
  for (const dev of devices) {
    const option = document.createElement("option");
    option.value = dev.name;
    option.textContent = dev.name;
    option.selected = dev.is_default;
    selectEl.appendChild(option);
  }
  if (devices.some(d=>d.name===previous)) {
    selectEl.value = previous;
  } else {
    const def = devices.find(d=>d.is_default) || devices[0];
    if (def) selectEl.value = def.name;
  }
  if (!devices.length && emptyText) els.inputStatus.textContent = emptyText;
  return devices;
}

async function listMics() {
  return populateDeviceSelect(els.micSelect, "get_input_devices", "No microphone");
}

async function listOutputs() {
  return populateDeviceSelect(els.outSelect, "get_output_devices", "");
}

function freshInput() {
  return Date.now()-lastMeter < 1600 && (!els.micSelect.value || activeMic===els.micSelect.value);
}

async function connectMic(refresh=false) {
  if (reconnecting) return reconnecting;
  if (state.isRecording || testing) throw Error("Stop the take to reconnect");
  reconnecting = (async () => {
    els.inputStatus.textContent = "Connecting…";
    els.micSelect.disabled = els.retryMic.disabled = true;
    if (monitoring) await setMonitor(false);
    if (refresh) await Promise.all([listMics(), listOutputs()]);
    const requested = els.micSelect.value || null;
    const [name,rate] = await invoke("select_input_device",{deviceName:requested});
    activeMic = name;
    try { window.localStorage?.setItem("deepvoice.mic.v1", name); } catch {}
    const close_rms = micReference(name);
    if ((state.dspParams?.close_rms || 0) !== close_rms) {
      await editDsp(p=>invoke("update_dsp_params",{params:{...p,close_rms}}));
    }
    lastMeter = Date.now();
    els.inputStatus.textContent = "Mic ready";
    els.srBadge.textContent = (rate/1000) + " kHz · 24-bit";
    setStatus("");
  })();
  try {await reconnecting;}
  catch(err) {
    if (activeMic) els.micSelect.value=activeMic;
    if (!freshInput()) els.inputStatus.textContent="Mic offline";
    throw err;
  } finally {
    reconnecting=null;
    els.micSelect.disabled = els.retryMic.disabled = state.isRecording || testing;
  }
}

async function ensureInput() {
  if (reconnecting) await reconnecting;
  if (freshInput()) return;
  if (state.isRecording) throw Error("Input interrupted. Stop and reconnect the mic.");
  await connectMic();
}

function handleMeter(m) {
  lastMeter=Date.now();
  activeMic=m.device_name;
  const level = Number.isFinite(m.input_dbfs) ? m.input_dbfs : -100;
  if (level > -60) lastSignal=lastMeter;
  if (testing) testPeak=Math.max(testPeak,level);
  const hasSignal=lastMeter-lastSignal<600;
  const speech=hasSignal && m.voice_probability>0.58;
  els.liveDot.classList.add("online");
  els.inputStatus.textContent = level>=-0.1 ? "Clipping" : m.suppressed && hasSignal ? "Filtered" : speech ? "Voice detected" : hasSignal ? "Input active" : "Mic ready";
  els.inputLevel.textContent = "Mic " + (level < -96 ? "quiet" : Math.round(level)+" dB");
  els.outputLevel.textContent = "Output " + (m.peak_dbfs < -90 ? "quiet" : Math.round(m.peak_dbfs)+" dB");
  els.inputLevel.title = activeMic + " · Before processing";
  els.srBadge.textContent = (m.sample_rate/1000) + " kHz · 24-bit";
  els.peakPill.textContent = "Output " + m.peak_dbfs.toFixed(1)+" dB";
  els.grPill.textContent = "Compression " + m.gain_reduction_db.toFixed(1)+" dB";
  els.gatePill.textContent = state.dspParams?.bypass ? "Bypass" : state.dspParams?.ai_mix > 0 ? "AI on" : m.gate_open ? "Gate open" : "Gate closed";
  els.vuFill.style.width = Math.max(0,Math.min(100,(m.peak_dbfs+70)/70*100))+"%";
  drawWaveform(m.waveform,m.is_recording);
  if (testing && !changingTest && m.mic_test) {
    const [done,seconds]=m.mic_test;
    showTest(true,seconds);
    if (done && !slowTestNotice) {
      slowTestNotice=true;
      changeTest("listen");
    }
  }
  if (m.is_recording) {
    elapsed=m.elapsed_sec;
    if (state.isRecording) showLivePace();
    els.timerDisplay.textContent=formatDuration(elapsed);
  }
}

function showTest(active, seconds=0) {
  testing=active;
  els.recordBtn.disabled = active || changingTest || finishing;
  els.monitorBtn.disabled = active || changingTest;
  els.retryMic.disabled = els.micSelect.disabled = state.isRecording || active || changingTest || Boolean(reconnecting);
  els.testBtn.disabled = state.isRecording || changingTest || starting;
  els.endTest.classList.toggle("hidden",!active);
  els.testBtn.textContent = active ? "Stop & Listen" : "Test Mic";
  els.testStatus.textContent = active ? "Recording mic check · "+seconds.toFixed(1)+" s · Click Stop & Listen when ready" : "";
}

async function changeTest(action) {
  if (state.isRecording || starting || changingTest || !state.dspParams) return;
  changingTest=true;
  showTest(testing);
  els.testBtn.disabled = true;
  els.testBtn.textContent = action === "start" ? "Starting…" : action === "listen" ? "Stopping…" : "Ending…";
  try {
    if (action==="start") {
      closePreview();
      if (monitoring) await setMonitor(false);
      await ensureInput();
      testPeak=-100;
      slowTestNotice=false;
    }
    const result=await invoke("mic_test",{action});
    changingTest=false;
    showTest(action==="start");
    setStatus("");
    if (action==="listen") {
      if (!result) throw Error("No samples received. Reconnect the mic.");
      const [duration,reference] = result;
      await openChain({test:true,duration_sec:duration,reference,filename:"Mic test"});
    }
  } catch(err) {
    changingTest=false;
    showTest(testing);
    setStatus("Mic test · "+err);
  }
}
els.testBtn.addEventListener("click",()=>changeTest(testing?"listen":"start"));
els.endTest.addEventListener("click",()=>changeTest("end"));
els.retryMic.addEventListener("click",()=>connectMic(true).catch(e=>setStatus(String(e))));

let activeAudioPlayback = null;

async function startOutputPlayback(audioEl, buf, loopAudio, startSec = 0) {
  activeAudioPlayback = { audioEl, buf, loopAudio };
  audioEl.muted = true;
  try {
    await invoke("play_output_wav", {
      bytes: Array.from(new Uint8Array(buf)),
      deviceName: els.outSelect.value || null,
      loopAudio,
      startSec,
    });
  } catch (err) {
    audioEl.muted = false;
    setStatus("Output playback · " + err);
  }
}

function stopOutputPlayback(audioEl) {
  if (activeAudioPlayback?.audioEl === audioEl) activeAudioPlayback = null;
  audioEl.muted = false;
  invoke("stop_output_wav")?.catch(() => {});
}

for (const audioEl of [els.previewAudio, els.chainAudio]) {
  audioEl.addEventListener("pause", () => invoke("stop_output_wav")?.catch(() => {}));
  audioEl.addEventListener("ended", () => invoke("stop_output_wav")?.catch(() => {}));
  audioEl.addEventListener("play", () => {
    if (activeAudioPlayback?.audioEl === audioEl) {
      startOutputPlayback(audioEl, activeAudioPlayback.buf, activeAudioPlayback.loopAudio, audioEl.currentTime || 0);
    }
  });
  audioEl.addEventListener("seeked", () => {
    if (activeAudioPlayback?.audioEl === audioEl && !audioEl.paused) {
      startOutputPlayback(audioEl, activeAudioPlayback.buf, activeAudioPlayback.loopAudio, audioEl.currentTime || 0);
    }
  });
}

function closePreview() {
  previewRequest++;
  previewItem = null;
  els.previewAudio.onloadedmetadata = null;
  els.previewAudio.pause();
  stopOutputPlayback(els.previewAudio);
  els.previewAudio.removeAttribute("src");
  els.previewAudio.load();
  if (state.previewUrl) URL.revokeObjectURL(state.previewUrl);
  state.previewUrl = null;
  els.player.classList.add("hidden");
}

async function playPreview(item, raw = false, comparing = false, master = false) {
  if (state.isRecording || starting || testing || changingTest) return;
  const request = ++previewRequest;
  const audio = els.previewAudio;
  const path = master ? item.master.path : raw ? item.raw_backup_path : item.path;
  try {
    setStatus("Loading " + item.filename);
    const buf = await invoke("get_wav_preview", { path });
    if (request !== previewRequest) return;
    const position = comparing ? audio.currentTime : 0;
    const resume = !comparing || !audio.paused;
    audio.pause();
    stopOutputPlayback(audio);
    if (state.previewUrl) URL.revokeObjectURL(state.previewUrl);
    state.previewUrl = URL.createObjectURL(new Blob([buf], { type: "audio/wav" }));
    previewItem = item;
    previewRaw = raw;
    els.player.classList.remove("hidden");
    els.previewLabel.textContent = (master ? "Master" : raw ? "Raw" : "Processed") + " · " + item.filename;
    els.compareBtn.classList.toggle("hidden", master);
    els.compareBtn.disabled = !item.raw_backup_path;
    els.compareBtn.textContent = !item.raw_backup_path ? "No raw backup"
      : raw ? "Switch to processed" : "Switch to raw";
    audio.onloadedmetadata = async () => {
      if (request !== previewRequest) return;
      audio.currentTime = Math.min(position, audio.duration);
      setStatus(audio.duration + 0.5 < (master ? item.master.duration : item.duration_sec) ? "Preview shortened · Full take in folder" : "Preview ready");
      activeAudioPlayback = { audioEl: audio, buf, loopAudio: false };
      audio.muted = true;
      if (resume) {
        try { await audio.play(); }
        catch { if (request === previewRequest) setStatus("Press Play in the audio player"); }
      }
    };
    audio.src = state.previewUrl;
  } catch (err) {
    if (request === previewRequest) setStatus("Preview error · " + err);
  }
}

els.compareBtn.addEventListener("click", () => {
  if (previewItem?.raw_backup_path) playPreview(previewItem, !previewRaw, true);
});
els.closePlayer.addEventListener("click", closePreview);

function showMonitor(name) {
  monitoring = Boolean(name);
  els.monitorBtn.setAttribute("aria-pressed", String(Boolean(name)));
  els.monitorRoute.textContent = name ? "Listening · " + name : "";
}

async function setMonitor(enabled) {
  els.monitorBtn.disabled = true;
  els.micSelect.disabled = true;
  try {
    if (enabled) {closePreview(); await ensureInput();}
    const deviceName = els.outSelect.value || null;
    const name = await invoke("set_monitor", { enabled, deviceName });
    if (enabled) setStatus("");
    showMonitor(name);
  } catch (err) {
    setStatus("Monitor error · " + err);
  } finally {
    els.monitorBtn.disabled = testing || changingTest;
    els.micSelect.disabled = state.isRecording || testing || changingTest;
  }
}

els.monitorBtn.addEventListener("click", () => {
  setMonitor(els.monitorBtn.getAttribute("aria-pressed") !== "true");
});

function showVirtualMic(name) {
  els.virtualMicBtn.setAttribute("aria-pressed", String(Boolean(name)));
  els.virtualMicRoute.textContent = name ? "Virtual Mic · " + name : "";
}

async function setVirtualMic(enabled) {
  els.virtualMicBtn.disabled = true;
  try {
    if (enabled) await ensureInput();
    const name = await invoke("set_virtual_mic", { enabled });
    if (enabled) setStatus("");
    showVirtualMic(name);
  } catch (err) {
    showVirtualMic("");
    setStatus("Virtual Mic · " + err);
  } finally {
    els.virtualMicBtn.disabled = false;
  }
}

els.virtualMicBtn.addEventListener("click", () => {
  setVirtualMic(els.virtualMicBtn.getAttribute("aria-pressed") !== "true");
});

function drawWaveform(bars, isRec) {
  const w = els.waveCanvas.width;
  const h = els.waveCanvas.height;
  waveCtx.clearRect(0, 0, w, h);

  const count = bars.length || 44;
  const step = w / count;
  const barW = Math.max(4, step * 0.55);

  for (let i = 0; i < count; i++) {
    const val = bars[i] || 0;
    const bh = Math.max(4, val * (h - 10));
    const x = i * step + (step - barW) * 0.5;
    const y = (h - bh) * 0.5;
    waveCtx.fillStyle = isRec ? "#e63946" : "#2ec4b6";
    waveCtx.beginPath();
    waveCtx.roundRect(x, y, barW, bh, 3);
    waveCtx.fill();
  }
}

let elapsed = 0;
let nextPace = 8;
let paceBusy = false;
let takeSerial = 0;
let markers = [];
let finishing = false;
function updatePacingControls() {
  const off = els.channel.value === "off";
  els.channel.disabled = state.isRecording || starting;
  els.autoCut.disabled = els.autoPace.disabled = off || state.isRecording;
  els.restartBar.classList.toggle("hidden", off || !state.isRecording);
  els.undoMark.disabled = !markers.length;
  els.markCount.textContent = markers.length ? markers.length + " marked · Repeat the line now" : "Pause, press R, then repeat the line.";
}
function markRetake() {
  if (state.isRecording && !finishing && els.channel.value !== "off" && elapsed > 0 &&
      (!markers.length || elapsed - markers.at(-1) > 0.5)) {
    markers.push(elapsed);
    updatePacingControls();
  }
}
els.markRetake.addEventListener("click",markRetake);
els.undoMark.addEventListener("click",()=>{markers.pop(); updatePacingControls();});
async function showLivePace() {
  if (elapsed < nextPace || paceBusy || finishing || els.channel.value === "off") return;
  paceBusy = true;
  nextPace = elapsed + 6;
  const serial = takeSerial;
  try {
    const rate = await invoke("live_pace");
    const target = els.channel.value === "clarity" ? 150 : 130;
    if (serial === takeSerial && state.isRecording && !finishing)
      els.paceReadout.textContent = Math.round(rate) + " WPM · " + (rate > target + 10 ? "Slow down" : rate < target - 10 ? "Pick up" : "On pace");
  } catch { if (serial === takeSerial) els.paceReadout.textContent = "Pace unavailable"; }
  finally {paceBusy = false;}
}
els.channel.addEventListener("change",async () => {
  updatePacingControls();
  try {window.localStorage?.setItem("deepvoice.pace",els.channel.value);} catch {}
});

async function toggleRecording() {
  if (finishing || els.chainDialog.open) return;
  if (starting || changingTest || testing) return;
  if (state.isRecording) {
    try {
      finishing = true;
      els.recordBtn.disabled = true;
      els.recordBtnText.textContent = "Stopping…";
      els.recordBtn.classList.remove("recording");
      els.markRetake.disabled = els.undoMark.disabled = true;
      const options = els.channel.value === "off" ? null : {
        channel: els.channel.value, markers: [...markers], auto_cut: els.autoCut.checked, pace: els.autoPace.checked
      };
      setStatus(options ? "Saving studio take and preparing master…" : "Saving WAV…");
      const {take: res, warning} = await invoke("stop_recording", {options});
      state.isRecording = false;
      els.takeLabelInput.value = "";
      if (res.mode === "project_chunk") {
        const idx = state.projects.findIndex((p) => p.slug === res.project.slug);
        if (idx >= 0) state.projects[idx] = res.project;
        setStatus(`Saved ${res.chunk.filename} (${formatDuration(res.chunk.duration_sec)})`);
      } else {
        state.singles.unshift(res.record);
        setStatus(`Saved ${res.record.filename} (${formatDuration(res.record.duration_sec)})`);
      }
      if (warning) setStatus("Studio saved · Master unavailable · " + warning);
      els.paceReadout.textContent = "";
      els.timerDisplay.textContent = "00:00.0";
      renderAll();
    } catch (err) {
      state.isRecording = false;
      setStatus(`Stop error: ${err}`);
      renderAll();
    } finally {
      finishing = false;
      els.recordBtn.disabled = els.markRetake.disabled = false;
    }
    return;
  }

  let target;
  const label = els.takeLabelInput.value.trim() || null;

  if (state.mode === "projects") {
    const proj = activeProject();
    if (!proj) {
      setStatus("Create or select a project first.");
      els.newProjectBox.classList.remove("hidden");
      els.newProjectInput.focus();
      return;
    }
    target = { mode: "project_chunk", project_slug: proj.slug, label };
  } else {
    target = { mode: "single_voiceover", title: label };
  }

  try {
    starting = true;
    els.recordBtn.disabled = true;
    els.recordBtnText.textContent = "Starting…";
    elapsed = 0; markers = []; nextPace = 8; takeSerial++;
    closePreview();
    await dspQueue;
    await ensureInput();
    const filename = await invoke("start_recording", { target });
    state.isRecording = true;
    els.recordBtn.focus();
    setStatus("");
    renderAll();
  } catch (err) {
    setStatus(`Record error: ${err}`);
  } finally {
    starting = false;
    els.recordBtn.disabled = false;
    updatePacingControls();
    showTest(false);
    renderAll();
  }
}

// Serialize UI edits so an older IPC reply cannot undo a newer slider move.
let dspQueue = Promise.resolve();
let editId = 0;
function editDsp(send) {
  const id = ++editId;
  dspQueue = dspQueue.then(async () => {
    try {
      state.dspParams = await send(state.dspParams);
      rememberProfile(state.dspParams);
    } catch (err) {
      setStatus("Unable to update DSP · " + err);
    }
    if (id === editId) syncSlidersFromParams(state.dspParams);
  });
  return dspQueue;
}

function pushCustomDspParams() {
  if (!state.dspParams) return;
  const updated = {
    preset_id: "custom",
    input_gain_db: parseFloat(els.slGain.value),
    warmth_115hz_db: parseFloat(els.slWarmth.value),
    mud_cut_320hz_db: parseFloat(els.slMud.value),
    presence_3500hz_db: parseFloat(els.slPresence.value),
    voice_focus: Number(els.slFocus.value) / 100,
    earphone: Number(els.slEar.value) / 100,

    impact_reduction: Number(els.slImpact.value) / 100,
    de_esser: Number(els.slEss.value) / 100,
    noise_reduction: Number(els.slNoise.value) / 100,
    breath_suppression: Number(els.slBreath.value) / 100,
    gate_open_db: parseFloat(els.slGate.value),
    comp_threshold_db: parseFloat(els.slComp.value),
    sub_warmth_mix: parseFloat(els.slSub.value) / 100.0,
    smooth_voice: parseFloat(els.slSmooth.value) / 100.0,
  };
  return editDsp(p => invoke("update_dsp_params", { params: { ...p, ...updated } }));
}

function escapeHtml(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

async function init() {
  // Load workspace state
  const ws = await invoke("get_workspace_state");
  state.workspaceRoot = ws.workspace_root;
  state.projects = ws.projects;
  state.singles = ws.singles;
  state.dspParams = ws.dsp_params;
  state.saveRawBackup = ws.save_raw_backup;
  state.isRecording = ws.is_recording;
  try {
    await Promise.all([listMics(), listOutputs()]);
    const savedMic = window.localStorage?.getItem("deepvoice.mic.v1");
    if (savedMic && Array.from(els.micSelect.options || []).some(o=>o.value===savedMic) && els.micSelect.value !== savedMic) {
      els.micSelect.value = savedMic;
      await connectMic();
    }
    const savedOut = window.localStorage?.getItem("deepvoice.out.v1");
    if (savedOut && Array.from(els.outSelect.options || []).some(o=>o.value===savedOut)) {
      els.outSelect.value = savedOut;
    }
  } catch (err) {setStatus(String(err));}
  if (state.projects.length) state.activeProjectSlug=state.projects[0].slug;
  else state.mode="single";
  if (!state.isRecording && state.dspParams) {
    let last = "clean_studio";
    let ai = 0.65;
    let pace;
    try {
      const storage = window.localStorage;
      const custom = storage?.getItem(customKey);
      const saved = JSON.parse(custom || storage?.getItem("deepvoice.myVoice.v1") || "null");
      if (saved?.preset_id === "custom" || saved?.preset_id === "my_voice") {
        customProfile = {voice_focus:0.78,...saved,preset_id:"custom",bypass:false};
        if (!custom) {
          // Preserve legacy tone and upgrade the cleanup controls once.
          Object.assign(customProfile,{earphone:1,ai_mix:0.97,noise_reduction:0.90,
            breath_suppression:0.90,impact_reduction:0.85,gate_enabled:true});
        }
        els.customOption.disabled=false;
      }
      last = storage?.getItem("deepvoice.profile") || storage?.getItem("deepvoice.channel") || last;
      if (last==="blueprint") last="deep_voice";
      if (last==="decode" || last==="clarity") last="clarity_low";
      const level = storage?.getItem("deepvoice.ai");
      if (["0","0.45","0.65","0.85","1"].includes(level)) ai = Number(level);

      if ((last==="custom" && !customProfile) ||
          (els.presetSelect.options && !Array.from(els.presetSelect.options).some(o=>o.value===last))) last="clean_studio";
      pace = storage?.getItem("deepvoice.pace");
    } catch {setStatus("Using default profile");}
    await chooseProfile(last,ai);
    if (["clarity","deep_voice","off"].includes(pace)) {
      els.channel.value=pace;
      try {window.localStorage?.setItem("deepvoice.pace",pace);} catch {}
    }
  }
  await listen("meter-update", event=>handleMeter(event.payload));
  await listen("monitor-error", async event=>{
    await setMonitor(false);
    setStatus("Monitor stopped · "+event.payload);
  });
  await listen("virtual-mic-error", async event=>{
    await setVirtualMic(false);
    setStatus("Virtual Mic stopped · "+event.payload);
  });
  await listen("workspace-updated", async ()=>{
    const ws = await invoke("get_workspace_state");
    state.projects = ws.projects;
    state.singles = ws.singles;
    renderAll();
  });
  await setMonitor(false);
  if (!state.isRecording) await invoke("mic_test",{action:"end"});
  renderAll();
  if (window.setInterval) window.setInterval(()=>{
    if (Date.now()-lastMeter>1900) {
      els.inputStatus.textContent = reconnecting ? "Connecting…" : "Mic offline";
      els.inputLevel.textContent="Mic —";
      els.outputLevel.textContent="Output —";
      els.liveDot.classList.remove("online");
      els.vuFill.style.width="0%";
      drawWaveform([],false);
      if (testing && !changingTest) {
        changeTest("end").then(()=>setStatus("Input stopped. Reconnect with ↻."));
      }
    }
  },1000);
}

// Event Wiring
els.tabProjects.addEventListener("click", () => {
  if (state.isRecording) return;
  state.mode = "projects";
  renderAll();
});

els.tabSingle.addEventListener("click", () => {
  if (state.isRecording) return;
  state.mode = "single";
  renderAll();
});

els.newProjectToggle.addEventListener("click", () => {
  els.newProjectBox.classList.toggle("hidden");
  if (!els.newProjectBox.classList.contains("hidden")) {
    els.newProjectInput.focus();
  }
});

els.pickProjectFolderBtn.addEventListener("click", async () => {
  try {
    const folder = await invoke("pick_folder");
    if (folder) {
      els.newProjectFolder.value = folder;
      els.clearProjectFolderBtn.classList.remove("hidden");
    }
  } catch (err) {
    setStatus(`Folder picker failed: ${err}`);
  }
});

els.clearProjectFolderBtn.addEventListener("click", () => {
  els.newProjectFolder.value = "";
  els.clearProjectFolderBtn.classList.add("hidden");
});

async function handleCreateProject() {
  const name = els.newProjectInput.value.trim();
  if (!name) return;
  const folder = els.newProjectFolder.value.trim() || null;
  try {
    const proj = await invoke("create_project", { name, folder });
    state.projects.unshift(proj);
    state.activeProjectSlug = proj.slug;
    els.newProjectInput.value = "";
    els.newProjectFolder.value = "";
    els.clearProjectFolderBtn.classList.add("hidden");
    els.newProjectBox.classList.add("hidden");
    setStatus(`Created project: ${proj.name}`);
    renderAll();
  } catch (err) {
    setStatus(`Create project failed: ${err}`);
  }
}

els.createProjectBtn.addEventListener("click", handleCreateProject);
els.newProjectInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") handleCreateProject();
});

els.shareOpenBtn.addEventListener("click", async () => {
  clearInterval(shareRefreshTimer);
  els.shareMessage.textContent = "";
  els.shareQr.textContent = "Creating secure phone link…";
  els.shareDialog.showModal();
  try {
    await invoke("start_local_share");
    await refreshShareStatus();
    els.shareMessage.textContent = "HTTPS link ready · scan with your phone camera";
  } catch (error) {
    els.shareMessage.textContent = `Could not create QR · ${error}`;
  }
  shareRefreshTimer = setInterval(() => refreshShareStatus().catch(() => {}), 2500);
});
els.shareClose.addEventListener("click", () => els.shareDialog.close());
els.shareStartBtn.addEventListener("click", async () => {
  els.shareStartBtn.disabled = true;
  els.shareMessage.textContent = "Creating secure phone link…";
  try { await invoke("start_local_share"); await refreshShareStatus(); els.shareMessage.textContent = "HTTPS link ready · scan with your phone camera"; }
  catch (error) { els.shareMessage.textContent = `Could not start sharing · ${error}`; }
  finally { els.shareStartBtn.disabled = false; }
});
els.shareRefreshBtn.addEventListener("click", async () => {
  try { await invoke("start_local_share"); await refreshShareStatus(); els.shareMessage.textContent = "New pairing code ready"; }
  catch (error) { els.shareMessage.textContent = String(error); }
});
els.shareStopBtn.addEventListener("click", async () => {
  try { await invoke("stop_local_share"); await refreshShareStatus(); els.shareMessage.textContent = "Phone sharing stopped"; }
  catch (error) { els.shareMessage.textContent = String(error); }
});
let shareRefreshTimer;
els.shareDialog.addEventListener("close", () => clearInterval(shareRefreshTimer));
els.shareDialog.addEventListener("close", () => { shareRefreshTimer = null; });
els.micSelect.addEventListener("change",()=>connectMic().catch(e=>setStatus("Input · "+e)));
els.outSelect.addEventListener("change",()=>{
  try { window.localStorage?.setItem("deepvoice.out.v1", els.outSelect.value); } catch {}
  if (monitoring) setMonitor(true);
  if (activeAudioPlayback && !activeAudioPlayback.audioEl.paused) {
    startOutputPlayback(
      activeAudioPlayback.audioEl,
      activeAudioPlayback.buf,
      activeAudioPlayback.loopAudio,
      activeAudioPlayback.audioEl.currentTime || 0,
    );
  }
});

els.presetSelect.addEventListener("change", () => chooseProfile(els.presetSelect.value));
els.slAi.addEventListener("change", () => {
  const ai_mix = Number(els.slAi.value)/100;
  return editDsp(p=>invoke("update_dsp_params",{params:{...p,ai_mix}}));
});
async function chooseProfile(presetId, initialAi) {
  if (presetId === "custom" && !customProfile) return;
  await editDsp(async p => {
    const base = presetId==="custom" ? customProfile : await invoke("preview_profile",{presetId});
    return invoke("update_dsp_params",{params:{...base,close_rms:micReference(),ai_mix:initialAi ?? p.ai_mix}});
  });
  if (state.dspParams?.preset_id === presetId) {
    // A regular Studio preview is the take rendered at record time. When a
    // user changes the main profile while a take is open, re-render that take
    // through the in-memory chain so the selection is immediately audible.
    if (previewItem && !state.isRecording && !testing && !changingTest) {
      await openChain(previewItem);
    } else {
      setStatus("Profile applied · live monitor and next take");
    }
  }
}

els.bypassBtn.addEventListener("click", () => {
  if (!state.dspParams) return;
  return editDsp(p => invoke("update_dsp_params", { params: { ...p, bypass: !p.bypass } }));
});

els.tuneToggleBtn.addEventListener("click", () => {
  const closed = els.tuneDrawer.classList.toggle("hidden");
  els.tuneToggleBtn.setAttribute("aria-expanded",String(!closed));
  els.tuneToggleBtn.textContent=closed?"Tune ▾":"Tune ▴";
});

for (const sl of [els.slGain, els.slWarmth, els.slMud, els.slPresence, els.slFocus, els.slEar, els.slImpact, els.slEss, els.slNoise, els.slBreath, els.slGate, els.slComp, els.slSub]) {
  sl.addEventListener("input", pushCustomDspParams);
}

els.rawBackupToggle.addEventListener("change", async () => {
  state.saveRawBackup = els.rawBackupToggle.checked;
  await invoke("set_save_raw_backup", { enabled: state.saveRawBackup });
});

els.pickWorkspaceBtn.addEventListener("click", async () => {
  try {
    const folder = await invoke("pick_folder");
    if (folder) {
      els.workspaceRootInput.value = folder;
    }
  } catch (err) {
    setStatus(`Folder picker failed: ${err}`);
  }
});

els.saveRootBtn.addEventListener("click", async () => {
  const root = els.workspaceRootInput.value.trim();
  if (!root) return;
  try {
    const ws = await invoke("set_workspace_root", { root });
    closePreview();
    state.workspaceRoot = ws.workspace_root;
    state.projects = ws.projects;
    state.singles = ws.singles;
    state.activeProjectSlug = state.projects[0]?.slug || null;
    setStatus(`Workspace set -> ${state.workspaceRoot}`);
    renderAll();
  } catch (err) {
    setStatus(`Workspace error: ${err}`);
  }
});

els.openRootBtn.addEventListener("click", () => {
  invoke("open_in_folder", { path: state.workspaceRoot });
});

els.openProjectFolderBtn.addEventListener("click", () => {
  if (state.mode === "projects") {
    const proj = activeProject();
    if (proj) invoke("open_in_folder", { path: proj.folder_path });
  } else {
    invoke("open_in_folder", { path: `${state.workspaceRoot}/SingleVoiceovers` });
  }
});

els.recordBtn.addEventListener("click", toggleRecording);

// Studio Keyboard Shortcuts
window.addEventListener("keydown", (e) => {
  if (els.chainDialog.open || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return;
  const tag = document.activeElement?.tagName;
  if (state.isRecording && e.code === "KeyR" && tag !== "INPUT" && tag !== "TEXTAREA") {
    e.preventDefault(); markRetake(); return;
  }
  if (tag === "AUDIO" || tag === "BUTTON" || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (e.code === "Space") {
    e.preventDefault();
    toggleRecording();
  } else if (e.key.toLowerCase() === "b") {
    els.bypassBtn.click();
  }
});

// This dialog owns its own parameters and Blob. It never sends an edit to
// the live mic unless the user explicitly chooses Use for recording.
let audition = null;
let chainGeneration = 0;
let chainTimer;
const chainFields = [
  ["slGain","input_gain_db"],["slWarmth","warmth_115hz_db"],["slMud","mud_cut_320hz_db"],
  ["slPresence","presence_3500hz_db"],["slGate","gate_open_db"],["slComp","comp_threshold_db"],
  ["slSub","sub_warmth_mix",100],["slSmooth","smooth_voice",100],["slFocus","voice_focus",100],["slEar","earphone",100],
  ["slImpact","impact_reduction",100],["slEss","de_esser",100],
  ["slNoise","noise_reduction",100],["slBreath","breath_suppression",100]
];
function paintChain() {
  const current = audition;
  els.chainControls.replaceChildren();
  els.chainAi.value = String(Math.round(current.params.ai_mix*100));
  els.chainAi.disabled = !!current.params.bypass;
  els.chainBypass.checked = current.params.bypass;
  for (const [key,field,scale=1] of chainFields) {
    const label = els[key].closest("label").cloneNode(true);
    const slider = label.querySelector("input");
    const value = label.querySelector("b");
    value.removeAttribute("id");
    slider.removeAttribute("id");
    slider.disabled = (key==="slNoise" || key==="slGate") && current.params.ai_mix>0;
    slider.value = current.params[field]*scale;
    const paint = () => { value.textContent = slider.value + (scale===100 ? "%" : " dB"); };
    paint();
    slider.addEventListener("input", () => {
      current.params[field] = Number(slider.value)/scale;
      current.params.preset_id = "custom";
      current.draft = {...current.params};
      els.chainProfile.querySelector('option[value="custom"]').disabled=false;
      els.chainProfile.value="custom";
      paint();
      scheduleChain();
    });
    els.chainControls.appendChild(label);
  }
}
async function openChain(item) {
  if (state.isRecording || starting || testing || changingTest || !state.dspParams) return;
  const start = !item.test && previewItem?.path===item.path ? Math.floor(els.previewAudio.currentTime) : 0;
  closePreview();
  if (monitoring) await setMonitor(false);
  if (state.isRecording || starting) return;
  audition = { test:!!item.test, path:item.raw_backup_path || item.path, params:{...state.dspParams}, url:null, pace:els.channel.value };
  audition.reference = item.reference || micReference();
  audition.mic = activeMic;
  audition.params.close_rms = audition.reference;
  els.chainHeading.textContent = item.test ? "Mic test" : "Voice preview";
  els.previewTuning.open=false;
  els.chainExport.hidden=els.chainOffset.hidden=!!item.test;
  els.chainSource.textContent = item.filename + (item.raw_backup_path ? " · Original mic audio" : " · No raw backup. Effects are added to studio audio.");
  if(item.test) els.chainSource.textContent = testPeak < -65
    ? "Very low input. Check your microphone or try Bypass."
    : item.reference ? "Voice level measured · Use profile to save calibration" : "Speak normally for 3–5 seconds to calibrate Voice Focus.";
  els.chainProfile.innerHTML = els.presetSelect.innerHTML;
  els.chainProfile.querySelector("[id]")?.removeAttribute("id");
  els.chainProfile.value = audition.params.preset_id;
  els.chainStart.max = Math.max(0,Math.ceil(item.duration_sec)-1);
  els.chainStart.value = Math.min(start, Number(els.chainStart.max));
  els.exportFolder.classList.add("hidden");
  paintChain();
  els.chainDialog.showModal();
  scheduleChain(true);
}
function scheduleChain(reset=false) {
  clearTimeout(chainTimer);
  const generation = ++chainGeneration;
  const current = audition;
  els.chainMessage.textContent = "Preparing in-memory preview…";
  els.chainExport.disabled = els.chainUse.disabled = true;
  chainTimer = setTimeout(async () => {
    try {
      const start = Math.min(Number(els.chainStart.max), Math.max(0,Number(els.chainStart.value)));
      const data = current.test ? await invoke("preview_test",{params:current.params})
        : await invoke("preview_chain",{path:current.path,params:current.params,start});
      if (generation !== chainGeneration || current !== audition) return;
      const audio = els.chainAudio;
      const position = reset ? 0 : audio.currentTime;
      const resume = reset || !audio.paused;
      audio.pause();
      stopOutputPlayback(audio);
      if (current.url) URL.revokeObjectURL(current.url);
      current.url = URL.createObjectURL(new Blob([data],{type:"audio/wav"}));
      audio.onloadedmetadata = async () => {
        if (generation !== chainGeneration) return;
        audio.currentTime = Math.min(audio.duration,position);
        els.chainMessage.textContent = current.test ? "Loop preview" : "30 s preview · Original unchanged";
        activeAudioPlayback = { audioEl: audio, buf: data, loopAudio: true };
        audio.muted = true;
        if (resume) {
          try {await audio.play();}
          catch { if (generation===chainGeneration) els.chainMessage.textContent = "Press Play to listen"; }
        }
      };
      audio.src = current.url;
      els.chainExport.disabled = els.chainUse.disabled = false;
    } catch (err) {
      if (generation === chainGeneration) els.chainMessage.textContent = "Preview failed · " + err;
    }
  },reset ? 0 : 180);
}
els.chainProfile.addEventListener("change",async () => {
  const presetId = els.chainProfile.value;
  const generation = ++chainGeneration;
  const current = audition;
  clearTimeout(chainTimer);
  els.chainExport.disabled = els.chainUse.disabled = true;
  try {
    const params = presetId==="custom" ? (current.draft || customProfile) : await invoke("preview_profile",{presetId});
    if (generation !== chainGeneration) return;
    current.params = {...params,close_rms:current.reference,ai_mix:current.params.ai_mix};
    paintChain();
    scheduleChain();
  } catch(err) { if(generation===chainGeneration) els.chainMessage.textContent = String(err); }
});
els.chainStart.addEventListener("change",()=>scheduleChain(true));
els.chainAi.addEventListener("change",()=>{
  audition.params.ai_mix = Number(els.chainAi.value)/100;
  paintChain();
  scheduleChain();
});
els.chainBypass.addEventListener("change",()=>{
  audition.params.bypass = els.chainBypass.checked;
  els.chainAi.disabled = audition.params.bypass;
  scheduleChain();
});
els.chainClose.addEventListener("click",()=>els.chainDialog.close());
els.chainDialog.addEventListener("close",()=>{
  chainGeneration++;
  clearTimeout(chainTimer);
  els.chainAudio.pause();
  stopOutputPlayback(els.chainAudio);
  els.chainAudio.onloadedmetadata = null;
  els.chainAudio.removeAttribute("src");
  els.chainAudio.load();
  if (audition?.url) URL.revokeObjectURL(audition.url);
  if (audition?.test) invoke("mic_test",{action:"end"}).catch(e=>setStatus(String(e)));
  audition = null;
});
els.chainUse.addEventListener("click",async ()=>{
  const params = {...audition.params, bypass:false};
  const clip = audition;
  await editDsp(()=>invoke("update_dsp_params",{params}));
  if (clip.test && clip.reference && clip.mic) {
    try {window.localStorage?.setItem(referenceKey(clip.mic),String(clip.reference));}
    catch {setStatus("Mic level saved for this session only");}
  }
  updatePacingControls();
  els.chainDialog.close();
});
els.chainExport.addEventListener("click", async ()=>{
  const current = audition;
  els.chainExport.disabled = true;
  els.chainMessage.textContent = "Exporting full recording…";
  try {
    const path = await invoke("export_chain",{path:current.path,params:current.params});
    if (current !== audition) return;
    els.chainMessage.textContent = "Exported to " + path;
    els.exportFolder.classList.remove("hidden");
    els.exportFolder.onclick = ()=>invoke("open_in_folder",{path});
  } catch(err) {if (current===audition) els.chainMessage.textContent = "Export failed · " + err;}
  finally {if (current===audition) els.chainExport.disabled = false;}
});

init().catch((err) => setStatus(`Initialization error: ${err}`));
