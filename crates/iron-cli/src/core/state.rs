//! The live core state that `iron dev` shares with the read-only MCP bridge.

use std::path::{Path, PathBuf};

use iron_up::Program;
use serde_json::{json, Value};

use super::{
    concepts_json, history_file, revision_of, sha256_hex, snapshot_is_valid, Refusal, SyncReport,
};

/// How many synced revisions the history keeps.
pub const HISTORY_LIMIT: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastSync {
    pub ok: bool,
    pub source: String,
    pub runtime_changed: bool,
    pub superseded_views: Vec<String>,
}

/// One kept revision: the canonical UP bytes and the hashes the snapshot file
/// is checked against when it is loaded or restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub revision: String,
    pub sha256: String,
    pub app_up: String,
}

/// Load the kept snapshots from `.iron/core-history/`. A file whose bytes do
/// not hash to its file name is removed; files past `HISTORY_LIMIT` are
/// removed, keeping the newest by file modification time.
fn load_history(root: &Path) -> Vec<HistoryEntry> {
    let Ok(entries) = std::fs::read_dir(root.join(super::HISTORY_REL)) else {
        return Vec::new();
    };
    let mut kept: Vec<(std::time::SystemTime, HistoryEntry)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(revision) = name.strip_suffix(".up") else {
            continue;
        };
        let text = std::fs::read_to_string(&path).ok();
        let Some(text) = text.filter(|text| snapshot_is_valid(text, revision)) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        kept.push((
            modified,
            HistoryEntry {
                revision: revision.to_string(),
                sha256: sha256_hex(&text),
                app_up: text,
            },
        ));
    }
    kept.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.revision.cmp(&right.1.revision))
    });
    let mut history = Vec::new();
    for (index, (_, entry)) in kept.into_iter().enumerate() {
        if index < HISTORY_LIMIT {
            history.push(entry);
        } else {
            let _ = std::fs::remove_file(history_file(root, &entry.revision));
        }
    }
    history
}

/// True when the snapshot file for `revision` exists and its bytes hash to
/// that revision, so `iron core restore` can use it.
fn snapshot_matches(root: &Path, revision: &str) -> bool {
    std::fs::read_to_string(history_file(root, revision))
        .map(|text| snapshot_is_valid(&text, revision))
        .unwrap_or(false)
}

/// What `iron dev` knows about the core: the last good tree, the last attempt,
/// the kept revisions and which revision is actually serving.
#[derive(Debug, Clone, Default)]
pub struct CoreState {
    root: PathBuf,
    present: bool,
    revision: Option<String>,
    sha256: Option<String>,
    views: Vec<Value>,
    concepts: Option<Value>,
    program: Option<Program>,
    last_sync: Option<LastSync>,
    error: Option<Refusal>,
    serving_generation: Option<u64>,
    serving_revision: Option<String>,
    history: Vec<HistoryEntry>,
    graduated: Option<super::Graduation>,
}

