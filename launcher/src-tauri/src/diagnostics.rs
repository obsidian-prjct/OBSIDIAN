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
const MAX_PIPELINE_BYTES: u64 = 8 * 1024 * 1024;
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
    pipeline: BufWriter<File>,
    events_bytes: u64,
    performance_bytes: u64,
    pipeline_bytes: u64,
    last_flush: Instant,
    events_full: bool,
    performance_full: bool,
    pipeline_full: bool,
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
        let pipeline_path = folder.join("pipeline.csv");
        let mut pipeline = BufWriter::new(OpenOptions::new().create_new(true).write(true).open(pipeline_path)?);
        const PIPELINE_HEADER: &[u8] = b"elapsed_ms,source,event,frame,wait_ms,wait_s,kind,render_targets,made_here,queue_depth,queued,draws,making,dt_ms,present_ms,prep_ms,pre_prep_ms,gpu_wait_ms,thin_wait_ms,pso_wait_ms,heapfeed_ms,workers,workers_held,logical_cores,ram_gib,avail_phys_mb,workers_making,workers_idle,title_threads_waiting,title_threads_making,pipelines_made,waits,listed,drawn_preloads,quad_mask_variants,without_stored_shader,target_sets,event_ms,details\n";
        events.write_all(b"{\"type\":\"session_started\",\"schemaVersion\":1}\n")?;
        performance.write_all(b"elapsed_ms,source,fps,frametime_ms\n")?;
        pipeline.write_all(PIPELINE_HEADER)?;

        prune_sessions(&root, &folder);

        Ok(Self {
            id,
            started: Instant::now(),
            events,
            performance,
            pipeline,
            events_bytes: 54,
            performance_bytes: 42,
            pipeline_bytes: PIPELINE_HEADER.len() as u64,
            last_flush: Instant::now(),
            events_full: false,
            performance_full: false,
            pipeline_full: false,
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

        if let Some(event) = pipeline_event(text) {
            if !self.pipeline_full {
                let row = pipeline_csv_row(elapsed_ms, source, event, text);
                if self.pipeline_bytes.saturating_add(row.len() as u64) <= MAX_PIPELINE_BYTES {
                    if self.pipeline.write_all(row.as_bytes()).is_ok() {
                        self.pipeline_bytes += row.len() as u64;
                    } else {
                        self.pipeline_full = true;
                    }
                } else {
                    self.pipeline_full = true;
                }
            }
        }

        if self.last_flush.elapsed().as_secs() >= 2 {
            let _ = self.events.flush();
            let _ = self.performance.flush();
            let _ = self.pipeline.flush();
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
            "pipelineTruncated": self.pipeline_full,
        });
        let _ = serde_json::to_writer(&mut self.events, &event);
        let _ = self.events.write_all(b"\n");
        let _ = self.events.flush();
        let _ = self.performance.flush();
        let _ = self.pipeline.flush();
        let _ = &self.id;
        let _ = &self.folder;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.events.flush();
        let _ = self.performance.flush();
        let _ = self.pipeline.flush();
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

/// Classifies high-value frame/pipeline events. The original log line is
/// retained in the details column so new fields can be parsed later.
fn pipeline_event(text: &str) -> Option<&'static str> {
    if text.contains("pipeline: stall on draw/dispatch") {
        Some("pipeline_stall")
    } else if text.contains("pipeline: a draw or dispatch is still waiting for it") {
        Some("pipeline_long_wait")
    } else if text.contains("pipelines: title threads waited for pipelines being made") {
        Some("pipeline_wait_episode_end")
    } else if text.contains("pipelines: title threads are waiting for pipelines being made") {
        Some("pipeline_wait_episode")
    } else if text.contains("pipelines: those of the title's creations in earlier runs are queued") {
        Some("preload_queue")
    } else if text.contains("host pipeline workers: started") {
        Some("worker_start")
    } else if text.contains("host pipeline workers: in-world concurrency cap") {
        Some("in_world_worker_cap")
    } else if text.contains("pipelines: startup queue drained, switching to steady workers") {
        Some("startup_queue_drained")
    } else if text.contains("pipelines: the title's render phases are built") {
        Some("render_phase_barrier")
    } else if text.contains("host pipelines: all made") {
        Some("pipeline_batch_drained")
    } else if text.contains("hitch: frame interval exceeded threshold") {
        Some("frame_hitch")
    } else {
        None
    }
}

