//! Building a worker `cdylib` with cargo.
//!
//! This is deliberately a development tool: it spawns cargo, asks for JSON
//! artifacts and returns the dynamic library cargo produced. It does not run
//! a watcher loop; [`Watcher`](crate::Watcher) supplies change detection and
//! the host decides when to call [`CargoBuilder::build`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

/// Whether cargo builds the development or release profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// `cargo build`'s `dev` profile.
    #[default]
    Dev,
    /// `cargo build --release`.
    Release,
}

/// A cargo build failed, or produced no loadable cdylib.
#[derive(Debug)]
pub struct BuildError {
    message: String,
}

impl BuildError {
    fn new(message: impl Into<String>) -> BuildError {
        BuildError {
            message: message.into(),
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BuildError {}

/// Pull the human-readable compiler diagnostics out of cargo's JSON stream.
///
/// `--message-format=json` puts diagnostics on stdout; stderr has only the
/// summary. The overlay needs the rendered error, not the summary.
fn render_diagnostics(stdout: &[u8]) -> Option<String> {
    let mut errors = String::new();
    let mut all = String::new();
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("reason").and_then(|reason| reason.as_str()) != Some("compiler-message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let Some(text) = message
            .get("rendered")
            .and_then(|rendered| rendered.as_str())
        else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        all.push_str(text);
        if message.get("level").and_then(|level| level.as_str()) == Some("error") {
            errors.push_str(text);
        }
    }
    let rendered = if errors.trim().is_empty() {
        all.trim()
    } else {
        errors.trim()
    };
    if rendered.is_empty() {
        None
    } else {
        Some(rendered.to_string())
    }
}

/// Build one workspace package as a `cdylib`.
#[derive(Clone, Debug)]
pub struct CargoBuilder {
    manifest_path: PathBuf,
    package: String,
    profile: Profile,
    features: Vec<String>,
}

impl CargoBuilder {
    /// Build `package` from `manifest_path`.
    ///
    /// `manifest_path` should point at the worker's `Cargo.toml`. The package
    /// must declare `[lib] crate-type = ["cdylib"]`; the error message says so
    /// when cargo produces no dynamic library.
    pub fn new(manifest_path: impl Into<PathBuf>, package: impl Into<String>) -> CargoBuilder {
        CargoBuilder {
            manifest_path: manifest_path.into(),
            package: package.into(),
            profile: Profile::Dev,
            features: Vec::new(),
        }
    }

    /// Select the release profile.
    pub fn profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    /// Enable Cargo features on the worker build.
    pub fn features(mut self, features: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.features = features.into_iter().map(Into::into).collect();
        self
    }

    /// The manifest this builder uses.
    pub fn manifest_path(&self) -> &Path {
        &self.manifest_path
    }

    /// The package this builder uses.
    pub fn package(&self) -> &str {
        &self.package
    }

    /// Run cargo and return the built dynamic library.
    ///
    /// The library path is the one cargo reported, not a guessed
    /// `target/debug/lib…` path. That keeps custom target directories and
    /// platform naming working without duplicating cargo's rules.
    pub fn build(&self) -> Result<PathBuf, BuildError> {
        if !self.manifest_path.is_file() {
            return Err(BuildError::new(format!(
                "worker manifest {} does not exist",
                self.manifest_path.display()
            )));
        }
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = Command::new(cargo);
        command
            .arg("build")
            .arg("--manifest-path")
            .arg(&self.manifest_path)
            .arg("--package")
            .arg(&self.package)
            .arg("--lib")
            .arg("--message-format=json")
            .arg("--color=never");
        if self.profile == Profile::Release {
            command.arg("--release");
        }
        if !self.features.is_empty() {
            command.arg("--features").arg(self.features.join(","));
        }

        let output = command.output().map_err(|error| {
            BuildError::new(format!("could not run cargo for {}: {error}", self.package))
        })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let diagnostics = render_diagnostics(&output.stdout);
            let detail = diagnostics.as_deref().unwrap_or_else(|| stderr.trim());
            return Err(BuildError::new(if detail.is_empty() {
                format!("cargo build failed ({})", output.status)
            } else {
                format!("cargo build failed ({}):\n{detail}", output.status)
            }));
        }

        let artifact = find_artifact(&output.stdout, &self.package).ok_or_else(|| {
            BuildError::new(format!(
                "cargo built {}, but reported no cdylib; add \
                 [lib] crate-type = [\"cdylib\"] to {}",
                self.package,
                self.manifest_path.display()
            ))
        })?;
        if !artifact.is_file() {
            return Err(BuildError::new(format!(
                "cargo reported {} but it is not a file",
                artifact.display()
            )));
        }
        Ok(artifact)
    }
}

#[derive(Debug, Deserialize)]
struct ArtifactMessage {
    reason: String,
    #[serde(default)]
    package_id: String,
    #[serde(default)]
    target: Option<ArtifactTarget>,
    #[serde(default)]
    filenames: Vec<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct ArtifactTarget {
    #[serde(default)]
    kind: Vec<String>,
    #[serde(default)]
    name: String,
}

fn find_artifact(stdout: &[u8], package: &str) -> Option<PathBuf> {
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_slice::<ArtifactMessage>(line) else {
            continue;
        };
        if message.reason != "compiler-artifact" {
            continue;
        }
        let Some(target) = &message.target else {
            continue;
        };
        if !target.kind.iter().any(|kind| kind == "cdylib") {
            continue;
        }
        // Cargo's package id has two path forms: `...#name@version` and
        // `...#version`. In the second form the target name is the only
        // package identity in the message; normalize Cargo's hyphen/underscore
        // convention so a `my-worker` package's `my_worker` lib matches.
        let target_matches = target.name.replace('-', "_") == package.replace('-', "_");
        if !package_matches(&message.package_id, package) && !target_matches {
            continue;
        }
        if let Some(path) = message.filenames.into_iter().find(|path| {
            path.extension()
                .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
        }) {
            return Some(path);
        }
    }
    None
}

/// Cargo's package id is either `source#name@version`, `source#version`, or
/// `name version (source)` (older). This helper extracts the name when it is
/// present; `find_artifact` also compares the normalized target name for the
/// version-only form. A dependency can produce a cdylib too, so neither check
/// may be omitted.
fn package_matches(package_id: &str, package: &str) -> bool {
    let name = package_id
        .rsplit_once('#')
        .map(|(_, fragment)| fragment.split('@').next().unwrap_or(fragment))
        .or_else(|| package_id.split_whitespace().next())
        .unwrap_or_default();
    name == package
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_are_rendered_from_cargo_json() {
        let message = serde_json::json!({
            "reason": "compiler-message",
            "message": {"level": "error", "rendered": "error[E0425]: cannot find value `x`\n"}
        });
        let warning = serde_json::json!({
            "reason": "compiler-message",
            "message": {"level": "warning", "rendered": "warning: unused variable `y`\n"}
        });
        let other = serde_json::json!({"reason": "build-finished", "success": false});
        let stdout = format!("{warning}\n{message}\n{other}\n");
        assert_eq!(
            render_diagnostics(stdout.as_bytes()).as_deref(),
            Some("error[E0425]: cannot find value `x`")
        );
        assert_eq!(render_diagnostics(b"not json\n"), None);
    }

    #[test]
    fn a_cdylib_artifact_is_found_among_diagnostics() {
        let extension = std::env::consts::DLL_EXTENSION;
        let artifact = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "\n{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#guest@0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{artifact}\"]}}\n{{\"reason\":\"build-finished\",\"success\":true}}\n"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(artifact))
        );
    }

