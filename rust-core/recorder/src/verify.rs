//! Integrity verification, crash recovery and session management.

use crate::container::{Chunk, ChunkKind, ContainerReader};
use crate::fmp4;
use crate::manifest::{FileRecord, Manifest, SessionStatus, StreamRecord, MARKER, SUMS};
use crate::session::{hash_file, relative, seal_session};
use crate::{RecorderError, StreamInfo, StreamKey};
use sb_protocol::SequenceTracker;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileProblem {
    pub path: String,
    pub problem: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VerifyReport {
    pub files_checked: u32,
    pub records_checked: u64,
    pub problems: Vec<FileProblem>,
}

impl VerifyReport {
    pub fn is_intact(&self) -> bool {
        self.problems.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub name: String,
    pub bytes: u64,
    /// `Err` describes why the manifest is unreadable.
    pub manifest: Result<Manifest, String>,
}

pub(crate) fn session_path(root: &Path, name: &str) -> Result<PathBuf, RecorderError> {
    // Names come from the UI: accept only what the recorder itself generates.
    let ok = name.strip_prefix("session_").is_some_and(|r| {
        r.split_once('_').is_some_and(|(y, n)| {
            [y, n].iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
    });
    ok.then(|| root.join(name)).ok_or(RecorderError::InvalidSession)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            walk(&e.path(), out)?;
        } else {
            out.push(e.path());
        }
    }
    Ok(())
}

/// Newest first.
pub fn list_sessions(root: &Path) -> Result<Vec<SessionSummary>, RecorderError> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for e in entries.flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_owned) else { continue };
        let Ok(dir) = session_path(root, &name) else { continue };
        let mut files = Vec::new();
        walk(&dir, &mut files)?;
        let bytes = files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
        out.push(SessionSummary { name, bytes, manifest: Manifest::load(&dir).map_err(|e| e.to_string()) });
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(out)
}

pub fn delete_session(root: &Path, name: &str, active: Option<&str>) -> Result<(), RecorderError> {
    let dir = session_path(root, name)?;
    if active == Some(name) {
        return Err(RecorderError::InUse);
    }
    Ok(std::fs::remove_dir_all(dir)?)
}

/// Check every checksum and decode every chunk. This detects accidental
/// damage; it is not proof against someone who can also rewrite the checksums.
pub fn verify_session(root: &Path, name: &str) -> Result<VerifyReport, RecorderError> {
    let dir = session_path(root, name)?;
    let mut r = VerifyReport::default();
    let mut bad = |path: &str, problem: String| r.problems.push(FileProblem { path: path.into(), problem });
    if dir.join(MARKER).exists() {
        bad(MARKER, "session was not finalized; run recovery".into());
        return Ok(r);
    }
    let sums = std::fs::read_to_string(dir.join(SUMS))?;
    let mut listed = std::collections::BTreeSet::new();
    for line in sums.lines() {
        let Some((want, path)) = line.split_once("  ") else {
            bad(SUMS, "malformed line".into());
            continue;
        };
        if path.split('/').any(|c| c == ".." || c.is_empty()) {
            bad(SUMS, "path escapes the session".into());
            continue;
        }
        listed.insert(path.to_owned());
        r.files_checked += 1;
        match hash_file(&dir.join(path)) {
            Err(e) => bad(path, e.to_string()),
            Ok((_, got)) if got != want => bad(path, "checksum mismatch".into()),
            Ok(_) if path.ends_with(".sbr") => match count_records(&dir.join(path)) {
                Ok(n) => r.records_checked += n,
                Err(e) => bad(path, e.to_string()),
            },
            Ok(_) if path.ends_with(".mp4") => {
                let mut f = File::open(dir.join(path))?;
                let len = f.metadata()?.len();
                if fmp4::intact_prefix(&mut f)? != Some(len) {
                    bad(path, "incomplete MP4 structure".into());
                }
            }
            Ok(_) => {}
        }
    }
    match Manifest::load(&dir) {
        Err(e) => bad(crate::manifest::MANIFEST, e.to_string()),
        Ok(m) => {
            for f in m.streams.iter().flat_map(|s| &s.files) {
                if !listed.contains(&f.path) {
                    bad(&f.path, "listed in the manifest but has no checksum".into());
                }
            }
        }
    }
    Ok(r)
}

fn count_records(path: &Path) -> Result<u64, RecorderError> {
    let mut c = ContainerReader::open(BufReader::new(File::open(path)?))?;
    let mut n = 0;
    while let Some(ch) = c.next_chunk()? {
        n += check_chunk(&ch)?.len() as u64;
    }
    Ok(n)
}

/// Decode a chunk fully and return its (sequence, timestamp) pairs.
fn check_chunk(c: &Chunk) -> Result<Vec<(u64, u64)>, RecorderError> {
    let v: Vec<_> = match c.kind {
        ChunkKind::Samples => c.decode_samples()?.samples().iter().map(|s| (s.sequence, s.timestamp_ns)).collect(),
        ChunkKind::Frames => c.decode_frames()?.iter().map(|f| (f.sequence, f.timestamp_ns)).collect(),
        ChunkKind::Sound => c.decode_sound().map(|_| vec![(c.first_sequence, c.first_timestamp_ns)])?,
    };
    if v.len() != c.count as usize {
        return Err(RecorderError::Corrupt("chunk record count"));
    }
    Ok(v)
}

