//! A small bounded trace ring for live-refresh events.
//!
//! Each event carries a short tag with a reload id, a generation, a stage and
//! a monotonic counter. The ring never stores error text, message bodies or
//! tokens, and it stays in memory unless a host opts into a trace file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// Schema version of the saved trace document.
pub const TRACE_SCHEMA: u32 = 1;
/// Number of recent events kept in memory for one session.
pub const TRACE_RING_CAP: usize = 64;
/// Upper bound for a trace document written to disk or returned by the route.
pub const TRACE_FILE_CAP_BYTES: usize = 4 * 1024;

/// One bounded trace entry. Only identifiers and static labels are stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    pub counter: u64,
    pub reload_id: u64,
    pub generation: u64,
    pub stage: String,
    pub event: String,
    pub tag: String,
}

impl TraceEvent {
    fn json_value(&self) -> Value {
        json!({
            "counter": self.counter,
            "reload_id": self.reload_id,
            "generation": self.generation,
            "stage": self.stage,
            "event": self.event,
            "tag": self.tag,
        })
    }
}

/// Format the short tag shared by client progress events, server log lines
/// and trace fixtures: `r<reload_id>:g<generation>:<stage>:<counter>`.
pub fn format_trace_tag(reload_id: u64, generation: u64, stage: &str, counter: u64) -> String {
    format!("r{reload_id}:g{generation}:{stage}:{counter}")
}

/// A bounded in-memory ring of the last [`TRACE_RING_CAP`] events.
#[derive(Debug)]
pub struct TraceRing {
    capacity: usize,
    next_counter: u64,
    events: VecDeque<TraceEvent>,
}

impl Default for TraceRing {
    fn default() -> Self {
        Self::new()
    }
}

impl TraceRing {
    pub fn new() -> Self {
        Self::with_capacity(TRACE_RING_CAP)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            next_counter: 0,
            events: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn events(&self) -> Vec<TraceEvent> {
        self.events.iter().cloned().collect()
    }

    pub fn last_tag(&self) -> Option<String> {
        self.events.back().map(|event| event.tag.clone())
    }

    pub fn latest_reload_id(&self) -> u64 {
        self.events.back().map(|event| event.reload_id).unwrap_or(0)
    }

    /// Record one event. The counter never resets and the oldest event is
    /// dropped once the ring is full.
    pub fn record(
        &mut self,
        reload_id: u64,
        generation: u64,
        stage: &str,
        event: &str,
    ) -> TraceEvent {
        self.next_counter = self.next_counter.saturating_add(1);
        let counter = self.next_counter;
        let stage = stage.to_string();
        let event = event.to_string();
        let tag = format_trace_tag(reload_id, generation, &stage, counter);
        let item = TraceEvent {
            counter,
            reload_id,
            generation,
            stage,
            event,
            tag,
        };
        if self.events.len() == self.capacity {
            self.events.pop_front();
        }
        self.events.push_back(item.clone());
        item
    }

    /// Serialize the ring as one JSON document, keeping the newest events that
    /// fit under `max_bytes`.
    pub fn snapshot_json_capped(&self, max_bytes: usize) -> String {
        let mut skip = 0;
        loop {
            let events: Vec<TraceEvent> = self.events.iter().skip(skip).cloned().collect();
            let values: Vec<Value> = events.iter().map(TraceEvent::json_value).collect();
            let text = json!({
                "schema": TRACE_SCHEMA,
                "capacity": self.capacity,
                "next_counter": self.next_counter,
                "events": values,
            })
            .to_string();
            if text.len() <= max_bytes || skip >= self.events.len() {
                return text;
            }
            skip += 1;
        }
    }

    /// Serialize within the standard trace-file cap.
    pub fn snapshot_json(&self) -> String {
        self.snapshot_json_capped(TRACE_FILE_CAP_BYTES)
    }
}

/// Derive the saved trace path with the reload id in the file name, for
/// example `trace.json` + reload 3 becomes `trace-r3.json`.
pub fn trace_file_with_reload_id(path: &Path, reload_id: u64) -> PathBuf {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("trace");
    let file = match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if !extension.is_empty() => {
            format!("{stem}-r{reload_id}.{extension}")
        }
        _ => format!("{stem}-r{reload_id}"),
    };
    match parent {
        Some(parent) => parent.join(file),
        None => PathBuf::from(file),
    }
}

