use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::dsp::chain::PresetId;

const MANIFEST_FILE: &str = "project.json";
const LINKED_PROJECTS_FILE: &str = ".linked_projects.json";
const SINGLES_INDEX_FILE: &str = "voiceovers.json";
const MAX_SLUG_LEN: usize = 96;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub id: String,
    pub index: u32,
    pub label: String,
    pub filename: String,
    pub path: String,
    pub raw_backup_path: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub master: Option<crate::mastering::Summary>,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_sec: f64,
    pub peak_dbfs: f32,
    /// Number of audio frames that could not be persisted (ring-buffer overflow).
    #[serde(default)]
    pub dropped_frames: u64,
    pub preset: PresetId,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectManifest {
    pub slug: String,
    pub name: String,
    pub folder_path: String,
    pub created_at: String,
    pub updated_at: String,
    pub next_chunk_index: u32,
    pub chunks: Vec<ChunkRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleVoiceoverRecord {
    pub id: String,
    pub title: String,
    pub filename: String,
    pub path: String,
    pub raw_backup_path: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub master: Option<crate::mastering::Summary>,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_sec: f64,
    pub peak_dbfs: f32,
    /// Number of audio frames that could not be persisted (ring-buffer overflow).
    #[serde(default)]
    pub dropped_frames: u64,
    pub preset: PresetId,
    pub created_at: String,
}

pub fn default_workspace_root() -> PathBuf {
    let base = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("DeepVoiceStudio")
}

pub fn ensure_workspace_dirs(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    if !root.is_absolute() {
        return Err(format!(
            "Workspace root must be an absolute path: {}",
            root.display()
        ));
    }
    let projects_dir = root.join("Projects");
    let singles_dir = root.join("SingleVoiceovers");
    fs::create_dir_all(&projects_dir).map_err(|e| format!("Failed to create Projects dir: {e}"))?;
    fs::create_dir_all(&singles_dir)
        .map_err(|e| format!("Failed to create SingleVoiceovers dir: {e}"))?;
    Ok((projects_dir, singles_dir))
}

pub fn slugify(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_SLUG_LEN));
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            // Every other character is a word boundary: punctuation and path
            // separators must never glue two words together
            // ("../../etc/passwd" -> "etc-passwd").
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-').to_string();
    if trimmed.is_empty() {
        format!("take-{}", Utc::now().format("%Y%m%d-%H%M%S"))
    } else {
        trimmed
    }
}

/// Slugs are directory names: reject anything that could escape the workspace
/// or be interpreted as a path (`..`, `/`, `\`, drive letters, NUL).
fn is_valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_SLUG_LEN
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn validate_slug(slug: &str) -> Result<(), String> {
    if is_valid_slug(slug) {
        Ok(())
    } else {
        Err(format!("Invalid project id: {slug:?}"))
    }
}

fn linked_projects_path(root: &Path) -> PathBuf {
    root.join("Projects").join(LINKED_PROJECTS_FILE)
}