/// Repair every session whose writer died. Damaged tails are moved to
/// `recovery/`, never deleted. `active` names a session to leave alone.
pub fn recover_sessions(root: &Path, active: Option<&str>) -> Result<Vec<String>, RecorderError> {
    let mut done = Vec::new();
    for s in list_sessions(root)? {
        let dir = root.join(&s.name);
        if dir.join(MARKER).exists() && active != Some(&s.name) {
            recover_one(&dir)?;
            done.push(s.name);
        }
    }
    Ok(done)
}

fn truncate_keeping_tail(dir: &Path, path: &Path, keep: u64) -> Result<Option<u64>, RecorderError> {
    let mut f = OpenOptions::new().read(true).write(true).open(path)?;
    let len = f.metadata()?.len();
    if keep >= len {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(keep))?;
    let name = relative(dir, path).replace('/', "_");
    let mut tail = File::create(dir.join("recovery").join(format!("{name}.tail")))?;
    std::io::copy(&mut f.by_ref().take(len - keep), &mut tail)?;
    tail.sync_all()?;
    f.set_len(keep)?;
    f.sync_all()?;
    Ok(Some(len - keep))
}

fn recover_one(dir: &Path) -> Result<(), RecorderError> {
    let mut m = Manifest::load(dir)?;
    let mut files = Vec::new();
    walk(dir, &mut files)?;
    files.sort();
    let mut notes = vec!["session was interrupted and has been recovered".to_owned()];
    let mut sums = Vec::new();
    let mut streams: BTreeMap<StreamKey, StreamRecord> = BTreeMap::new();
    let mut videos = Vec::new();

    for path in files {
        let rel = relative(dir, &path);
        if !(rel.starts_with("devices/") || rel.starts_with("indexes/")) {
            continue;
        }
        if rel.ends_with(".mp4") {
            videos.push(path);
            continue;
        }
        if !rel.ends_with(".sbr") {
            continue;
        }
        let mut c = match ContainerReader::open(BufReader::new(File::open(&path)?)) {
            Ok(c) => c,
            Err(e) => {
                // Not even the header survived: nothing usable, keep the bytes.
                let to = dir.join("recovery").join(rel.replace('/', "_"));
                std::fs::rename(&path, to)?;
                notes.push(format!("{rel}: unusable ({e}), moved to recovery/"));
                continue;
            }
        };
        let info: StreamInfo = serde_json::from_value(c.meta["stream"].clone())?;
        let (mut seen, mut pairs_first, mut last_ts, mut n) = (SequenceTracker::default(), None, 0u64, 0u64);
        loop {
            let before = c.valid_len();
            match c.next_chunk().and_then(|x| x.map(|x| check_chunk(&x)).transpose()) {
                Ok(None) => break,
                Ok(Some(pairs)) => {
                    for (s, t) in pairs {
                        seen.observe(s);
                        pairs_first.get_or_insert((s, t));
                        last_ts = last_ts.max(t);
                        n += 1;
                    }
                }
                Err(e) => {
                    if let Some(cut) = truncate_keeping_tail(dir, &path, before)? {
                        notes.push(format!("{rel}: {e}; {cut} bytes moved to recovery/"));
                    }
                    break;
                }
            }
        }
        let (bytes, sha256) = hash_file(&path)?;
        let file = FileRecord { path: rel, bytes, sha256 };
        sums.push(file.clone());
        let video = info.is_video();
        streams.insert(info.key, StreamRecord {
            format: if video { "mp4" } else { "sbr" }.into(),
            format_version: info.container_version().into(),
            files: if video { vec![] } else { vec![file] },
            records: n,
            first_sequence: pairs_first.map(|p| p.0),
            last_sequence: seen.highest(),
            first_timestamp_ns: pairs_first.map(|p| p.1),
            last_timestamp_ns: pairs_first.map(|_| last_ts),
            missing: seen.missing(),
            dropped: 0,
            skipped_before_keyframe: 0,
            error: None,
            info,
        });
    }
    for path in videos {
        let rel = relative(dir, &path);
        let keep = fmp4::intact_prefix(&mut File::open(&path)?)?;
        let owner = streams.values_mut().find(|s| {
            s.info.is_video()
                && rel.starts_with(&format!("{}/{}_", crate::session::stream_dir(&s.info), crate::session::stream_file_stem(&s.info)))
        });
        match keep {
            Some(k) => {
                if let Some(cut) = truncate_keeping_tail(dir, &path, k)? {
                    notes.push(format!("{rel}: incomplete last fragment, {cut} bytes moved to recovery/"));
                }
            }
            None => {
                // A classic MP4 without its index (interrupted MediaMuxer).
                notes.push(format!("{rel}: no movie header; this segment is not playable"));
                if let Some(o) = owner {
                    o.error = Some(format!("{rel} is not playable"));
                }
                std::fs::rename(&path, dir.join("recovery").join(rel.replace('/', "_")))?;
                continue;
            }
        }
        let (bytes, sha256) = hash_file(&path)?;
        let file = FileRecord { path: rel, bytes, sha256 };
        sums.push(file.clone());
        if let Some(o) = owner {
            o.files.push(file);
        }
    }
    m.streams = streams.into_values().collect();
    m.status = SessionStatus::Recovered;
    m.notes.extend(notes);
    seal_session(dir, &m, sums)
}