impl CoreState {
    /// Build the state for the app at `root` and load the kept revision
    /// snapshots from `.iron/core-history/`, newest first by file modification
    /// time. History lists exactly the revisions `iron core restore` can use.
    pub fn new(root: &Path) -> Self {
        let mut state = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };
        state.history = load_history(root);
        state.graduated = super::graduated(root);
        // A graduated app keeps core/app.up as an archived source of truth.
        // Load it read-only so `get_core_state`, `get_core_openapi` and the
        // history's `current` marker stay valid while `iron dev` serves the
        // hand-written Rust files.
        if state.graduated.is_some() {
            // `iron core restore` refuses after graduation, so history lists
            // no revisions; the archived tree still feeds revision and concepts.
            state.history.clear();
            if let Ok(text) = std::fs::read_to_string(root.join(super::CANONICAL_REL)) {
                if let Ok(program) = iron_up::parse(iron_up::Language::Up, &text) {
                    state.revision = Some(revision_of(&text));
                    state.sha256 = Some(sha256_hex(&text));
                    state.concepts = Some(concepts_json(&program));
                    state.program = Some(program);
                }
            }
        }
        state
    }

    pub fn present(&self) -> bool {
        self.present || self.graduated.is_some()
    }

    #[allow(dead_code)]
    pub fn graduated(&self) -> Option<&super::Graduation> {
        self.graduated.as_ref()
    }

    /// The last good tree, used by the read-only OpenAPI tool.
    pub fn program(&self) -> Option<&Program> {
        self.program.as_ref()
    }

    /// Remove snapshot files that are no longer in the history.
    fn prune_history(&self) {
        let Ok(entries) = std::fs::read_dir(self.root.join(super::HISTORY_REL)) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(revision) = name.strip_suffix(".up") else {
                continue;
            };
            if !self.history.iter().any(|kept| kept.revision == revision) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Save a successful sync. The last good concepts stay until replaced.
    ///
    /// `adopt_runtime` says the running child (if any) already serves the new
    /// revision: the sync did not change the runtime and no rebuild is
    /// pending. Nothing is adopted unless a child is serving and it served the
    /// previous good revision, and never when the sync changed the runtime.
    ///
    /// The canonical UP bytes are written to `.iron/core-history/<revision>.up`
    /// and the revision moves to the front of the history. A failed snapshot
    /// write never fails the sync: a revision that is not yet in history is
    /// then not listed, and a revision that was already kept stays listed only
    /// when its snapshot file still exists with the matching bytes. Every
    /// listed revision is then one `iron core restore` can use.
    pub fn record_synced(&mut self, report: &SyncReport, adopt_runtime: bool) {
        let was_serving_current =
            self.serving_generation.is_some() && self.serving_revision == self.revision;
        self.present = true;
        self.revision = Some(report.revision.clone());
        self.sha256 = Some(report.sha256.clone());
        self.views = report
            .views
            .iter()
            .map(|(path, language)| json!({ "path": path, "language": language }))
            .collect();
        self.concepts = Some(concepts_json(&report.program));
        self.program = Some(report.program.clone());
        self.last_sync = Some(LastSync {
            ok: true,
            source: report.source.clone(),
            runtime_changed: report.runtime_changed,
            superseded_views: report.superseded_views.clone(),
        });
        self.error = None;
        if adopt_runtime && !report.runtime_changed && was_serving_current {
            self.serving_revision = self.revision.clone();
        }
        let entry = HistoryEntry {
            revision: report.revision.clone(),
            sha256: report.sha256.clone(),
            app_up: report.app_up.clone(),
        };
        let already_kept = self
            .history
            .iter()
            .any(|kept| kept.revision == entry.revision);
        let persisted = std::fs::create_dir_all(self.root.join(super::HISTORY_REL)).is_ok()
            && std::fs::write(
                history_file(&self.root, &entry.revision),
                entry.app_up.as_bytes(),
            )
            .is_ok();
        let keep = persisted || (already_kept && snapshot_matches(&self.root, &entry.revision));
        self.history.retain(|kept| kept.revision != entry.revision);
        if keep {
            self.history.insert(0, entry);
            self.history.truncate(HISTORY_LIMIT);
        }
        self.prune_history();
    }

    /// Save a refusal. The revision, concepts, history and serving state stay.
    pub fn record_refused(&mut self, refusal: &Refusal) {
        self.present = true;
        self.last_sync = Some(LastSync {
            ok: false,
            source: refusal.file.clone(),
            runtime_changed: false,
            superseded_views: Vec::new(),
        });
        self.error = Some(refusal.clone());
    }

    /// A new child that was built from the current revision is serving.
    pub fn mark_serving(&mut self, generation: u64) {
        self.serving_generation = Some(generation);
        self.serving_revision = self.revision.clone();
    }

    /// The refusal text for `get_errors`, with the file and line suffix.
    pub fn error_display(&self) -> Option<String> {
        self.error.as_ref().map(Refusal::display)
    }

    pub fn in_sync(&self) -> bool {
        self.error.is_none() && self.revision.is_some() && self.serving_revision == self.revision
    }

    /// The document returned by the `get_core_state` MCP tool.
    pub fn to_json(&self) -> Value {
        let history: Vec<Value> = self
            .history
            .iter()
            .map(|entry| {
                json!({
                    "revision": entry.revision,
                    "sha256": entry.sha256,
                    "current": self.revision.as_deref() == Some(entry.revision.as_str()),
                })
            })
            .collect();
        json!({
            "revision": self.revision,
            "serving": {
                "generation": self.serving_generation,
                "revision": self.serving_revision,
                "in_sync": self.in_sync(),
            },
            "canonical": { "path": super::CANONICAL_REL, "sha256": self.sha256 },
            "views": self.views,
            "generated": super::GENERATED_LIST,
            "ownership": if self.graduated.is_some() {
                "hand-written"
            } else {
                "generated"
            },
            "graduated": self.graduated.as_ref().map(super::Graduation::to_json),
            "concepts": self.concepts,
            "history": history,
            "last_sync": self.last_sync.as_ref().map(|sync| json!({
                "ok": sync.ok,
                "source": sync.source,
                "runtime_changed": sync.runtime_changed,
                "superseded_views": sync.superseded_views,
            })),
            "error": self.error.as_ref().map(Refusal::to_json),
        })
    }
}
