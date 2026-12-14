use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SmartVolumeMode {
    Off,
    Quiet,
    #[default]
    Balanced,
    Loud,
}

impl SmartVolumeMode {
    pub fn target_rms_db(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Quiet => Some(-23.0),
            Self::Balanced => Some(-18.5),
            Self::Loud => Some(-14.5),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PresetId {
    #[serde(alias = "decode")]
    Clarity,
    ClarityHigh,
    ClarityLow,
    Flat,
    WalkieTalkie,
    #[serde(alias = "blueprint")]
    DeepVoice,
    DeepBroadcast,
    DeepVoicePro,
    Creator,
    BroadcastLow,
    BroadcastHigh,
    LessNasal,
    MaximumCleanup,
    NoisyRoom,
    SoftNarration,
    DocumentaryDark,
    PodcastWarm,
    CleanStudio,
    RadioStudio,
    #[serde(alias = "my_voice")]
    Custom,
}

fn default_focus() -> f32 {
    0.65
}

fn default_attack_ms() -> f32 {
    8.0
}

fn default_release_ms() -> f32 {
    95.0
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct DspParams {
    pub preset_id: PresetId,
    pub bypass: bool,
    pub input_gain_db: f32,
    #[serde(default)]
    pub close_rms: f32,
    #[serde(default = "default_focus")]
    pub voice_focus: f32,
    #[serde(default)]
    pub earphone: f32,
    #[serde(default)]
    pub ai_mix: f32,
    #[serde(default)]
    pub impact_reduction: f32,
    #[serde(default)]
    pub de_esser: f32,
    #[serde(default)]
    pub noise_reduction: f32,
    #[serde(default)]
    pub breath_suppression: f32,
    pub gate_enabled: bool,
    pub gate_open_db: f32,
    #[serde(default)]
    pub radio_band: bool,
    pub hpf_hz: f32,
    pub warmth_115hz_db: f32,
    pub mud_cut_320hz_db: f32,
    pub nasal_cut_950hz_db: f32,
    pub presence_3500hz_db: f32,
    pub de_ess_7000hz_db: f32,
    pub air_11000hz_db: f32,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    #[serde(default = "default_attack_ms")]
    pub comp_attack_ms: f32,
    #[serde(default = "default_release_ms")]
    pub comp_release_ms: f32,
    pub sub_warmth_mix: f32,
    #[serde(default)]
    pub smooth_voice: f32,
    #[serde(default)]
    pub de_reverb: f32,
    #[serde(default)]
    pub dynamic_eq: f32,
    #[serde(default)]
    pub auto_level: f32,
    #[serde(default)]
    pub parallel_comp: f32,
    #[serde(default)]
    pub macro_bass_db: f32,
    #[serde(default)]
    pub macro_voice_db: f32,
    #[serde(default)]
    pub macro_treble_db: f32,
    #[serde(default)]
    pub smart_volume: SmartVolumeMode,
    #[serde(default)]
    pub volume_boost_db: f32,
}

impl Default for DspParams {
    fn default() -> Self {
        Self::from_preset(PresetId::CleanStudio)
    }
}

impl DspParams {
    /// Clamps every UI/storage parameter into safe finite DSP bounds before it
    /// reaches the audio callback thread.
    pub fn sanitized(self) -> Self {
        let source = self;
        let fallback = Self::from_preset(source.preset_id);
        let clamp_or = |value: f32, default: f32, min: f32, max: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                default
            }
        };
        Self {
            preset_id: source.preset_id,
            bypass: source.bypass,
            input_gain_db: clamp_or(source.input_gain_db, fallback.input_gain_db, -24.0, 24.0),
            close_rms: clamp_or(source.close_rms, 0., 0., 0.35),
            voice_focus: clamp_or(source.voice_focus, fallback.voice_focus, 0., 1.),
            earphone: clamp_or(source.earphone, fallback.earphone, 0., 1.),
            ai_mix: clamp_or(source.ai_mix, fallback.ai_mix, 0.0, 1.0),
            impact_reduction: clamp_or(
                source.impact_reduction,
                fallback.impact_reduction,
                0.0,
                1.0,
            ),
            de_esser: clamp_or(source.de_esser, fallback.de_esser, 0.0, 1.0),
            noise_reduction: clamp_or(source.noise_reduction, fallback.noise_reduction, 0.0, 1.0),
            breath_suppression: clamp_or(
                source.breath_suppression,
                fallback.breath_suppression,
                0.0,
                1.0,
            ),
            gate_enabled: source.gate_enabled,
            gate_open_db: clamp_or(source.gate_open_db, fallback.gate_open_db, -80.0, -3.0),
            radio_band: source.radio_band,
            hpf_hz: clamp_or(source.hpf_hz, fallback.hpf_hz, 0.0, 800.0),
            warmth_115hz_db: clamp_or(source.warmth_115hz_db, fallback.warmth_115hz_db, -12.0, 12.0),
            mud_cut_320hz_db: clamp_or(source.mud_cut_320hz_db, fallback.mud_cut_320hz_db, -18.0, 12.0),
            nasal_cut_950hz_db: clamp_or(source.nasal_cut_950hz_db, fallback.nasal_cut_950hz_db, -18.0, 12.0),
            presence_3500hz_db: clamp_or(source.presence_3500hz_db, fallback.presence_3500hz_db, -18.0, 12.0),
            de_ess_7000hz_db: clamp_or(source.de_ess_7000hz_db, fallback.de_ess_7000hz_db, -24.0, 12.0),
            air_11000hz_db: clamp_or(source.air_11000hz_db, fallback.air_11000hz_db, -18.0, 12.0),
            comp_threshold_db: clamp_or(source.comp_threshold_db, fallback.comp_threshold_db, -60.0, 0.0),
            comp_ratio: clamp_or(source.comp_ratio, fallback.comp_ratio, 1.0, 20.0),
            comp_makeup_db: clamp_or(source.comp_makeup_db, fallback.comp_makeup_db, 0.0, 24.0),
            comp_attack_ms: clamp_or(source.comp_attack_ms, fallback.comp_attack_ms, 1.0, 50.0),
            comp_release_ms: clamp_or(source.comp_release_ms, fallback.comp_release_ms, 20.0, 400.0),
            sub_warmth_mix: clamp_or(source.sub_warmth_mix, fallback.sub_warmth_mix, 0.0, 0.25),
            smooth_voice: clamp_or(source.smooth_voice, fallback.smooth_voice, 0.0, 1.0),
            de_reverb: clamp_or(source.de_reverb, fallback.de_reverb, 0.0, 1.0),
            dynamic_eq: clamp_or(source.dynamic_eq, fallback.dynamic_eq, 0.0, 1.0),
            auto_level: clamp_or(source.auto_level, fallback.auto_level, 0.0, 1.0),
            parallel_comp: clamp_or(source.parallel_comp, fallback.parallel_comp, 0.0, 0.5),
            macro_bass_db: clamp_or(source.macro_bass_db, fallback.macro_bass_db, -12.0, 12.0),
            macro_voice_db: clamp_or(source.macro_voice_db, fallback.macro_voice_db, -12.0, 12.0),
            macro_treble_db: clamp_or(source.macro_treble_db, fallback.macro_treble_db, -12.0, 12.0),
            smart_volume: source.smart_volume,
            volume_boost_db: clamp_or(source.volume_boost_db, fallback.volume_boost_db, 0.0, 12.0),
        }
    }

    pub fn from_preset(id: PresetId) -> Self {
        match id {
            PresetId::Flat => Self {
                preset_id: id,
                voice_focus: 0.,
                earphone: 0.,
                noise_reduction: 0.,
                breath_suppression: 0.,
                impact_reduction: 0.,
                gate_enabled: false,
                hpf_hz: 0.,
                warmth_115hz_db: 0.,
                mud_cut_320hz_db: 0.,
                nasal_cut_950hz_db: 0.,
                presence_3500hz_db: 0.,
                de_ess_7000hz_db: 0.,
                air_11000hz_db: 0.,
                de_esser: 0.,
                comp_ratio: 1.,
                comp_makeup_db: 0.,
                sub_warmth_mix: 0.,
                smooth_voice: 0.,
                de_reverb: 0.,
                dynamic_eq: 0.,
                auto_level: 0.,
                parallel_comp: 0.,
                macro_bass_db: 0.,
                macro_voice_db: 0.,
                macro_treble_db: 0.,
                smart_volume: SmartVolumeMode::Off,
                volume_boost_db: 0.,
                ..Self::from_preset(PresetId::CleanStudio)
            },
            PresetId::WalkieTalkie => Self {
                preset_id: id,
                radio_band: true,
                hpf_hz: 260.,
                nasal_cut_950hz_db: 4.5,
                presence_3500hz_db: 4.0,
                comp_ratio: 3.5,
                comp_threshold_db: -20.,
                comp_makeup_db: 6.5,
                breath_suppression: 0.45,
                ..Self::from_preset(PresetId::Flat)
            },
            PresetId::ClarityHigh => Self {
                preset_id: id,
                hpf_hz: 95.,
                warmth_115hz_db: 1.5,
                mud_cut_320hz_db: -2.,
                presence_3500hz_db: 2.4,
                de_esser: 0.55,
                air_11000hz_db: 0.5,
                ..Self::from_preset(PresetId::Clarity)
            },
            PresetId::ClarityLow => Self {
                preset_id: id,
                warmth_115hz_db: 0.5,
                mud_cut_320hz_db: -4.5,
                presence_3500hz_db: 4.,
                sub_warmth_mix: 0.,
                ..Self::from_preset(PresetId::Clarity)
            },
            PresetId::Clarity => Self {
                preset_id: id,
                warmth_115hz_db: 3.0,
                de_esser: 0.45,
                gate_open_db: -42.0,
                sub_warmth_mix: 0.05,
                ..Self::from_preset(PresetId::Creator)
            },
            PresetId::DeepVoice => Self {
                preset_id: id,
                bypass: false,
                gate_enabled: true,
                radio_band: false,
                // Authentic SteelSeries Sonar Deep Voice preset:
                // ClearCast AI Off, Noise Reduction 0.40, Impact 0.50, Gate -40 dB, Compressor Off.
                ai_mix: 0.0,
                close_rms: 0.,
                voice_focus: 0.0,
                earphone: 0.0,
                noise_reduction: 0.40,
                breath_suppression: 0.70,
                impact_reduction: 0.50,
                input_gain_db: 0.0,
                de_esser: 0.30,
                gate_open_db: -40.0,
                hpf_hz: 60.0,
                warmth_115hz_db: 5.5,
                mud_cut_320hz_db: -4.0,
                nasal_cut_950hz_db: -1.5,
                presence_3500hz_db: 1.5,
                de_ess_7000hz_db: -1.5,
                air_11000hz_db: 0.8,
                comp_threshold_db: -18.0,
                comp_ratio: 1.0,
                comp_makeup_db: 0.0,
                comp_attack_ms: 15.0,
                comp_release_ms: 120.0,
                sub_warmth_mix: 0.10,
                smooth_voice: 0.0,
                de_reverb: 0.0,
                dynamic_eq: 0.0,
                auto_level: 0.0,
                parallel_comp: 0.0,
                macro_bass_db: 0.0,
                macro_voice_db: 0.0,
                macro_treble_db: 0.0,
                smart_volume: SmartVolumeMode::Off,
                volume_boost_db: 0.0,
            },
            PresetId::DeepVoicePro => Self {
                preset_id: id,
                hpf_hz: 63.0,
                warmth_115hz_db: 5.2,
                mud_cut_320hz_db: -4.0,
                sub_warmth_mix: 0.09,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::Creator => Self {
                preset_id: id,
                presence_3500hz_db: 3.2,
                de_esser: 0.55,
                warmth_115hz_db: 2.6,
                comp_ratio: 3.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::BroadcastLow => Self {
                preset_id: id,
                warmth_115hz_db: 2.0,
                mud_cut_320hz_db: -5.5,
                presence_3500hz_db: 4.0,
                sub_warmth_mix: 0.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::BroadcastHigh => Self {
                preset_id: id,
                hpf_hz: 105.0,
                warmth_115hz_db: -1.0,
                mud_cut_320hz_db: -2.0,
                presence_3500hz_db: 5.0,
                de_esser: 0.72,
                de_ess_7000hz_db: -4.0,
                air_11000hz_db: 2.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::LessNasal => Self {
                preset_id: id,
                hpf_hz: 80.0,
                warmth_115hz_db: 2.5,
                mud_cut_320hz_db: -2.5,
                nasal_cut_950hz_db: -5.5,
                presence_3500hz_db: 2.2,
                air_11000hz_db: 1.5,
                sub_warmth_mix: 0.03,
                ..Self::from_preset(PresetId::DeepVoice)
            },
            PresetId::MaximumCleanup => Self {
                voice_focus: 0.85,
                ai_mix: 0.90,
                noise_reduction: 0.90,
                breath_suppression: 0.85,
                impact_reduction: 0.90,
                earphone: 0.90,
                preset_id: id,
                ..Self::from_preset(PresetId::NoisyRoom)
            },
            PresetId::DeepBroadcast => Self {
                bypass: false,
                gate_enabled: true,
                radio_band: false,
                ai_mix: 0.80,
                close_rms: 0.,
                voice_focus: 0.59,
                earphone: 0.68,
                noise_reduction: 0.55,
                breath_suppression: 0.88,
                impact_reduction: 0.80,
                preset_id: id,
                input_gain_db: 1.5,
                de_esser: 0.32,
                gate_open_db: -44.0,
                hpf_hz: 85.0,
                warmth_115hz_db: 3.2,
                mud_cut_320hz_db: -3.2,
                nasal_cut_950hz_db: -1.0,
                presence_3500hz_db: 2.8,
                de_ess_7000hz_db: -1.5,
                air_11000hz_db: 2.0,
                comp_threshold_db: -19.0,
                comp_ratio: 3.0,
                comp_makeup_db: 4.5,
                comp_attack_ms: 8.0,
                comp_release_ms: 95.0,
                sub_warmth_mix: 0.04,
                smooth_voice: 0.0,
                de_reverb: 0.25,
                dynamic_eq: 0.55,
                auto_level: 0.45,
                parallel_comp: 0.16,
                macro_bass_db: 0.0,
                macro_voice_db: 1.2,
                macro_treble_db: 0.0,
                smart_volume: SmartVolumeMode::Balanced,
                volume_boost_db: 0.0,
            },
            PresetId::NoisyRoom => Self {
                preset_id: id,
                ai_mix: 0.92,
                voice_focus: 0.52,
                earphone: 0.75,
                breath_suppression: 0.80,
                gate_open_db: -40.0,
                hpf_hz: 90.0,
                air_11000hz_db: 1.2,
                comp_makeup_db: 5.0,
                de_reverb: 0.35,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::SoftNarration => Self {
                preset_id: id,
                gate_open_db: -41.0,
                hpf_hz: 65.0,
                warmth_115hz_db: 3.0,
                comp_ratio: 2.5,
                sub_warmth_mix: 0.04,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::DocumentaryDark => Self {
                preset_id: id,
                input_gain_db: 2.5,
                de_esser: 0.28,
                gate_open_db: -35.0,
                hpf_hz: 68.0,
                warmth_115hz_db: 5.5,
                mud_cut_320hz_db: -4.5,
                nasal_cut_950hz_db: -2.0,
                presence_3500hz_db: 2.2,
                de_ess_7000hz_db: -2.5,
                air_11000hz_db: 1.0,
                comp_threshold_db: -20.0,
                comp_ratio: 4.0,
                comp_makeup_db: 4.5,
                sub_warmth_mix: 0.10,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::PodcastWarm => Self {
                preset_id: id,
                input_gain_db: 1.5,
                de_esser: 0.28,
                gate_open_db: -38.0,
                hpf_hz: 80.0,
                warmth_115hz_db: 2.8,
                mud_cut_320hz_db: -2.5,
                nasal_cut_950hz_db: -1.0,
                presence_3500hz_db: 2.0,
                de_ess_7000hz_db: -1.5,
                air_11000hz_db: 1.8,
                comp_threshold_db: -16.0,
                comp_ratio: 3.0,
                comp_makeup_db: 2.5,
                sub_warmth_mix: 0.04,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::RadioStudio => Self {
                // Full Studio Radio chain (80 Hz 24dB/oct HPF -> gentle 12-16dB NR ->
                // Filter Curve EQ -> -18 dB 3:1 / 15ms / 120ms / +4dB Compressor -> Gate -38dB -> Limiter -1dB)
                preset_id: id,
                ai_mix: 0.45,
                voice_focus: 0.25,
                earphone: 0.65,
                noise_reduction: 0.45,
                breath_suppression: 0.75,
                impact_reduction: 0.70,
                gate_enabled: true,
                gate_open_db: -38.0,
                hpf_hz: 80.0,
                warmth_115hz_db: -2.2,
                mud_cut_320hz_db: -2.0,
                nasal_cut_950hz_db: 1.0,
                presence_3500hz_db: 2.8,
                de_ess_7000hz_db: -3.0,
                air_11000hz_db: 1.5,
                macro_voice_db: 1.8,
                comp_threshold_db: -18.0,
                comp_ratio: 3.0,
                comp_attack_ms: 15.0,
                comp_release_ms: 120.0,
                comp_makeup_db: 4.0,
                sub_warmth_mix: 0.02,
                de_reverb: 0.20,
                dynamic_eq: 0.50,
                auto_level: 0.45,
                parallel_comp: 0.12,
                smart_volume: SmartVolumeMode::Balanced,
                ..Self::from_preset(PresetId::CleanStudio)
            },
            PresetId::CleanStudio | PresetId::Custom => Self {
                preset_id: id,
                input_gain_db: 0.5,
                voice_focus: 0.35,
                earphone: 0.68,
                breath_suppression: 0.84,
                noise_reduction: 0.50,
                de_reverb: 0.20,
                de_esser: 0.30,
                gate_open_db: -44.0,
                hpf_hz: 90.0,
                warmth_115hz_db: 0.8,
                mud_cut_320hz_db: -2.8,
                nasal_cut_950hz_db: -0.5,
                presence_3500hz_db: 3.0,
                de_ess_7000hz_db: -1.2,
                air_11000hz_db: 2.5,
                comp_threshold_db: -19.0,
                comp_ratio: 3.0,
                comp_makeup_db: 4.8,
                sub_warmth_mix: 0.015,
                parallel_comp: 0.16,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
        }
    }
}
