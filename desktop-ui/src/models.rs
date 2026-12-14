use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DspParams {
    pub preset_id: String,
    pub bypass: bool,
    pub input_gain_db: f32,
    #[serde(default)]
    pub close_rms: f32,
    #[serde(default)]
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
    #[serde(default)]
    pub comp_attack_ms: f32,
    #[serde(default)]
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
    pub smart_volume: String,
    #[serde(default)]
    pub volume_boost_db: f32,
}

impl DspParams {
    pub fn get_field(&self, field: &str) -> f32 {
        match field {
            "input_gain_db" => self.input_gain_db,
            "warmth_115hz_db" => self.warmth_115hz_db,
            "mud_cut_320hz_db" => self.mud_cut_320hz_db,
            "presence_3500hz_db" => self.presence_3500hz_db,
            "air_11000hz_db" => self.air_11000hz_db,
            "voice_focus" => self.voice_focus,
            "earphone" => self.earphone,
            "impact_reduction" => self.impact_reduction,
            "de_esser" => self.de_esser,
            "breath_suppression" => self.breath_suppression,
            "de_reverb" => self.de_reverb,
            "dynamic_eq" => self.dynamic_eq,
            "auto_level" => self.auto_level,
            "parallel_comp" => self.parallel_comp,
            "comp_ratio" => self.comp_ratio,
            "comp_attack_ms" => self.comp_attack_ms,
            "comp_release_ms" => self.comp_release_ms,
            "sub_warmth_mix" => self.sub_warmth_mix,
            "smooth_voice" => self.smooth_voice,
            "noise_reduction" => self.noise_reduction,
            "gate_open_db" => self.gate_open_db,
            "macro_bass_db" => self.macro_bass_db,
            "macro_voice_db" => self.macro_voice_db,
            "macro_treble_db" => self.macro_treble_db,
            "volume_boost_db" => self.volume_boost_db,
            _ => 0.0,
        }
    }

    pub fn set_field(&mut self, field: &str, value: f32) {
        match field {
            "input_gain_db" => self.input_gain_db = value,
            "warmth_115hz_db" => self.warmth_115hz_db = value,
            "mud_cut_320hz_db" => self.mud_cut_320hz_db = value,
            "presence_3500hz_db" => self.presence_3500hz_db = value,
            "air_11000hz_db" => self.air_11000hz_db = value,
            "voice_focus" => self.voice_focus = value,
            "earphone" => self.earphone = value,
            "impact_reduction" => self.impact_reduction = value,
            "de_esser" => self.de_esser = value,
            "breath_suppression" => self.breath_suppression = value,
            "de_reverb" => self.de_reverb = value,
            "dynamic_eq" => self.dynamic_eq = value,
            "auto_level" => self.auto_level = value,
            "parallel_comp" => self.parallel_comp = value,
            "comp_ratio" => self.comp_ratio = value,
            "comp_attack_ms" => self.comp_attack_ms = value,
            "comp_release_ms" => self.comp_release_ms = value,
            "sub_warmth_mix" => self.sub_warmth_mix = value,
            "smooth_voice" => self.smooth_voice = value,
            "noise_reduction" => self.noise_reduction = value,
            "gate_open_db" => self.gate_open_db = value,
            "macro_bass_db" => self.macro_bass_db = value,
            "macro_voice_db" => self.macro_voice_db = value,
            "macro_treble_db" => self.macro_treble_db = value,
            "volume_boost_db" => self.volume_boost_db = value,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct StudioSchema {
    pub profiles: Vec<ProfileSpec>,
    pub ai_levels: Vec<AiLevelSpec>,
    pub smart_volume_modes: Vec<SmartVolumeSpec>,
    pub sliders: Vec<SliderSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProfileSpec {
    pub id: String,
    pub label: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AiLevelSpec {
    pub value: u8,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SmartVolumeSpec {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SliderSpec {
    pub field: String,
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub scale: f32,
    pub unit: String,
    pub tooltip: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct EqCurvePoint {
    pub gain_db: f32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ChunkRecord {
    pub id: String,
    pub index: u32,
    pub label: String,
    pub filename: String,
    pub path: String,
    pub raw_backup_path: Option<String>,
    #[serde(default)]
    pub master: Option<Value>,
    pub sample_rate: u32,
    pub duration_sec: f64,
    pub peak_dbfs: f32,
    #[serde(default)]
    pub dropped_frames: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ProjectManifest {
    pub slug: String,
    pub name: String,
    pub folder_path: String,
    pub next_chunk_index: u32,
    pub chunks: Vec<ChunkRecord>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct SingleVoiceoverRecord {
    pub id: String,
    pub title: String,
    pub filename: String,
    pub path: String,
    pub raw_backup_path: Option<String>,
    #[serde(default)]
    pub master: Option<Value>,
    pub sample_rate: u32,
    pub duration_sec: f64,
    pub peak_dbfs: f32,
    #[serde(default)]
    pub dropped_frames: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceState {
    pub workspace_root: String,
    pub projects: Vec<ProjectManifest>,
    pub singles: Vec<SingleVoiceoverRecord>,
    pub dsp_params: DspParams,
    pub save_raw_backup: bool,
    pub is_recording: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MeterSnapshot {
    pub input_dbfs: f32,
    pub peak_dbfs: f32,
    pub gain_reduction_db: f32,
    pub gate_open: bool,
    pub sample_rate: u32,
    pub device_name: String,
    pub is_recording: bool,
    pub elapsed_sec: f64,
    #[serde(default)]
    pub waveform: Vec<f32>,
    pub mic_test: Option<(bool, f32)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RecordingTarget {
    ProjectChunk {
        project_slug: String,
        label: Option<String>,
    },
    SingleVoiceover {
        title: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RecordingResult {
    ProjectChunk {
        project: ProjectManifest,
        chunk: ChunkRecord,
    },
    SingleVoiceover {
        record: SingleVoiceoverRecord,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct FinishedTake {
    pub take: RecordingResult,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareStatus {
    pub active: bool,
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    #[serde(default)]
    pub devices: Vec<SharedDevice>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDevice {
    pub fingerprint: String,
    pub name: String,
    pub connected_at: String,
}

#[derive(Debug, Clone)]
pub struct AuditionItem {
    pub test: bool,
    pub path: String,
    pub filename: String,
    pub duration_sec: f64,
    pub reference: f32,
    pub raw_backup_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlaybackItem {
    pub title: String,
    pub processed_path: String,
    pub raw_backup_path: Option<String>,
}

pub fn format_duration(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m}:{s:02}")
}

pub fn format_timer(sec: f64) -> String {
    let tenths = ((sec.max(0.0) * 10.0).floor() as u64) % 10;
    let total = sec.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}.{tenths}")
}