    #[test]
    fn a_dependency_cdylib_is_not_selected() {
        let extension = std::env::consts::DLL_EXTENSION;
        let wrong = format!("/tmp/libdependency.{extension}");
        let right = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/dependency#dependency@1.0.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"dependency\"}},\"filenames\":[\"{wrong}\"]}}\n\
             {{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#guest@0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{right}\"]}}"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(right))
        );
    }

    #[test]
    fn a_version_only_package_id_uses_the_target_name() {
        let extension = std::env::consts::DLL_EXTENSION;
        let artifact = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{artifact}\"]}}"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(artifact))
        );
    }

    #[test]
    fn a_binary_artifact_is_not_mistaken_for_a_cdylib() {
        let stdout = br#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"guest"},"filenames":["/tmp/guest"]}"#;
        assert_eq!(find_artifact(stdout, "guest"), None);
    }

    #[test]
    fn malformed_cargo_lines_are_ignored() {
        assert_eq!(find_artifact(b"not json\n\n", "guest"), None);
    }

    #[test]
    fn a_missing_manifest_fails_before_spawning_cargo() {
        let builder = CargoBuilder::new("/definitely/missing/Cargo.toml", "guest");
        let error = builder.build().unwrap_err().to_string();
        assert!(error.contains("does not exist"));
    }
}