/// Write the capped trace document to `path`. Returns the written JSON.
pub fn write_trace_file(
    ring: &TraceRing,
    path: &Path,
    max_bytes: usize,
) -> std::io::Result<String> {
    let body = ring.snapshot_json_capped(max_bytes);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, body.as_bytes())?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_last_capacity_events_in_counter_order() {
        let mut ring = TraceRing::with_capacity(4);
        for index in 1..=10u64 {
            ring.record(index, index * 10, "read", "status");
        }
        assert_eq!(ring.len(), 4);
        let events = ring.events();
        assert_eq!(
            events.iter().map(|event| event.counter).collect::<Vec<_>>(),
            vec![7, 8, 9, 10]
        );
        assert_eq!(events[0].generation, 70);
        assert_eq!(events[0].tag, "r7:g70:read:7");
        assert_eq!(events[3].tag, "r10:g100:read:10");
        assert!(events
            .windows(2)
            .all(|pair| pair[0].counter < pair[1].counter));
    }

    #[test]
    fn tags_carry_reload_generation_stage_and_counter() {
        let mut ring = TraceRing::new();
        let event = ring.record(3, 7, "transform", "change");
        assert_eq!(event.tag, "r3:g7:transform:1");
        assert_eq!(format_trace_tag(0, 12, "stream", 99), "r0:g12:stream:99");
        assert_eq!(ring.latest_reload_id(), 3);
        assert_eq!(
            trace_file_with_reload_id(Path::new(".iron/trace.json"), 3),
            PathBuf::from(".iron/trace-r3.json")
        );
        assert_eq!(
            trace_file_with_reload_id(Path::new("trace"), 0),
            PathBuf::from("trace-r0")
        );
        assert_eq!(
            trace_file_with_reload_id(Path::new(r"C:\work dir\trace.json"), 4),
            PathBuf::from(r"C:\work dir\trace-r4.json")
        );
    }

    #[test]
    fn the_capped_snapshot_keeps_the_newest_events_and_valid_json() {
        let mut ring = TraceRing::with_capacity(TRACE_RING_CAP);
        for index in 1..=TRACE_RING_CAP as u64 {
            ring.record(index, index, "markup-style", "style-change");
        }
        let full = ring.snapshot_json_capped(usize::MAX);
        assert!(
            full.len() > TRACE_FILE_CAP_BYTES,
            "full trace {} bytes",
            full.len()
        );
        let capped = ring.snapshot_json();
        assert!(
            capped.len() <= TRACE_FILE_CAP_BYTES,
            "capped trace {} bytes",
            capped.len()
        );
        let value: Value = serde_json::from_str(&capped).unwrap();
        assert_eq!(value["schema"], TRACE_SCHEMA);
        assert_eq!(value["capacity"], TRACE_RING_CAP);
        assert_eq!(value["next_counter"], TRACE_RING_CAP as u64);
        let events = value["events"].as_array().unwrap();
        assert!(!events.is_empty());
        assert!(events.len() < TRACE_RING_CAP);
        assert_eq!(events.last().unwrap()["counter"], TRACE_RING_CAP as u64);
        assert!(events.windows(2).all(|pair| {
            pair[0]["counter"].as_u64().unwrap() < pair[1]["counter"].as_u64().unwrap()
        }));
        assert!(!capped.contains("message"));
        assert!(!capped.contains("token"));
    }

    #[test]
    fn the_file_writer_applies_the_byte_cap() {
        let mut ring = TraceRing::with_capacity(TRACE_RING_CAP);
        for index in 1..=(TRACE_RING_CAP as u64 * 2) {
            ring.record(index, index, "markup-style", "style-change");
        }
        let path = std::env::temp_dir().join(format!(
            "hotreload-trace-test-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let body = write_trace_file(&ring, &path, TRACE_FILE_CAP_BYTES).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, body);
        assert!(written.len() <= TRACE_FILE_CAP_BYTES);
        let value: Value = serde_json::from_str(&written).unwrap();
        assert!(value["events"].as_array().unwrap().len() <= TRACE_RING_CAP);
        assert_eq!(value["next_counter"], TRACE_RING_CAP as u64 * 2);
    }
}
