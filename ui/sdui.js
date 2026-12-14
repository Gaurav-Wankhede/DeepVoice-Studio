// Thin SDUI Schema Interpreter: zero hardcoded profiles, slider bounds, or DSP logic in JS.
window.DeepVoiceSDUI = (() => {
  let schema = null;
  const sliderRefs = new Map();

  function formatValue(spec, rawVal) {
    const scaled = (Number(rawVal) || 0) * spec.scale;
    const dec = spec.step < 1 ? 1 : 0;
    const numStr = scaled.toFixed(dec);
    const sign = spec.unit === " dB" && scaled > 0 ? "+" : "";
    return `${sign}${numStr}${spec.unit}`;
  }

  function buildSliderNode(node, onInput) {
    const p = node.props;
    const label = document.createElement("label");
    label.className = "slider-item";
    const titleSpan = document.createElement("span");
    if (p.tooltip) titleSpan.title = p.tooltip;
    titleSpan.textContent = p.label + " ";
    const valB = document.createElement("b");
    titleSpan.appendChild(valB);

    const input = document.createElement("input");
    input.type = "range";
    input.min = String(p.min);
    input.max = String(p.max);
    input.step = String(p.step);
    input.dataset.sduiField = p.field;
    input.addEventListener("input", () => {
      const normalized = Number(input.value) / p.scale;
      valB.textContent = formatValue(p, normalized);
      onInput(p.field, normalized, node.action);
    });

    label.append(titleSpan, input);
    return { label, input, valB, spec: p };
  }

  let invokeFn = null;
  let eqSvgEl = null;

  async function init(invoke, { presetSelect, aiSelect, smartVolSelect, eqSvg, tuneGrid, onFieldChange }) {
    invokeFn = invoke;
    eqSvgEl = eqSvg || null;
    schema = await invoke("get_studio_schema");

    if (presetSelect) {
      presetSelect.innerHTML = "";
      for (const prof of schema.profiles) {
        const opt = document.createElement("option");
        opt.value = prof.id;
        opt.textContent = prof.label;
        if (prof.selected) opt.selected = true;
        if (prof.disabled) {
          opt.disabled = true;
          opt.id = "customOption";
        }
        presetSelect.appendChild(opt);
      }
    }

    if (aiSelect) {
      aiSelect.innerHTML = "";
      for (const lvl of schema.ai_levels) {
        const opt = document.createElement("option");
        opt.value = String(lvl.value);
        opt.textContent = lvl.label;
        if (lvl.selected) opt.selected = true;
        aiSelect.appendChild(opt);
      }
    }

    if (smartVolSelect && schema.smart_volume_modes) {
      smartVolSelect.innerHTML = "";
      for (const mode of schema.smart_volume_modes) {
        const opt = document.createElement("option");
        opt.value = mode.id;
        opt.textContent = mode.label;
        if (mode.selected) opt.selected = true;
        smartVolSelect.appendChild(opt);
      }
    }

    if (tuneGrid && schema.root?.children) {
      tuneGrid.innerHTML = "";
      sliderRefs.clear();
      for (const node of schema.root.children) {
        if (node.widget_type !== "Slider") continue;
        const built = buildSliderNode(node, onFieldChange);
        sliderRefs.set(built.spec.field, built);
        tuneGrid.appendChild(built.label);
      }
    }

    return schema;
  }

  async function renderEqCurve(params, targetSvg = eqSvgEl) {
    if (!invokeFn || !targetSvg || !params) return;
    try {
      const pts = await invokeFn("get_eq_curve", { params });
      if (!pts?.length) return;
      const w = 600;
      const h = 110;
      const pad = 10;
      const toY = (db) => {
        const norm = Math.max(-18, Math.min(18, db));
        return h * 0.5 - (norm / 18) * (h * 0.5 - pad);
      };
      const pathD = pts
        .map((pt, i) => {
          const x = (i / (pts.length - 1)) * w;
          const y = toY(pt.gain_db);
          return `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`;
        })
        .join(" ");
      targetSvg.innerHTML = `
        <line x1="0" y1="${h / 2}" x2="${w}" y2="${h / 2}" stroke="#2f3745" stroke-width="1" stroke-dasharray="4 4"/>
        <path d="${pathD}" fill="none" stroke="#8cf2d4" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
      `;
    } catch {
      /* ignore transient IPC errors during shutdown */
    }
  }

  function paintParams(params) {
    if (!params) return;
    for (const [field, ref] of sliderRefs.entries()) {
      if (!(field in params)) continue;
      const raw = Number(params[field]) || 0;
      ref.input.value = String(raw * ref.spec.scale);
      ref.valB.textContent = formatValue(ref.spec, raw);
      const aiActive = Number(params.ai_mix) > 0;
      ref.input.disabled =
        !!params.bypass || ((field === "noise_reduction" || field === "gate_open_db") && aiActive);
    }
    renderEqCurve(params);
  }

  function renderChainControls(container, params, onFieldChange) {
    if (!schema || !container) return;
    container.innerHTML = "";
    for (const node of schema.root.children) {
      if (node.widget_type !== "Slider") continue;
      const built = buildSliderNode(node, (field, val) => onFieldChange(field, val, built));
      const raw = Number(params[built.spec.field]) || 0;
      built.input.value = String(raw * built.spec.scale);
      built.valB.textContent = formatValue(built.spec, raw);
      const aiActive = Number(params.ai_mix) > 0;
      built.input.disabled =
        !!params.bypass ||
        ((built.spec.field === "noise_reduction" || built.spec.field === "gate_open_db") && aiActive);
      container.appendChild(built.label);
    }
  }

  return { init, paintParams, renderChainControls, getSchema: () => schema };
})();
