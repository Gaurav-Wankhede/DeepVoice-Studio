//! System-wide virtual microphone routing at full-scale broadcast level (`1.0x`).
//! On Linux, provisions a PipeWire `Audio/Source/Virtual` node via `pw-loopback`.
//! On macOS, routes into an installed CoreAudio virtual loopback driver (e.g. BlackHole 2ch).

use cpal::traits::HostTrait;
use rtrb::Producer;

use super::monitor::{self, Failure};

const VIRTUAL_KEYWORDS: &[&str] = &[
    "deepvoice",
    "blackhole",
    "soundflower",
    "vb-cable",
    "cable input",
    "loopback",
    "virtual",
];

pub struct VirtualMicGuard {
    _stream: cpal::Stream,
    #[cfg(target_os = "linux")]
    _pipewire: Option<std::process::Child>,
}

#[cfg(target_os = "linux")]
impl Drop for VirtualMicGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self._pipewire.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn is_virtual_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIRTUAL_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

pub fn find_virtual_output_device() -> Option<String> {
    let host = cpal::default_host();
    let devices = host.output_devices().ok()?;
    devices
        .map(|d| d.to_string())
        .find(|name| is_virtual_device_name(name))
}

#[cfg(target_os = "linux")]
fn spawn_pipewire_virtual_mic() -> Result<(std::process::Child, String), String> {
    let child = std::process::Command::new("pw-loopback")
        .args([
            "--capture-props=media.class=Audio/Sink node.name=deepvoice_virtual_sink node.description=\"DeepVoice Studio Virtual Bus\"",
            "--playback-props=media.class=Audio/Source/Virtual node.name=deepvoice_virtual_mic node.description=\"DeepVoice Studio Mic\"",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| {
            format!(
                "Could not start PipeWire virtual mic (pw-loopback): {e}. Install pipewire-utils or create a PipeWire Audio/Source/Virtual sink."
            )
        })?;
    // Allow PipeWire graph registration to expose the sink to cpal.
    for _ in 0..20 {
        if let Some(name) = find_virtual_output_device() {
            return Ok((child, name));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok((child, "DeepVoice Studio Virtual Bus".to_string()))
}

pub fn open(
    rate: u32,
    failure: Failure,
) -> Result<(VirtualMicGuard, Producer<f32>, String), String> {
    if let Some(device_name) = find_virtual_output_device() {
        let (stream, tx, name) = monitor::open_with_gain(rate, Some(&device_name), 1.0, failure)?;
        return Ok((
            VirtualMicGuard {
                _stream: stream,
                #[cfg(target_os = "linux")]
                _pipewire: None,
            },
            tx,
            name,
        ));
    }

    #[cfg(target_os = "linux")]
    {
        let (mut child, device_name) = spawn_pipewire_virtual_mic()?;
        match monitor::open_with_gain(rate, Some(&device_name), 1.0, failure) {
            Ok((stream, tx, _)) => {
                return Ok((
                    VirtualMicGuard {
                        _stream: stream,
                        _pipewire: Some(child),
                    },
                    tx,
                    "DeepVoice Studio Mic".to_string(),
                ));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = (rate, failure);
        Err(
            "No virtual audio driver found. Install BlackHole 2ch (brew install blackhole-2ch) and click Virtual Mic again, then choose BlackHole 2ch as your mic in Discord/Zoom/OBS."
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_device_name_matching() {
        assert!(is_virtual_device_name("BlackHole 2ch"));
        assert!(is_virtual_device_name("DeepVoice Studio Mic"));
        assert!(is_virtual_device_name("Soundflower (2ch)"));
        assert!(is_virtual_device_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_virtual_device_name("MacBook Pro Speakers"));
        assert!(!is_virtual_device_name("External Headphones"));
        assert!(!is_virtual_device_name("AirPods Pro"));
    }
}
