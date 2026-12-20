//! OBSIDIAN Diagnostic System: bounded, local-only per-game-session telemetry.
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::Serialize;

const MAX_EVENTS_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PERFORMANCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SESSIONS: usize = 8;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemInfo {
    schema_version: u32,
    session_id: String,
    started_unix_ms: u128,
    process_id: u32,
    hardware: crate::hardware::Hardware,
}

pub(crate) struct Session {
    id: String,
    started: Instant,
    events: BufWriter<File>,
    performance: BufWriter<File>,
    events_bytes: u64,
    performance_bytes: u64,
    last_flush: Instant,
    events_full: bool,
    performance_full: bool,
    folder: PathBuf,
}

impl Session {
    pub(crate) fn start(data_dir: &Path, process_id: u32) -> Result<Self> {
        let root = data_dir.join("7952987A").join("diagnostics").join("sessions");
        fs::create_dir_all(&root).with_context(|| format!("Creating {}", root.display()))?;
        let started_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let id = format!("session_{started_unix_ms}_{process_id}");
        let folder = root.join(&id);
        fs::create_dir(&folder).with_context(|| format!("Creating {}", folder.display()))?;

        let info = SystemInfo {
            schema_version: 1,
            session_id: id.clone(),
            started_unix_ms,
            process_id,
            hardware: crate::hardware::detect(),
        };
        let mut info_file = File::create(folder.join("system-info.json"))?;
        serde_json::to_writer_pretty(&mut info_file, &info)?;
        info_file.write_all(b"\n")?;
        info_file.sync_all()?;

        let events_path = folder.join("events.jsonl");
        let mut events = BufWriter::new(OpenOptions::new().create_new(true).write(true).open(events_path)?);
        let performance_path = folder.join("performance.csv");
        let mut performance = BufWriter::new(OpenOptions::new().create_new(true).write(true).open(performance_path)?);
        events.write_all(b"{\"type\":\"session_started\",\"schemaVersion\":1}\n")?;
        performance.write_all(b"elapsed_ms,source,fps,frametime_ms\n")?;

        prune_sessions(&root, &folder);

        Ok(Self {
            id,
            started: Instant::now(),
            events,
            performance,
            events_bytes: 54,
            performance_bytes: 42,
            last_flush: Instant::now(),
            events_full: false,
            performance_full: false,
            folder,
        })
    }

    pub(crate) fn record(&mut self, source: &str, text: &str) {
        let elapsed_ms = self.started.elapsed().as_millis();
        if !self.events_full {
            let event = serde_json::json!({
                "elapsedMs": elapsed_ms,
                "source": source,
                "text": text,
            });
            let mut line = Vec::new();
            if serde_json::to_writer(&mut line, &event).is_ok() {
                line.push(b'\n');
                if self.events_bytes.saturating_add(line.len() as u64) <= MAX_EVENTS_BYTES {
                    if self.events.write_all(&line).is_ok() {
                        self.events_bytes += line.len() as u64;
                    } else {
                        self.events_full = true;
                    }
                } else {
                    self.events_full = true;
                }
            }
        }

        if let Some((fps, frame_ms)) = parse_frame_metrics(text) {
            if !self.performance_full {
                let row = format!("{elapsed_ms},{source},{fps:.3},{frame_ms:.3}\n");
                if self.performance_bytes.saturating_add(row.len() as u64) <= MAX_PERFORMANCE_BYTES {
                    if self.performance.write_all(row.as_bytes()).is_ok() {
                        self.performance_bytes += row.len() as u64;
                    } else {
                        self.performance_full = true;
                    }
                } else {
                    self.performance_full = true;
                }
            }
        }

        if self.last_flush.elapsed().as_secs() >= 2 {
            let _ = self.events.flush();
            let _ = self.performance.flush();
            self.last_flush = Instant::now();
        }
    }

    pub(crate) fn finish(&mut self, exit_code: Option<i32>) {
        let event = serde_json::json!({
            "type": "session_finished",
            "elapsedMs": self.started.elapsed().as_millis(),
            "exitCode": exit_code,
            "eventsTruncated": self.events_full,
            "performanceTruncated": self.performance_full,
        });
        let _ = serde_json::to_writer(&mut self.events, &event);
        let _ = self.events.write_all(b"\n");
        let _ = self.events.flush();
        let _ = self.performance.flush();
        let _ = &self.id;
        let _ = &self.folder;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.events.flush();
        let _ = self.performance.flush();
    }
}

fn prune_sessions(root: &Path, current: &Path) {
    let mut sessions: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with("session_") && path != current && entry.file_type().ok()?.is_dir())
                .then(|| {
                    let modified = entry.metadata().and_then(|m| m.modified()).ok();
                    (path, modified)
                })
        })
        .collect();
    sessions.sort_by_key(|(_, modified)| *modified);
    let keep_old = MAX_SESSIONS.saturating_sub(1);
    let remove = sessions.len().saturating_sub(keep_old);
    for (path, _) in sessions.into_iter().take(remove) {
        let _ = fs::remove_dir_all(path);
    }
}

fn parse_frame_metrics(text: &str) -> Option<(f64, f64)> {
    if let Some(start) = text.find("times between presents over ") {
        let tail = &text[start + "times between presents over ".len()..];
        let frames: f64 = tail.split_once(" frames")?.0.trim().parse().ok()?;
        let interval = text.split_once("total interval ")?.1
            .split_once(" us")?.0.trim().parse::<f64>().ok()?;
        if frames > 0.0 && interval > 0.0 {
            let frame_ms = interval / frames / 1000.0;
            return Some((1000.0 / frame_ms, frame_ms));
        }
    }
    let lower = text.to_ascii_lowercase();
    let fps_end = lower.find("fps")?;
    let before = &lower[..fps_end];
    let fps_start = before.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |i| i + 1);
    let fps = before[fps_start..].trim().parse::<f64>().ok()?;
    let frame_at = lower.find("ms/frame")?;
    let before_ms = &lower[..frame_at];
    let ms_start = before_ms.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |i| i + 1);
    let frame_ms = before_ms[ms_start..].trim().parse::<f64>().ok()?;
    (fps.is_finite() && frame_ms.is_finite() && fps > 0.0 && frame_ms > 0.0)
        .then_some((fps, frame_ms))
}
