//! Read-only companion sharing API, served by the desktop Tokio runtime and exposed by cloudflared.
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as RoutePath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use qrcode::QrCode;
use qrcode::render::svg;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::io::ReaderStream;

use crate::project::{
    SingleVoiceoverRecord, list_projects, load_single_voiceovers, resolve_workspace_path,
};

const PAIR_WINDOW: Duration = Duration::from_secs(300);
const MAX_DEVICES: usize = 16;

#[derive(RustEmbed)]
#[folder = "../mobile-companion/dist/"]
struct PwaAssets;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDevice {
    pub fingerprint: String,
    pub name: String,
    pub connected_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareStatus {
    pub active: bool,
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    pub pairing_expires_at: Option<u64>,
    pub devices: Vec<SharedDevice>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairRequest {
    pair_token: String,
    device_id: String,
    device_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PairResponse {
    fingerprint: String,
    access_token: String,
    device_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VoiceItem {
    id: String,
    title: String,
    file_name: String,
    duration_sec: f64,
}

struct DeviceSession {
    public: SharedDevice,
    access_hash: String,
}
struct PairWindow {
    token: String,
    expires: Instant,
    expires_at: u64,
}

struct ShareSession {
    pairing: Mutex<PairWindow>,
    devices: Mutex<HashMap<String, DeviceSession>>,
}

impl ShareSession {
    fn new() -> Result<Self, String> {
        Ok(Self {
            pairing: Mutex::new(new_pair_window()?),
            devices: Mutex::new(HashMap::new()),
        })
    }
    fn renew_pairing(&self) -> Result<(), String> {
        *self.pairing.lock().map_err(|e| e.to_string())? = new_pair_window()?;
        Ok(())
    }
    fn pair(&self, input: PairRequest) -> Result<PairResponse, PairError> {
        let pairing = self.pairing.lock().map_err(|_| PairError::Internal)?;
        if Instant::now() > pairing.expires || !constant_time_eq(&pairing.token, &input.pair_token)
        {
            return Err(PairError::Expired);
        }
        let device_bytes = decode_hex_32(&input.device_id).ok_or(PairError::InvalidDevice)?;
        let fingerprint = blake3::hash(&device_bytes).to_hex().to_string();
        let name = clean_device_name(&input.device_name);
        let mut devices = self.devices.lock().map_err(|_| PairError::Internal)?;
        if !devices.contains_key(&fingerprint) && devices.len() >= MAX_DEVICES {
            return Err(PairError::DeviceLimit);
        }
        let access_token = random_hex_32().map_err(|_| PairError::Internal)?;
        let connected_at = chrono::Utc::now().to_rfc3339();
        devices.insert(
            fingerprint.clone(),
            DeviceSession {
                public: SharedDevice {
                    fingerprint: fingerprint.clone(),
                    name: name.clone(),
                    connected_at,
                },
                access_hash: blake3::hash(access_token.as_bytes()).to_hex().to_string(),
            },
        );
        Ok(PairResponse {
            fingerprint,
            access_token,
            device_name: name,
        })
    }
    fn authenticate(&self, headers: &HeaderMap) -> Option<String> {
        let raw = headers
            .get(header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?;
        let hash = blake3::hash(raw.as_bytes()).to_hex().to_string();
        self.devices
            .lock()
            .ok()?
            .iter()
            .find_map(|(fingerprint, device)| {
                constant_time_eq(&device.access_hash, &hash).then(|| fingerprint.clone())
            })
    }
    fn device_list(&self) -> Vec<SharedDevice> {
        let mut values = self
            .devices
            .lock()
            .map(|devices| {
                devices
                    .values()
                    .map(|d| d.public.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        values.sort_by(|a, b| a.connected_at.cmp(&b.connected_at));
        values
    }
    fn revoke(&self, fingerprint: &str) -> bool {
        self.devices
            .lock()
            .map(|mut devices| devices.remove(fingerprint).is_some())
            .unwrap_or(false)
    }
    fn pairing_details(&self) -> Result<(String, u64), String> {
        let pairing = self.pairing.lock().map_err(|e| e.to_string())?;
        Ok((pairing.token.clone(), pairing.expires_at))
    }
}

#[derive(Debug)]
enum PairError {
    Expired,
    InvalidDevice,
    DeviceLimit,
    Internal,
}

#[derive(Clone)]
struct ApiState {
    session: Arc<ShareSession>,
    root: PathBuf,
    tunnel_origin: Arc<Mutex<Option<String>>>,
    on_upload: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct ActiveShare {
    address: String,
    session: Arc<ShareSession>,
    tunnel: Option<Child>,
    shutdown: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

/// Owns a Tokio LAN server only while sharing is enabled by the desktop user.
#[derive(Default)]
pub struct LocalShare {
    active: Mutex<Option<ActiveShare>>,
}

impl LocalShare {
    pub async fn start(
        &self,
        root: &Path,
        on_upload: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<ShareStatus, String> {
        {
            let active = self.active.lock().map_err(|e| e.to_string())?;
            if let Some(current) = active.as_ref() {
                current.session.renew_pairing()?;
                return status_for(current);
            }
        }
        let std_listener = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|e| format!("Could not start local sharing: {e}"))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        let listener = TcpListener::from_std(std_listener).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let session = Arc::new(ShareSession::new()?);
        let tunnel_origin = Arc::new(Mutex::new(None));
        let api = build_router(ApiState {
            session: Arc::clone(&session),
            root: root.to_path_buf(),
            tunnel_origin: Arc::clone(&tunnel_origin),
            on_upload,
        });
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let worker = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                api.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
        });
        let (tunnel, public_url) =
            match start_quick_tunnel(&format!("http://127.0.0.1:{port}")).await {
                Ok(tunnel) => tunnel,
                Err(error) => {
                    let _ = shutdown_tx.send(());
                    worker.abort();
                    return Err(error);
                }
            };
        let public_origin = public_url.trim_end_matches('/').to_string();
        *tunnel_origin.lock().map_err(|e| e.to_string())? = Some(public_origin);
        let current = ActiveShare {
            address: format!("{}/", public_url.trim_end_matches('/')),
            session,
            tunnel: Some(tunnel),
            shutdown: Some(shutdown_tx),
            worker: Some(worker),
        };
        let status = status_for(&current)?;
        let mut active = self.active.lock().map_err(|e| e.to_string())?;
        if let Some(existing) = active.as_ref() {
            existing.session.renew_pairing()?;
            let existing_status = status_for(existing)?;
            let mut duplicate = current;
            stop_tunnel(&mut duplicate.tunnel);
            if let Some(shutdown) = duplicate.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(worker) = duplicate.worker.take() {
                worker.abort();
            }
            return Ok(existing_status);
        }
        *active = Some(current);
        Ok(status)
    }
    pub fn status(&self) -> Result<ShareStatus, String> {
        let active = self.active.lock().map_err(|e| e.to_string())?;
        match active.as_ref() {
            Some(share) => status_for(share),
            None => Ok(ShareStatus {
                active: false,
                url: None,
                qr_svg: None,
                pairing_expires_at: None,
                devices: Vec::new(),
            }),
        }
    }
    pub fn stop(&self) -> Result<(), String> {
        if let Some(mut share) = self.active.lock().map_err(|e| e.to_string())?.take() {
            stop_tunnel(&mut share.tunnel);
            if let Some(shutdown) = share.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(worker) = share.worker.take() {
                worker.abort();
            }
        }
        Ok(())
    }
    pub fn revoke(&self, fingerprint: &str) -> Result<bool, String> {
        let active = self.active.lock().map_err(|e| e.to_string())?;
        Ok(active
            .as_ref()
            .is_some_and(|share| share.session.revoke(fingerprint)))
    }
}

impl Drop for LocalShare {
    fn drop(&mut self) {
        if let Ok(active) = self.active.get_mut()
            && let Some(mut share) = active.take()
        {
            stop_tunnel(&mut share.tunnel);
            if let Some(shutdown) = share.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(worker) = share.worker.take() {
                worker.abort();
            }
        }
    }
}

fn stop_tunnel(tunnel: &mut Option<Child>) {
    if let Some(mut child) = tunnel.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

async fn start_quick_tunnel(local_url: &str) -> Result<(Child, String), String> {
    let executable = [
        PathBuf::from("/opt/homebrew/bin/cloudflared"),
        PathBuf::from("/usr/local/bin/cloudflared"),
        PathBuf::from("cloudflared"),
    ]
    .into_iter()
    .find(|path| path.is_absolute() && path.is_file())
    .unwrap_or_else(|| PathBuf::from("cloudflared"));
    let mut child = Command::new(&executable)
        .args([
            "tunnel",
            "--config",
            "/dev/null",
            "--no-autoupdate",
            "--url",
            local_url,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            format!("Could not launch cloudflared ({error}). Install it and retry.")
        })?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Could not read Cloudflare Tunnel startup output")?;
    let (url_tx, url_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        let mut sent_url = false;
        let mut public_url = None;
        let mut connected = false;
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if sent_url {
                continue;
            }
            if public_url.is_none()
                && let Some(url) = line.split_whitespace().find(|part| {
                    part.starts_with("https://") && part.contains(".trycloudflare.com")
                })
            {
                let url = url
                    .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && !".-:/".contains(ch));
                public_url = Some(url.trim_end_matches('/').to_string());
            }
            connected |= line.contains("Registered tunnel connection");
            if connected && let Some(url) = public_url.take() {
                sent_url = url_tx.send(url).is_ok();
            }
        }
    });
    let result = tokio::task::spawn_blocking(move || url_rx.recv_timeout(Duration::from_secs(30)))
        .await
        .map_err(|error| format!("Could not wait for Cloudflare Tunnel: {error}"))?;
    match result {
        Ok(url) => Ok((child, url)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!(
                "Cloudflare Tunnel did not provide a public URL ({error}). Check that cloudflared can connect to Cloudflare, then retry."
            ))
        }
    }
}

fn build_router(state: ApiState) -> Router {
    Router::new()
        .route("/", get(pwa_index))
        .route("/{*path}", get(pwa_asset))
        .route("/health", get(health))
        .route(
            "/api/pair",
            post(pair_device).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/api/voices", get(get_voices))
        .route("/api/voice/{id}", get(get_voice))
        .route(
            "/api/voice/upload",
            post(upload_voice).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .layer(DefaultBodyLimit::disable())
        .with_state(state)
}

fn status_for(share: &ActiveShare) -> Result<ShareStatus, String> {
    let (pair_token, expires_at) = share.session.pairing_details()?;
    let payload = format!("{}?pair={pair_token}", share.address);
    let qr_svg = QrCode::new(payload.as_bytes())
        .map_err(|e| format!("Could not create device pairing QR: {e}"))?
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .build();
    Ok(ShareStatus {
        active: true,
        url: Some(share.address.clone()),
        qr_svg: Some(qr_svg),
        pairing_expires_at: Some(expires_at),
        devices: share.session.device_list(),
    })
}

async fn pwa_index() -> Response {
    let Some(asset) = PwaAssets::get("index.html") else {
        return (
            StatusCode::NOT_FOUND,
            "PWA is not built. Run the Rust/WASM frontend build first.",
        )
            .into_response();
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(asset.data.into_owned()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn pwa_asset(RoutePath(path): RoutePath<String>) -> Response {
    let path = path.trim_start_matches('/');
    let Some(asset) = PwaAssets::get(path) else {
        return (StatusCode::NOT_FOUND, "PWA asset not found").into_response();
    };
    let content_type = mime_guess::from_path(path).first_or_octet_stream();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type.as_ref())
        .header(
            header::CACHE_CONTROL,
            if path == "sw.js" {
                "no-cache"
            } else {
                "public, max-age=3600"
            },
        )
        .body(Body::from(asset.data.into_owned()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn new_pair_window() -> Result<PairWindow, String> {
    Ok(PairWindow {
        token: random_hex_32()?,
        expires: Instant::now() + PAIR_WINDOW,
        expires_at: unix_now() + PAIR_WINDOW.as_secs(),
    })
}
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
fn random_hex_32() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("Secure random generation failed: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn decode_hex_32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut output = [0; 32];
    for (index, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        output[index] = (hex_digit(pair[0])? << 4) | hex_digit(pair[1])?;
    }
    Some(output)
}
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
fn clean_device_name(value: &str) -> String {
    let cleaned: String = value.chars().filter(|c| !c.is_control()).take(40).collect();
    if cleaned.trim().is_empty() {
        "Mobile device".into()
    } else {
        cleaned.trim().to_string()
    }
}
fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |diff, (x, y)| diff | (x ^ y))
        == 0
}
fn local_request(peer: SocketAddr, headers: &HeaderMap, state: &ApiState) -> bool {
    let local_peer = match peer.ip() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    if !local_peer {
        return false;
    }
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let local_origin = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| origin == format!("http://{host}"));
    let tunnel_origin = state
        .tunnel_origin
        .lock()
        .ok()
        .and_then(|origin| origin.clone());
    local_origin || tunnel_origin.as_deref() == Some(origin)
}
fn forbidden() -> Response {
    (StatusCode::FORBIDDEN, "This request origin is not allowed").into_response()
}
async fn health(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Response {
    if !local_request(peer, &headers, &state) {
        return forbidden();
    }
    (StatusCode::OK, "ok").into_response()
}
async fn pair_device(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(input): Json<PairRequest>,
) -> Response {
    if !local_request(peer, &headers, &state) {
        return forbidden();
    }
    match state.session.pair(input) {
        Ok(response) => Json(response).into_response(),
        Err(PairError::Expired) => (
            StatusCode::UNAUTHORIZED,
            "Pairing QR expired. Refresh it on desktop.",
        )
            .into_response(),
        Err(PairError::InvalidDevice) => {
            (StatusCode::BAD_REQUEST, "Invalid device identifier.").into_response()
        }
        Err(PairError::DeviceLimit) => (
            StatusCode::TOO_MANY_REQUESTS,
            "This share already has 16 paired devices.",
        )
            .into_response(),
        Err(PairError::Internal) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not pair this device.",
        )
            .into_response(),
    }
}
async fn get_voices(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Response {
    if !local_request(peer, &headers, &state) {
        return forbidden();
    }
    if state.session.authenticate(&headers).is_none() {
        return (StatusCode::UNAUTHORIZED, "Pair this device first.").into_response();
    }
    match voice_items(&state.root) {
        Ok(voices) => Json(voices).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}
async fn get_voice(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Response {
    if !local_request(peer, &headers, &state) {
        return forbidden();
    }
    if state.session.authenticate(&headers).is_none() {
        return (StatusCode::UNAUTHORIZED, "Pair this device first.").into_response();
    }
    match voice_path(&state.root, &id) {
        Ok(path) => match tokio::fs::File::open(path).await {
            Ok(file) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"))
                .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
                .body(Body::from_stream(ReaderStream::new(file)))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Err(_) => (StatusCode::NOT_FOUND, "Voiceover not found.").into_response(),
        },
        Err(_) => (StatusCode::NOT_FOUND, "Voiceover not found.").into_response(),
    }
}

async fn upload_voice(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !local_request(peer, &headers, &state) {
        return forbidden();
    }
    if state.session.authenticate(&headers).is_none() {
        return (StatusCode::UNAUTHORIZED, "Pair this device first.").into_response();
    }
    let title = headers
        .get("x-voice-title")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mobile Voiceover")
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect::<String>();
    let root = state.root.clone();
    let bytes = body.to_vec();
    match tokio::task::spawn_blocking(move || save_mobile_voice(&root, &title, &bytes)).await {
        Ok(Ok(item)) => {
            if let Some(cb) = &state.on_upload {
                cb();
            }
            (StatusCode::CREATED, Json(item)).into_response()
        }
        Ok(Err(err)) => (StatusCode::BAD_REQUEST, err).into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

fn save_mobile_voice(root: &Path, title: &str, wav_bytes: &[u8]) -> Result<VoiceItem, String> {
    let (samples, rate) = crate::audio::monitor::decode_wav(wav_bytes)?;
    if samples.is_empty() || !(8_000..=192_000).contains(&rate) {
        return Err("Unsupported mobile recording sample rate or empty audio".into());
    }
    let (_, singles_dir) = crate::project::ensure_workspace_dirs(root)?;
    let id = format!(
        "mobile_{}_{}",
        chrono::Utc::now().format("%Y%m%d_%H%M%S_%3f"),
        unix_now()
    );
    let filename = format!("{id}.wav");
    let raw_filename = format!("{id}_raw.wav");
    let proc_path = singles_dir.join(&filename);
    let raw_path = singles_dir.join(&raw_filename);

    let params = crate::dsp::chain::DspParams::default();
    let mut speech =
        crate::dsp::speech::Speech::new(rate, params).map_err(|e| e.to_string())?;
    let block_len = speech.output.len();
    let mut skip = speech.latency();
    let mut pending = 0usize;
    let mut processed = Vec::with_capacity(samples.len());
    for chunk in samples.chunks(block_len) {
        let mut block = vec![0.0_f32; block_len];
        block[..chunk.len()].copy_from_slice(chunk);
        speech.process(&block, params).map_err(|e| e.to_string())?;
        pending += chunk.len();
        let start = skip.min(block_len);
        skip -= start;
        let count = pending.min(block_len - start);
        processed.extend_from_slice(&speech.output[start..start + count]);
        pending -= count;
    }
    let zero = vec![0.0_f32; block_len];
    while pending > 0 {
        speech.process(&zero, params).map_err(|e| e.to_string())?;
        let start = skip.min(block_len);
        skip -= start;
        let count = pending.min(block_len - start);
        processed.extend_from_slice(&speech.output[start..start + count]);
        pending -= count;
    }

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let write_24bit = |path: &Path, data: &[f32]| -> Result<f32, String> {
        let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
        let mut peak = 0.0_f32;
        for &s in data {
            let clamped = s.clamp(-1.0, 1.0);
            peak = peak.max(clamped.abs());
            w.write_sample((clamped * 8_388_607.0).round() as i32)
                .map_err(|e| e.to_string())?;
        }
        w.finalize().map_err(|e| e.to_string())?;
        Ok(peak)
    };
    let peak = write_24bit(&proc_path, &processed)?;
    write_24bit(&raw_path, &samples)?;

    let duration_sec = processed.len() as f64 / f64::from(rate);
    let mut records = load_single_voiceovers(root)?;
    records.insert(
        0,
        SingleVoiceoverRecord {
            id: id.clone(),
            title: title.to_string(),
            filename: filename.clone(),
            path: proc_path.to_string_lossy().into_owned(),
            raw_backup_path: Some(raw_path.to_string_lossy().into_owned()),
            master: None,
            sample_rate: rate,
            bit_depth: 24,
            duration_sec,
            peak_dbfs: 20.0 * peak.max(1.0e-5).log10(),
            dropped_frames: 0,
            preset: params.preset_id,
            created_at: chrono::Utc::now().to_rfc3339(),
        },
    );
    crate::project::save_single_voiceovers(root, &records)?;
    Ok(VoiceItem {
        id: format!("single-{id}"),
        title: title.to_string(),
        file_name: filename,
        duration_sec,
    })
}
fn voice_items(root: &Path) -> Result<Vec<VoiceItem>, String> {
    let mut items = Vec::new();
    for project in list_projects(root)? {
        for chunk in project.chunks {
            items.push(VoiceItem {
                id: format!("project-{}-{}", project.slug, chunk.id),
                title: chunk.label,
                file_name: chunk.filename,
                duration_sec: chunk.duration_sec,
            });
        }
    }
    for voice in load_single_voiceovers(root)? {
        items.push(single_item(voice));
    }
    items.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(items)
}
fn single_item(voice: SingleVoiceoverRecord) -> VoiceItem {
    VoiceItem {
        id: format!("single-{}", voice.id),
        title: voice.title,
        file_name: voice.filename,
        duration_sec: voice.duration_sec,
    }
}
fn voice_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    if id.len() > 220
        || id
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '.' | '?' | '#'))
    {
        return Err("Invalid voiceover id".into());
    }
    if let Some(record_id) = id.strip_prefix("single-") {
        let voice = load_single_voiceovers(root)?
            .into_iter()
            .find(|v| v.id == record_id)
            .ok_or("Voiceover not found")?;
        return resolve_workspace_path(root, &voice.path);
    }
    let project_id = id.strip_prefix("project-").ok_or("Voiceover not found")?;
    for project in list_projects(root)? {
        let prefix = format!("{}-", project.slug);
        if let Some(chunk_id) = project_id.strip_prefix(&prefix)
            && let Some(chunk) = project.chunks.iter().find(|c| c.id == chunk_id)
        {
            return resolve_workspace_path(root, &chunk.path);
        }
    }
    Err("Voiceover not found".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_mobile_voice_processes_and_indexes_wav() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::new(&mut bytes, spec).unwrap();
        for i in 0..4800 {
            let s = (i as f32 * 0.02).sin() * 0.3;
            w.write_sample((s * 32_767.0) as i16).unwrap();
        }
        w.finalize().unwrap();
        let item = save_mobile_voice(dir.path(), "Phone Take", &bytes.into_inner()).unwrap();
        assert_eq!(item.title, "Phone Take");
        assert!((item.duration_sec - 0.1).abs() < 0.01);
        assert!(voice_path(dir.path(), &item.id).is_ok());
        let listed = load_single_voiceovers(dir.path()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Phone Take");
    }

    #[tokio::test]
    async fn http_upload_voice_accepts_wav_over_4kb_and_caps_pair_body() {
        let dir = tempfile::tempdir().unwrap();
        let session = Arc::new(ShareSession::new().unwrap());
        let (pair_token, _) = session.pairing_details().unwrap();
        let app = build_router(ApiState {
            session: Arc::clone(&session),
            root: dir.path().to_path_buf(),
            tunnel_origin: Arc::new(Mutex::new(None)),
            on_upload: None,
        });

        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let device_id = "ab".repeat(32);
        let pair_body = serde_json::json!({
            "pairToken": pair_token,
            "deviceId": device_id,
            "deviceName": "iPhone Safari",
        })
        .to_string();
        let pair_res = send_http(
            addr,
            "POST",
            "/api/pair",
            &[("Content-Type", "application/json")],
            pair_body.as_bytes(),
        )
        .await;
        assert_eq!(pair_res.0, 200, "pair failed: {}", String::from_utf8_lossy(&pair_res.1));
        let paired: serde_json::Value = serde_json::from_slice(&pair_res.1).unwrap();
        let token = paired["accessToken"].as_str().unwrap();

        // > 4,096 byte /api/pair request must still be rejected with 413.
        let big_pair = vec![b'x'; 8192];
        let big_pair_res = send_http(
            addr,
            "POST",
            "/api/pair",
            &[("Content-Type", "application/json")],
            &big_pair,
        )
        .await;
        assert_eq!(big_pair_res.0, 413);

        // Build a ~96 KB WAV (> 4,096 bytes) and upload via POST /api/voice/upload.
        let mut wav_cursor = std::io::Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(&mut wav_cursor, spec).unwrap();
        for i in 0..48_000 {
            let s = (i as f32 * 0.025).sin() * 0.25;
            writer.write_sample((s * 32_767.0) as i16).unwrap();
        }
        writer.finalize().unwrap();
        let wav_bytes = wav_cursor.into_inner();
        assert!(wav_bytes.len() > 90_000);

        let auth = format!("Bearer {token}");
        let upload_res = send_http(
            addr,
            "POST",
            "/api/voice/upload",
            &[
                ("Authorization", &auth),
                ("Content-Type", "audio/wav"),
                ("X-Voice-Title", "Live Mobile Take"),
            ],
            &wav_bytes,
        )
        .await;
        assert_eq!(
            upload_res.0,
            201,
            "upload failed: {}",
            String::from_utf8_lossy(&upload_res.1)
        );
        let item: serde_json::Value = serde_json::from_slice(&upload_res.1).unwrap();
        assert_eq!(item["title"], "Live Mobile Take");
        let listed = load_single_voiceovers(dir.path()).unwrap();
        assert_eq!(listed.len(), 1);
    }

    async fn send_http(
        addr: SocketAddr,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (u16, Vec<u8>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).await.unwrap();
        let split = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&resp[..split]);
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, resp[split + 4..].to_vec())
    }
}