/// Finds a whitespace-delimited tracing field such as frame=123 or
/// made_here=true. Values containing spaces remain available in details.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    text.split_whitespace()
        .find_map(|part| part.strip_prefix(&prefix))
        .map(|value| value.trim_matches('"').trim_end_matches(','))
}

fn csv_cell(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\"").replace('\r', " ").replace('\n', " "))
}

fn pipeline_csv_row(elapsed_ms: u128, source: &str, event: &str, text: &str) -> String {
    let queue_depth = field(text, "being_made").or_else(|| field(text, "still_being_made"));
    let keys = [
        Some(elapsed_ms.to_string()),
        Some(source.to_owned()),
        Some(event.to_owned()),
        field(text, "frame").map(str::to_owned).or_else(|| field(text, "first_frame").map(str::to_owned)),
        if event == "pipeline_stall" { field(text, "ms").map(str::to_owned) } else { None },
        if event == "pipeline_long_wait" || event == "pipeline_wait_episode_end" {
            field(text, "s").map(str::to_owned)
        } else {
            None
        },
        field(text, "kind").map(str::to_owned),
        field(text, "rts").map(str::to_owned),
        field(text, "made_here").map(str::to_owned),
        queue_depth.map(str::to_owned),
        field(text, "queued").map(str::to_owned),
        field(text, "draws").map(str::to_owned),
        field(text, "making").map(str::to_owned),
        field(text, "dt_ms").map(str::to_owned),
        field(text, "present_ms").map(str::to_owned),
        field(text, "prep_ms").map(str::to_owned),
        field(text, "pre_prep_ms").map(str::to_owned),
        field(text, "gpu_wait_ms").map(str::to_owned),
        field(text, "thin_wait_ms").map(str::to_owned),
        field(text, "pso_wait_ms").map(str::to_owned),
        field(text, "heapfeed_ms").map(str::to_owned),
        field(text, "workers").map(str::to_owned),
        field(text, "while_held").map(str::to_owned),
        field(text, "logical").map(str::to_owned),
        field(text, "ram_gib").map(str::to_owned),
        field(text, "avail_phys_mb").map(str::to_owned),
        field(text, "workers_making").map(str::to_owned),
        field(text, "workers_idle").map(str::to_owned),
        field(text, "title_threads_waiting").map(str::to_owned),
        field(text, "title_threads_making").map(str::to_owned),
        field(text, "pipelines_made_meanwhile").map(str::to_owned),
        field(text, "waits").map(str::to_owned).or_else(|| field(text, "waits_ended").map(str::to_owned)),
        field(text, "listed").map(str::to_owned),
        field(text, "drawn_preloads").map(str::to_owned),
        field(text, "quad_mask_variants").map(str::to_owned),
        field(text, "without_a_stored_shader").map(str::to_owned),
        field(text, "their_target_sets").map(str::to_owned),
        field(text, "event_ms").map(str::to_owned).or_else(|| field(text, "ms").map(str::to_owned)),
        Some(text.to_owned()),
    ];
    let mut row = keys.into_iter()
        .map(|value| csv_cell(value.as_deref().unwrap_or("")))
        .collect::<Vec<_>>()
        .join(",");
    row.push('\n');
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_pipeline_stalls_and_frame_hitches() {
        assert_eq!(
            pipeline_event("INFO ms=184 kind=graphics_no_depth pipeline: stall on draw/dispatch"),
            Some("pipeline_stall")
        );
        assert_eq!(
            pipeline_event("WARN dt_ms=90 draws=9000 hitch: frame interval exceeded threshold"),
            Some("frame_hitch")
        );
        assert_eq!(pipeline_event("ordinary game log"), None);
    }

    #[test]
    fn extracts_fields_and_quotes_csv_details() {
        let line = "INFO ms=184 frame=3751 made_here=true being_made=214";
        assert_eq!(field(line, "ms"), Some("184"));
        assert_eq!(field(line, "frame"), Some("3751"));
        assert_eq!(field(line, "made_here"), Some("true"));
        assert_eq!(field(line, "absent"), None);
        assert_eq!(csv_cell("a,\"b\""), "\"a,\"\"b\"\"\"");
    }
}
