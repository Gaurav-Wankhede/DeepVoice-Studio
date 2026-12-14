use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

use crate::dsp::chain::{DspParams, PresetId, SmartVolumeMode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioSchema {
    pub version: &'static str,
    pub screen_id: &'static str,
    pub default_params: DspParams,
    pub profiles: Vec<ProfileSpec>,
    pub ai_levels: Vec<AiLevelSpec>,
    pub smart_volume_modes: Vec<SmartVolumeSpec>,
    pub sliders: Vec<SliderSpec>,
    pub root: WidgetNode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartVolumeSpec {
    pub id: SmartVolumeMode,
    pub label: &'static str,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSpec {
    pub id: PresetId,
    pub label: &'static str,
    pub selected: bool,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiLevelSpec {
    pub value: u8,
    pub label: &'static str,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliderSpec {
    pub field: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub scale: f32,
    pub unit: &'static str,
    pub tooltip: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetNode {
    pub id: String,
    pub widget_type: &'static str,
    pub props: HashMap<String, Value>,
    #[serde(default)]
    pub children: Vec<WidgetNode>,
    pub action: Option<ActionPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionPayload {
    pub action_type: &'static str,
    pub cmd: &'static str,
}

pub fn build_studio_schema() -> StudioSchema {
    let sliders = vec![
        SliderSpec {
            field: "input_gain_db",
            label: "Input Gain",
            min: -6.0,
            max: 12.0,
            step: 0.5,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
        SliderSpec {
            field: "macro_bass_db",
            label: "Macro: Bass",
            min: -12.0,
            max: 12.0,
            step: 0.5,
            scale: 1.0,
            unit: " dB",
            tooltip: Some("ASM 105 Hz low-shelf bass macro."),
        },
        SliderSpec {
            field: "macro_voice_db",
            label: "Macro: Voice",
            min: -12.0,
            max: 12.0,
            step: 0.5,
            scale: 1.0,
            unit: " dB",
            tooltip: Some("ASM 2.4 kHz vocal articulation macro."),
        },
        SliderSpec {
            field: "macro_treble_db",
            label: "Macro: Treble",
            min: -12.0,
            max: 12.0,
            step: 0.5,
            scale: 1.0,
            unit: " dB",
            tooltip: Some("ASM 8.5 kHz high-shelf air/treble macro."),
        },
        SliderSpec {
            field: "volume_boost_db",
            label: "Volume Boost",
            min: 0.0,
            max: 12.0,
            step: 0.5,
            scale: 1.0,
            unit: " dB",
            tooltip: Some("ASM 0..+12 dB output boost before the -1 dBFS limiter."),
        },
        SliderSpec {
            field: "warmth_115hz_db",
            label: "Chest 115 Hz",
            min: -3.0,
            max: 9.0,
            step: 0.1,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
        SliderSpec {
            field: "mud_cut_320hz_db",
            label: "Mud Cut 320 Hz",
            min: -9.0,
            max: 3.0,
            step: 0.1,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
        SliderSpec {
            field: "presence_3500hz_db",
            label: "Presence 3.5 kHz",
            min: -3.0,
            max: 7.0,
            step: 0.1,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
        SliderSpec {
            field: "air_11000hz_db",
            label: "Air 11 kHz",
            min: -3.0,
            max: 6.0,
            step: 0.1,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
        SliderSpec {
            field: "voice_focus",
            label: "Voice Focus",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Suppresses background/distant sounds farther below your close-mic level."),
        },
        SliderSpec {
            field: "earphone",
            label: "Earphone Cleanup",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "impact_reduction",
            label: "Impact Guard",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "de_esser",
            label: "De-Esser",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "breath_suppression",
            label: "Air / Breath Guard",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Eliminates close-mic wind blasts and breath turbulence."),
        },
        SliderSpec {
            field: "de_reverb",
            label: "Room De-Reverb",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Attenuates boxy room echo tails without cutting word endings."),
        },
        SliderSpec {
            field: "dynamic_eq",
            label: "Dynamic EQ",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Dynamically tames 280 Hz boom and 1.65 kHz nasality."),
        },
        SliderSpec {
            field: "auto_level",
            label: "Auto-Leveler",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Gated broadcast leveler keeping speech consistent without lifting noise."),
        },
        SliderSpec {
            field: "parallel_comp",
            label: "Parallel Punch",
            min: 0.0,
            max: 50.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "comp_ratio",
            label: "Comp Ratio",
            min: 1.0,
            max: 8.0,
            step: 0.1,
            scale: 1.0,
            unit: ":1",
            tooltip: None,
        },
        SliderSpec {
            field: "comp_attack_ms",
            label: "Comp Attack",
            min: 1.0,
            max: 50.0,
            step: 1.0,
            scale: 1.0,
            unit: " ms",
            tooltip: None,
        },
        SliderSpec {
            field: "comp_release_ms",
            label: "Comp Release",
            min: 20.0,
            max: 400.0,
            step: 5.0,
            scale: 1.0,
            unit: " ms",
            tooltip: None,
        },
        SliderSpec {
            field: "sub_warmth_mix",
            label: "Sub Warmth",
            min: 0.0,
            max: 25.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "smooth_voice",
            label: "Smooth Voice",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: Some("Subtle pitch smoothing for hoarse or cold-affected vocals."),
        },
        SliderSpec {
            field: "noise_reduction",
            label: "Noise Reduction (AI Off)",
            min: 0.0,
            max: 100.0,
            step: 1.0,
            scale: 100.0,
            unit: "%",
            tooltip: None,
        },
        SliderSpec {
            field: "gate_open_db",
            label: "Noise Gate (AI Off)",
            min: -70.0,
            max: -15.0,
            step: 1.0,
            scale: 1.0,
            unit: " dB",
            tooltip: None,
        },
    ];

    let slider_nodes: Vec<WidgetNode> = sliders
        .iter()
        .map(|s| {
            let mut props = HashMap::new();
            props.insert("field".into(), Value::from(s.field));
            props.insert("label".into(), Value::from(s.label));
            props.insert("min".into(), Value::from(s.min));
            props.insert("max".into(), Value::from(s.max));
            props.insert("step".into(), Value::from(s.step));
            props.insert("scale".into(), Value::from(s.scale));
            props.insert("unit".into(), Value::from(s.unit));
            if let Some(tip) = s.tooltip {
                props.insert("tooltip".into(), Value::from(tip));
            }
            WidgetNode {
                id: format!("slider_{}", s.field),
                widget_type: "Slider",
                props,
                children: Vec::new(),
                action: Some(ActionPayload {
                    action_type: "INVOKE_COMMAND",
                    cmd: "set_dsp_field",
                }),
            }
        })
        .collect();

    let mut root_props = HashMap::new();
    root_props.insert("layout".into(), Value::from("grid"));

    StudioSchema {
        version: "1.0",
        screen_id: "studio_main",
        default_params: DspParams::default(),
        profiles: vec![
            ProfileSpec { id: PresetId::Flat, label: "No Preset (Flat)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::DeepVoice, label: "Deep Voice", selected: false, disabled: false },
            ProfileSpec { id: PresetId::BroadcastHigh, label: "Broadcast (High Pitch)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::BroadcastLow, label: "Broadcast (Low Pitch)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::ClarityHigh, label: "Clarity (High Pitch)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::ClarityLow, label: "Clarity (Low Pitch)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::CleanStudio, label: "Balanced (Studio)", selected: true, disabled: false },
            ProfileSpec { id: PresetId::RadioStudio, label: "Radio Broadcast (Audacity)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::NoisyRoom, label: "Noisy Room (Max AI)", selected: false, disabled: false },
            ProfileSpec { id: PresetId::LessNasal, label: "Less Nasal", selected: false, disabled: false },
            ProfileSpec { id: PresetId::WalkieTalkie, label: "Walkie Talkie", selected: false, disabled: false },
            ProfileSpec { id: PresetId::Custom, label: "Custom", selected: false, disabled: true },
        ],
        ai_levels: vec![
            AiLevelSpec { value: 0, label: "Off", selected: false },
            AiLevelSpec { value: 45, label: "Light (45%)", selected: false },
            AiLevelSpec { value: 65, label: "Medium (65%)", selected: false },
            AiLevelSpec { value: 80, label: "Studio (80%)", selected: true },
            AiLevelSpec { value: 100, label: "Maximum (100%)", selected: false },
        ],
        smart_volume_modes: vec![
            SmartVolumeSpec { id: SmartVolumeMode::Off, label: "Off", selected: false },
            SmartVolumeSpec { id: SmartVolumeMode::Quiet, label: "Quiet (-23 dB)", selected: false },
            SmartVolumeSpec { id: SmartVolumeMode::Balanced, label: "Balanced (-18.5 dB)", selected: true },
            SmartVolumeSpec { id: SmartVolumeMode::Loud, label: "Loud (-14.5 dB)", selected: false },
        ],
        sliders,
        root: WidgetNode {
            id: "tune_drawer_grid".into(),
            widget_type: "Container",
            props: root_props,
            children: slider_nodes,
            action: None,
        },
    }
}