fn load_linked_projects(root: &Path) -> std::collections::BTreeMap<String, PathBuf> {
    let path = linked_projects_path(root);
    if !path.is_file() {
        return std::collections::BTreeMap::new();
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_linked_projects(
    root: &Path,
    map: &std::collections::BTreeMap<String, PathBuf>,
) -> Result<(), String> {
    let json = serde_json::to_string_pretty(map)
        .map_err(|e| format!("Serialize linked projects failed: {e}"))?;
    write_json_atomic(&linked_projects_path(root), &json)
}

fn project_dir(root: &Path, slug: &str) -> Result<PathBuf, String> {
    validate_slug(slug)?;
    if let Some(custom) = load_linked_projects(root).get(slug)
        && custom.is_absolute()
    {
        return Ok(custom.clone());
    }
    Ok(root.join("Projects").join(slug))
}

/// Atomically replaces `path` with `json` (write temp file, fsync, rename).
/// A crash can never leave a truncated manifest behind.
fn write_json_atomic(path: &Path, json: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Missing parent directory for {}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("Invalid file path: {}", path.display()))?;
    let tmp = parent.join(format!(".{file_name}.tmp"));

    let write_result = File::create(&tmp).and_then(|mut file| {
        file.write_all(json.as_bytes())?;
        file.sync_all()
    });
    if let Err(err) = write_result {
        if let Err(cleanup) = fs::remove_file(&tmp) {
            eprintln!(
                "[project] failed to remove temp file {}: {cleanup}",
                tmp.display()
            );
        }
        return Err(format!("Write {} failed: {err}", path.display()));
    }

    fs::rename(&tmp, path).map_err(|e| {
        if let Err(cleanup) = fs::remove_file(&tmp) {
            eprintln!(
                "[project] failed to remove temp file {}: {cleanup}",
                tmp.display()
            );
        }
        format!("Atomic replace of {} failed: {e}", path.display())
    })
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path, what: &str) -> Result<T, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("Read {} failed: {e}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|e| format!("Parse {} ({}) failed: {e}", what, path.display()))
}

/// A recorded file is only ever deleted if it truly lives inside its own
/// workspace folder. Symlinks pointing outside are refused.
fn remove_audio_file(allowed_dir: &Path, stored_path: &str) -> Result<(), String> {
    let path = Path::new(stored_path);
    if !path.exists() {
        return Ok(()); // already gone: idempotent
    }
    let allowed = allowed_dir
        .canonicalize()
        .map_err(|e| format!("Cannot resolve {}: {e}", allowed_dir.display()))?;
    let target = path
        .canonicalize()
        .map_err(|e| format!("Cannot resolve {}: {e}", path.display()))?;
    if !target.starts_with(&allowed) {
        return Err(format!(
            "Refusing to delete {} outside {}",
            target.display(),
            allowed.display()
        ));
    }
    fs::remove_file(&target).map_err(|e| format!("Delete {} failed: {e}", target.display()))
}

/// Resolves a path supplied by the webview (playback / "show in folder") and
/// refuses anything outside the workspace, so the IPC bridge can never be used
/// to read or reveal arbitrary files on the machine.
pub fn resolve_workspace_path(root: &Path, stored: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(stored);
    let resolved = candidate
        .canonicalize()
        .map_err(|e| format!("File not found ({}): {e}", candidate.display()))?;
    let allowed = root
        .canonicalize()
        .map_err(|e| format!("Workspace root unavailable ({}): {e}", root.display()))?;
    if resolved == allowed || resolved.starts_with(&allowed) {
        return Ok(resolved);
    }
    for custom in load_linked_projects(root).values() {
        if let Ok(linked) = custom.canonicalize()
            && (resolved == linked || resolved.starts_with(&linked))
        {
            return Ok(resolved);
        }
    }
    Err(format!(
        "Refusing to access {} outside the workspace",
        resolved.display()
    ))
}

/// Keeps playback working after a workspace folder has been moved/renamed by
/// repairing absolute paths from the record's own directory + filename.
fn repair_audio_path(dir: &Path, stored: &str, filename: &str) -> String {
    if Path::new(stored).is_file() {
        return stored.to_string();
    }
    let safe_name = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(filename);
    let candidate = dir.join(safe_name);
    if candidate.is_file() {
        return candidate.to_string_lossy().into_owned();
    }
    stored.to_string()
}

pub fn create_project(root: &Path, name: &str) -> Result<ProjectManifest, String> {
    create_project_in(root, name, None)
}

pub fn create_project_in(
    root: &Path,
    name: &str,
    custom_parent: Option<&Path>,
) -> Result<ProjectManifest, String> {
    let (projects_dir, _) = ensure_workspace_dirs(root)?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Project name cannot be empty.".to_string());
    }
    let parent = match custom_parent {
        Some(p) => {
            if !p.is_absolute() {
                return Err("Project folder must be an absolute path.".to_string());
            }
            p.to_path_buf()
        }
        None => projects_dir.clone(),
    };
    let mut linked = load_linked_projects(root);

    let base_slug = slugify(trimmed);
    let mut slug = base_slug.clone();
    let mut suffix = 2_u32;
    loop {
        let taken = project_dir(root, &slug)?.exists()
            || parent.join(&slug).exists()
            || linked.contains_key(&slug);
        if !taken {
            break;
        }
        // Keep the derived name inside the slug limit: `base-2` of a 96-char
        // base would be rejected as an invalid project id.
        let tag = format!("-{suffix}");
        let max_base = MAX_SLUG_LEN.saturating_sub(tag.len());
        let trimmed_base = base_slug.trim_end_matches('-');
        let head = &trimmed_base[..max_base.min(trimmed_base.len())];
        slug = format!("{}{}", head.trim_end_matches('-'), tag);
        suffix += 1;
        if suffix > 10_000 {
            return Err("Too many projects with that name.".to_string());
        }
    }

    let folder = parent.join(&slug);
    fs::create_dir_all(&folder).map_err(|e| format!("Failed to create project folder: {e}"))?;
    if custom_parent.is_some() {
        linked.insert(slug.clone(), folder.clone());
        save_linked_projects(root, &linked)?;
    }

    let now = Utc::now().to_rfc3339();
    let manifest = ProjectManifest {
        slug,
        name: trimmed.to_string(),
        folder_path: folder.to_string_lossy().to_string(),
        created_at: now.clone(),
        updated_at: now,
        next_chunk_index: 1,
        chunks: Vec::new(),
    };
    save_project_manifest(root, &manifest)?;
    Ok(manifest)
}

