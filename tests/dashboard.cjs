// Run with node --test tests/dashboard.cjs. Stub the native bridge and media device.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

test("dashboard preview, monitor and live DSP edits", async () => {
  const read = file => fs.readFileSync(path.join(__dirname, "../ui", file), "utf8");
  const nodes = {};
  for (const [, id] of read("index.html").matchAll(/id="([^"]+)"/g)) {
    assert.ok(!nodes[id], id);
    nodes[id] = {
      classList: { toggle() {}, add() {}, remove() {} },
      replaceChildren() {}, appendChild() {}, querySelector() {return null;},
      closest() {return {cloneNode(){return {querySelector(){
        return {removeAttribute(){},addEventListener(){}};
      }}}}},
      showModal(){this.open=true;},
      addEventListener(event, fn) { this[event] = fn; },
      setAttribute(key, value) { this[key] = value; },
      getAttribute(key) { return this[key]; },
      getContext() {}, removeAttribute() {}, load() {},
      pause() { this.paused = true; },
      async play() { this.paused = false; },
    };
  }
  const params = {preset_id:"clarity",input_gain_db:2,warmth_115hz_db:3,
    mud_cut_320hz_db:-3.5,presence_3500hz_db:3.2,gate_open_db:-42,comp_threshold_db:-18,
    sub_warmth_mix:0.05,smooth_voice:0,voice_focus:0.45,earphone:0.65,ai_mix:0.65,noise_reduction:0.55,breath_suppression:0.55,
    de_esser:0.32,impact_reduction:0.70};
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push([cmd, args]);
    switch (cmd) {
      case "get_workspace_state": return { projects: [], singles: [], is_recording: false, dsp_params:params };
      case "preview_profile":
      case "apply_preset": return {...params,preset_id:args.presetId};
      case "preview_test":return new ArrayBuffer(8);
      case "preview_chain":return new ArrayBuffer(8);
      case "get_input_devices": return [{name:"USB Mic",is_default:true}];
      case "get_output_devices": return [{name:"External Headphones",is_default:true},{name:"Studio Monitors",is_default:false}];
      case "get_wav_preview": return new ArrayBuffer(8);
      case "mic_test": return args.action==="listen" ? [3.5,0.02] : null;
      case "select_input_device": return ["Mic",44100];
      case "set_monitor": return args.enabled ? "Headphones" : "";
      case "set_virtual_mic": return args.enabled ? "BlackHole 2ch" : "";
      case "play_output_wav": return null;
      case "stop_output_wav": return null;
      case "update_dsp_params": return args.params;
      default: throw Error(cmd);
    }
  };
  const saved = new Map();
  const context = vm.createContext({
    Blob, URL, setTimeout, clearTimeout, document: { getElementById: id => nodes[id] },
    window: { localStorage: {setItem: (k,v) => saved.set(k,v), getItem: k => saved.get(k)}, addEventListener() {}, __TAURI__: { core: { invoke }, event: { listen() {} } } }
  });
  vm.runInContext(read("app.js"), context);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(nodes.monitorBtn["aria-pressed"], "false");
  assert.equal(nodes.testBtn.disabled,false);
  await context.setMonitor(true);
  assert.equal(calls.at(-1)[1].deviceName, "External Headphones");
  assert.equal(nodes.monitorRoute.textContent, "Listening · Headphones");
  await context.setVirtualMic(true);
  assert.equal(nodes.virtualMicBtn["aria-pressed"], "true");
  assert.equal(nodes.virtualMicRoute.textContent, "Virtual Mic · BlackHole 2ch");
  assert.equal(calls.some(([cmd]) => cmd === "play_output_wav"), false);
  await nodes.testBtn.click();
  assert.equal(calls.at(-1)[1].action, "start");
  assert.equal(nodes.recordBtn.disabled, true);
  await context.toggleRecording();
  assert.equal(calls.at(-1)[0], "mic_test");
  await nodes.testBtn.click();
  assert.equal(calls.at(-1)[1].action, "listen");
  assert.equal(nodes.monitorBtn["aria-pressed"],"false");
  assert.equal(nodes.chainDialog.open,true);
  assert.equal(nodes.chainExport.hidden,true);
  await new Promise(resolve=>setTimeout(resolve,10));
  assert.equal(calls.at(-1)[0],"preview_test");
  nodes.chainDialog.open=false;
  assert.equal(calls.at(-1)[1].params.close_rms,0.02);
  assert.equal(saved.has("deepvoice.focus.v1.Mic"),false);
  await nodes.chainUse.click();
  assert.equal(saved.get("deepvoice.focus.v1.Mic"),"0.02");
  assert.equal(calls.at(-1)[1].action, "end");
  assert.equal(nodes.recordBtn.disabled, false);
  await nodes.testBtn.click();
  assert.equal(calls.at(-1)[1].action,"start");
  assert.equal(nodes.monitorBtn["aria-pressed"],"false");
  await nodes.endTest.click();
  assert.equal(nodes.slAi.value,65);
  assert.equal(nodes.slGate.disabled,true);
  assert.equal(nodes.slNoise.disabled,true);
  nodes.slAi.value="100";
  await nodes.slAi.change();
  assert.equal(nodes.presetSelect.value,"clean_studio");
  nodes.channel.value="clarity";
  await context.chooseProfile("deep_voice");
  assert.equal(nodes.slAi.value,100);
  assert.equal(nodes.channel.value,"clarity");
  assert.equal(calls.at(-1)[1].params.close_rms,0.02);
  nodes.channel.value="clarity";
  await nodes.channel.change();
  assert.equal(nodes.presetSelect.value,"deep_voice");
  const audio = nodes.previewAudio;
  audio.duration = 20;
  const item = { filename: "take.wav", path: "processed", raw_backup_path: "raw", duration_sec: 20 };
  await context.playPreview(item);
  await audio.onloadedmetadata();
  assert.equal(audio.paused, false);
  await context.chooseProfile("broadcast_high");
  await new Promise(resolve=>setTimeout(resolve,10));
  assert.equal(nodes.chainDialog.open,true);
  assert.ok(calls.some(([cmd])=>cmd==="preview_chain"), "profile changes must reprocess the open take");
  nodes.chainDialog.open=false;
  nodes.chainClose.click();
  await context.playPreview(item);
  await audio.onloadedmetadata();
  audio.currentTime = 7;
  nodes.compareBtn.click();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.at(-1)[1].path, "raw");
  await audio.onloadedmetadata();
  assert.equal(audio.currentTime, 7);
  assert.equal(audio.paused, false);
  audio.pause();
  await context.playPreview(item, false, true);
  await audio.onloadedmetadata();
  assert.equal(audio.paused, true);
  assert.equal(audio.currentTime, 7);
  await context.playPreview({ ...item, raw_backup_path: null });
  assert.equal(nodes.compareBtn.disabled, true);
  context.closePreview();
  vm.runInContext("state.isRecording = true;", context);
  const count = calls.length;
  await context.playPreview(item);
  assert.equal(calls.length, count);
  for (const node of Object.values(nodes)) node.value = "0";
  nodes.slAi.value = "0";
  await nodes.slAi.change();
  assert.equal(nodes.slGate.disabled,false);
  nodes.slFocus.value = "83";
  nodes.slNoise.value = "50";
  nodes.slNoise.input();
  nodes.slNoise.value = "88";
  await nodes.slNoise.input();
  assert.equal(calls.at(-1)[1].params.noise_reduction, 0.88);
  assert.equal(nodes.valNoise.textContent, "88%");
  assert.equal(nodes.customOption.disabled,false);
  assert.equal(JSON.parse(saved.get("deepvoice.custom.v1")).ai_mix, 0);
  assert.equal(nodes.presetSelect.value, "custom");
  nodes.slAi.value="85";
  await nodes.slAi.change();
  await context.chooseProfile("clarity_high");
  assert.equal(nodes.slAi.value,85);
  await context.chooseProfile("custom");
  assert.equal(nodes.slAi.value,85);
  await context.init();
  assert.equal(nodes.slAi.value, 85);
  assert.equal(nodes.valFocus.textContent, "83%");

  // Verify every Tune parameter propagates to update_dsp_params
  nodes.slGain.value = "3.5";
  nodes.slWarmth.value = "2.5";
  nodes.slMud.value = "-4";
  nodes.slPresence.value = "3";
  nodes.slFocus.value = "72";
  nodes.slEar.value = "91";
  nodes.slImpact.value = "76";
  nodes.slEss.value = "42";
  nodes.slBreath.value = "64";
  nodes.slGate.value = "-48";
  nodes.slComp.value = "-16";
  nodes.slSub.value = "12";
  nodes.slSmooth.value = "35";
  await nodes.slGain.input();
  const propagated = calls.at(-1)[1].params;
  assert.equal(propagated.preset_id, "custom");
  assert.equal(propagated.input_gain_db, 3.5);
  assert.equal(propagated.warmth_115hz_db, 2.5);
  assert.equal(propagated.mud_cut_320hz_db, -4);
  assert.equal(propagated.presence_3500hz_db, 3);
  assert.equal(propagated.voice_focus, 0.72);
  assert.equal(propagated.earphone, 0.91);
  assert.equal(propagated.impact_reduction, 0.76);
  assert.equal(propagated.de_esser, 0.42);
  assert.equal(propagated.breath_suppression, 0.64);
  assert.equal(propagated.gate_open_db, -48);
  assert.equal(propagated.comp_threshold_db, -16);
  assert.equal(propagated.sub_warmth_mix, 0.12);
  assert.equal(propagated.smooth_voice, 0.35);
});