pub fn save_project_manifest(root: &Path, manifest: &ProjectManifest) -> Result<(), String> {
    // Never trust `folder_path` from disk: derive it from the validated slug.
    let dir = project_dir(root, &manifest.slug)?;
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|e| format!("Serialize project.json failed: {e}"))?;
    write_json_atomic(&dir.join(MANIFEST_FILE), &json)
}

pub fn load_project_manifest(root: &Path, slug: &str) -> Result<ProjectManifest, String> {
    let dir = project_dir(root, slug)?;
    let mut manifest: ProjectManifest = read_json(&dir.join(MANIFEST_FILE), "project.json")?;

    manifest.slug = slug.to_string();
    manifest.folder_path = dir.to_string_lossy().to_string();
    for chunk in &mut manifest.chunks {
        chunk.path = repair_audio_path(&dir, &chunk.path, &chunk.filename);
        chunk.master = crate::mastering::saved(&chunk.path, &chunk.id);
        if let Some(raw) = chunk.raw_backup_path.as_mut() {
            *raw = repair_audio_path(&dir, raw, &chunk.filename);
        }
    }
    Ok(manifest)
}

pub fn list_projects(root: &Path) -> Result<Vec<ProjectManifest>, String> {
    let (projects_dir, _) = ensure_workspace_dirs(root)?;
    let mut projects = Vec::new();
    let entries = fs::read_dir(&projects_dir).map_err(|e| format!("List projects failed: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("List projects failed: {e}"))?;
        let manifest_path = entry.path().join(MANIFEST_FILE);
        if !manifest_path.is_file() {
            continue;
        }
        match read_json::<ProjectManifest>(&manifest_path, "project.json") {
            Ok(mut manifest) => {
                // Heal the derived fields so a moved workspace still works.
                if let Some(slug) = entry.file_name().to_str()
                    && is_valid_slug(slug)
                {
                    manifest.slug = slug.to_string();
                    manifest.folder_path = entry.path().to_string_lossy().to_string();
                }
                for chunk in &mut manifest.chunks {
                    chunk.path = repair_audio_path(&entry.path(), &chunk.path, &chunk.filename);
                    chunk.master = crate::mastering::saved(&chunk.path, &chunk.id);
                }
                projects.push(manifest);
            }
            // Never silently drop the *record*: report it, keep the rest usable.
            Err(err) => eprintln!("[project] skipping unreadable project: {err}"),
        }
    }
    for (slug, dir) in load_linked_projects(root) {
        if projects.iter().any(|p| p.slug == slug) {
            continue;
        }
        let manifest_path = dir.join(MANIFEST_FILE);
        if !manifest_path.is_file() {
            continue;
        }
        if let Ok(mut manifest) = read_json::<ProjectManifest>(&manifest_path, "project.json") {
            manifest.slug = slug;
            manifest.folder_path = dir.to_string_lossy().to_string();
            for chunk in &mut manifest.chunks {
                chunk.path = repair_audio_path(&dir, &chunk.path, &chunk.filename);
                chunk.master = crate::mastering::saved(&chunk.path, &chunk.id);
            }
            projects.push(manifest);
        }
    }
    projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(projects)
}

pub fn delete_chunk(root: &Path, slug: &str, chunk_id: &str) -> Result<ProjectManifest, String> {
    let mut manifest = load_project_manifest(root, slug)?;
    let dir = project_dir(root, slug)?;
    let Some(pos) = manifest.chunks.iter().position(|c| c.id == chunk_id) else {
        return Err("Chunk not found.".to_string());
    };
    let removed = manifest.chunks.remove(pos);

    // Manifest first: it is the source of truth. A crash between the two steps
    // leaves a harmless orphan file, never a record pointing at a deleted file.
    manifest.updated_at = Utc::now().to_rfc3339();
    save_project_manifest(root, &manifest)?;

    remove_audio_file(&dir, &removed.path)?;
    if removed.master.is_some() {
        let (master, report) = crate::mastering::paths(Path::new(&removed.path));
        remove_audio_file(&dir, &master.to_string_lossy())?;
        remove_audio_file(&dir, &report.to_string_lossy())?;
    }
    if let Some(raw) = removed.raw_backup_path.as_deref() {
        remove_audio_file(&dir, raw)?;
    }
    Ok(manifest)
}

pub fn load_single_voiceovers(root: &Path) -> Result<Vec<SingleVoiceoverRecord>, String> {
    let (_, singles_dir) = ensure_workspace_dirs(root)?;
    let idx_path = singles_dir.join(SINGLES_INDEX_FILE);
    if !idx_path.is_file() {
        return Ok(Vec::new());
    }
    // A corrupt index is an error, never an empty list: returning empty here
    // would let the next save silently erase every existing voiceover.
    let mut items: Vec<SingleVoiceoverRecord> = read_json(&idx_path, "voiceovers.json")?;

    for item in &mut items {
        item.path = repair_audio_path(&singles_dir, &item.path, &item.filename);
        item.master = crate::mastering::saved(&item.path, &item.id);
        if let Some(raw) = item.raw_backup_path.as_mut() {
            *raw = repair_audio_path(&singles_dir, raw, &item.filename);
        }
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(items)
}

pub fn save_single_voiceovers(
    root: &Path,
    records: &[SingleVoiceoverRecord],
) -> Result<(), String> {
    let (_, singles_dir) = ensure_workspace_dirs(root)?;
    let json = serde_json::to_string_pretty(records)
        .map_err(|e| format!("Serialize voiceovers.json failed: {e}"))?;
    write_json_atomic(&singles_dir.join(SINGLES_INDEX_FILE), &json)
}

pub fn delete_single_voiceover(
    root: &Path,
    record_id: &str,
) -> Result<Vec<SingleVoiceoverRecord>, String> {
    let (_, singles_dir) = ensure_workspace_dirs(root)?;
    let mut records = load_single_voiceovers(root)?;
    let Some(pos) = records.iter().position(|r| r.id == record_id) else {
        return Ok(records);
    };
    let removed = records.remove(pos);

    // Manifest first (source of truth), then the audio files.
    save_single_voiceovers(root, &records)?;

    remove_audio_file(&singles_dir, &removed.path)?;
    if removed.master.is_some() {
        let (master, report) = crate::mastering::paths(Path::new(&removed.path));
        remove_audio_file(&singles_dir, &master.to_string_lossy())?;
        remove_audio_file(&singles_dir, &report.to_string_lossy())?;
    }
    if let Some(raw) = removed.raw_backup_path.as_deref() {
        remove_audio_file(&singles_dir, raw)?;
    }
    Ok(records)
}

/// Opens a folder or highlights a file in the native OS file manager.
pub fn open_folder_native(path: &Path) -> Result<(), String> {
    let target = if path.is_file() {
        match path.parent() {
            Some(parent) => parent,
            None => path,
        }
    } else {
        path
    };
    if !target.exists() {
        return Err(format!("Path does not exist: {}", target.display()));
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open Finder: {e}"))?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open file manager: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dvs-project-test-{tag}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp root");
        dir
    }

    #[test]
    fn slugify_strips_path_metacharacters() {
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd");
        assert_eq!(slugify("Hello World!"), "hello-world");
        let fallback = slugify("   ");
        assert!(
            fallback.starts_with("take-") && fallback.len() > "take-".len(),
            "blank names need a unique take-* slug, got {fallback:?}"
        );
        assert!(!slugify("C:\\Windows\\System32").contains('\\'));
        assert!(!slugify(&"a".repeat(500)).is_empty());
        assert!(slugify(&"x".repeat(500)).len() <= MAX_SLUG_LEN);
    }

    #[test]
    fn invalid_slugs_are_rejected() {
        let root = temp_root("slug");
        for bad in ["..", "../evil", "a/b", "A", "", "a\\b", "-lead", "trail-"] {
            assert!(
                load_project_manifest(&root, bad).is_err(),
                "slug {bad:?} must be rejected"
            );
        }
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn atomic_manifest_write_and_round_trip() {
        let root = temp_root("atomic");
        let project = create_project(&root, "My Project").expect("create");
        assert_eq!(project.slug, "my-project");

        let mut manifest = load_project_manifest(&root, &project.slug).expect("load");
        manifest.chunks.push(ChunkRecord {
            id: "rec-1".into(),
            index: 1,
            label: "Take 1".into(),
            filename: "chunk_001.wav".into(),
            path: project.folder_path.clone() + "/chunk_001.wav",
            raw_backup_path: None,
            master: None,
            sample_rate: 48_000,
            bit_depth: 24,
            duration_sec: 1.5,
            peak_dbfs: -3.0,
            dropped_frames: 0,
            preset: PresetId::DeepBroadcast,
            created_at: Utc::now().to_rfc3339(),
        });
        save_project_manifest(&root, &manifest).expect("save");

        let reloaded = load_project_manifest(&root, &project.slug).expect("reload");
        assert_eq!(reloaded.chunks.len(), 1);
        assert_eq!(reloaded.folder_path, project.folder_path);
        assert!(!root.join("Projects/.project.json.tmp").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn corrupt_index_is_an_error_not_an_empty_list() {
        let root = temp_root("corrupt");
        let (_, singles) = ensure_workspace_dirs(&root).expect("dirs");
        fs::write(singles.join(SINGLES_INDEX_FILE), "{ not json").expect("write");
        assert!(load_single_voiceovers(&root).is_err());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn missing_audio_never_prunes_metadata() {
        let root = temp_root("prune");
        let (_, singles) = ensure_workspace_dirs(&root).expect("dirs");
        let records = vec![SingleVoiceoverRecord {
            id: "rec-keep".into(),
            title: "Keep".into(),
            filename: "gone.wav".into(),
            path: singles.join("gone.wav").to_string_lossy().into_owned(),
            raw_backup_path: None,
            master: None,
            sample_rate: 48_000,
            bit_depth: 24,
            duration_sec: 1.0,
            peak_dbfs: -6.0,
            dropped_frames: 0,
            preset: PresetId::DeepBroadcast,
            created_at: Utc::now().to_rfc3339(),
        }];
        save_single_voiceovers(&root, &records).expect("save");
        let loaded = load_single_voiceovers(&root).expect("load");
        assert_eq!(
            loaded.len(),
            1,
            "temporarily missing audio must keep its record"
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn delete_refuses_files_outside_the_project() {
        let root = temp_root("escape");
        let project = create_project(&root, "Escape").expect("create");
        let outside = temp_root("outside").join("do-not-delete.txt");
        fs::write(&outside, "precious").expect("write outside");

        let mut manifest = load_project_manifest(&root, &project.slug).expect("load");
        manifest.chunks.push(ChunkRecord {
            id: "rec-evil".into(),
            index: 1,
            label: "Evil".into(),
            filename: "chunk_001.wav".into(),
            path: outside.to_string_lossy().into_owned(),
            raw_backup_path: None,
            master: None,
            sample_rate: 48_000,
            bit_depth: 24,
            duration_sec: 1.0,
            peak_dbfs: 0.0,
            dropped_frames: 0,
            preset: PresetId::DeepBroadcast,
            created_at: Utc::now().to_rfc3339(),
        });
        save_project_manifest(&root, &manifest).expect("save");

        let err = delete_chunk(&root, &project.slug, "rec-evil").expect_err("must refuse");
        assert!(err.contains("Refusing to delete"), "got: {err}");
        assert!(outside.is_file(), "outside file must survive");
        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(outside.parent().expect("parent")).ok();
    }

    #[test]
    fn custom_folder_project_creates_and_resolves_in_chosen_dir() {
        let root = temp_root("custom-root");
        let chosen_parent = temp_root("custom-chosen");
        ensure_workspace_dirs(&root).expect("dirs");

        let manifest =
            create_project_in(&root, "My Custom Show", Some(&chosen_parent)).expect("create_in");
        let expected_dir = chosen_parent.join(&manifest.slug);
        assert!(expected_dir.join("project.json").is_file());
        assert!(!root.join("Projects").join(&manifest.slug).exists());

        let resolved = project_dir(&root, &manifest.slug).expect("resolve linked");
        assert_eq!(
            fs::canonicalize(&resolved).expect("canon resolved"),
            fs::canonicalize(&expected_dir).expect("canon expected")
        );

        let projects = list_projects(&root).expect("list");
        assert!(projects.iter().any(|p| p.slug == manifest.slug));

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(chosen_parent).ok();
    }
}
