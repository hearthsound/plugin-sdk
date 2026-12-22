//! Shared validation used by `hsplugin check`.
//!
//! Validation runs in five passes: the manifest schema, the plugin API
//! version, the nested configuration schemas, compilation of the component, and
//! the component rules. Every pass appends to the same error list so a broken
//! plugin reports all of its problems at once.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::component;
use crate::manifest::Manifest;

/// The manifest schema, embedded at build time.
const MANIFEST_SCHEMA: &str = include_str!("../../../schema/manifest.schema.json");

/// A manifest and component that passed every check.
#[derive(Debug)]
pub struct Checked {
    manifest: Manifest,
    manifest_bytes: Vec<u8>,
    manifest_dir: PathBuf,
    wasm: PathBuf,
}

impl Checked {
    /// Returns the validated manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Returns the exact bytes of the manifest file, as read from disk.
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    /// Returns the directory the manifest lives in.
    pub fn manifest_dir(&self) -> &Path {
        &self.manifest_dir
    }

    /// Returns the path of the validated component.
    pub fn wasm(&self) -> &Path {
        &self.wasm
    }

    /// Returns the one-line summary printed on success.
    ///
    /// The summary is `<id> <version> (provides <layers>)`.
    pub fn summary(&self) -> String {
        format!(
            "{} {} (provides {})",
            self.manifest.id(),
            self.manifest.version(),
            self.manifest.provides().join(", ")
        )
    }
}

/// Validates a manifest and its component.
///
/// # Parameters
///
/// - `manifest_path`: path to the plugin's `manifest.json`.
/// - `wasm`: path to the component; when absent it is derived from the
///   manifest's directory and the cargo release output.
///
/// # Errors
///
/// Returns every problem found, as display-ready strings without the `error: `
/// prefix.
pub fn run(manifest_path: &Path, wasm: Option<&Path>) -> Result<Checked, Vec<String>> {
    let mut errors = Vec::new();

    let bytes = match std::fs::read(manifest_path) {
        Ok(bytes) => bytes,
        Err(error) => return Err(vec![format!("{}: {error}", manifest_path.display())]),
    };

    let manifest = match Manifest::parse(&bytes) {
        Ok(manifest) => manifest,
        Err(error) => return Err(vec![error]),
    };

    check_schema(manifest.value(), &mut errors);
    check_api(manifest.value(), &mut errors);
    check_config_schemas(manifest.value(), &mut errors);
    check_generated_playlists(manifest.value(), &mut errors);

    let wasm_path = match wasm {
        Some(path) => path.to_path_buf(),
        None => match resolve_wasm(manifest_path) {
            Ok(path) => path,
            Err(error) => {
                errors.push(error);
                return Err(errors);
            }
        },
    };

    let engine = wasmtime::Engine::default();
    match wasmtime::component::Component::from_file(&engine, &wasm_path) {
        Ok(compiled) => {
            component::check(&engine, &compiled, manifest.value(), &mut errors);
        }
        Err(error) => errors.push(format!("{}: {error:#}", wasm_path.display())),
    }

    if errors.is_empty() {
        Ok(Checked {
            manifest,
            manifest_bytes: bytes,
            manifest_dir: manifest_path
                .parent()
                .unwrap_or(Path::new("."))
                .to_path_buf(),
            wasm: wasm_path,
        })
    } else {
        Err(errors)
    }
}

/// Validates the manifest against the embedded draft-07 schema.
fn check_schema(instance: &Value, errors: &mut Vec<String>) {
    let schema: Value = match serde_json::from_str(MANIFEST_SCHEMA) {
        Ok(schema) => schema,
        Err(error) => {
            errors.push(format!("embedded manifest schema is not JSON: {error}"));
            return;
        }
    };
    let validator = match jsonschema::draft7::new(&schema) {
        Ok(validator) => validator,
        Err(error) => {
            errors.push(format!("embedded manifest schema is invalid: {error}"));
            return;
        }
    };
    for error in validator.iter_errors(instance) {
        errors.push(format!(
            "manifest {}: {error}",
            pointer(&error.instance_path().to_string())
        ));
    }
}

/// Checks the plugin API version against the one this tool supports.
fn check_api(instance: &Value, errors: &mut Vec<String>) {
    if let Some(api) = instance.get("api").and_then(Value::as_str)
        && api != component::supported_api()
    {
        errors.push(format!(
            "manifest /api: unsupported api `{api}`, expected `{}`",
            component::supported_api()
        ));
    }
}

/// Compiles every non-null configuration schema as a draft-07 schema.
fn check_config_schemas(instance: &Value, errors: &mut Vec<String>) {
    for section in ["server", "user"] {
        let Some(entry) = instance
            .get("config")
            .and_then(|config| config.get(section))
        else {
            continue;
        };
        if entry.is_null() {
            continue;
        }
        let Some(schema) = entry.get("schema") else {
            continue;
        };
        if let Err(error) = jsonschema::draft7::new(schema) {
            errors.push(format!("manifest /config/{section}/schema: {error}"));
        }
    }
}

/// Checks the `generatedPlaylists` section's cross-field rules.
///
/// The embedded JSON Schema covers the shape and value sets. This pass checks
/// that `default` names one of an explicit `frequencies` list and that a
/// plugin declaring the section requires a server version that understands
/// it.
///
/// # Parameters
///
/// - `instance`: the parsed manifest.
/// - `errors`: the shared list every problem is appended to.
fn check_generated_playlists(instance: &Value, errors: &mut Vec<String>) {
    let Some(section) = instance
        .get("generatedPlaylists")
        .and_then(Value::as_object)
    else {
        return;
    };
    if let (Some(default), Some(frequencies)) = (
        section.get("default").and_then(Value::as_str),
        section.get("frequencies").and_then(Value::as_array),
    ) && !frequencies
        .iter()
        .filter_map(Value::as_str)
        .any(|item| item == default)
    {
        errors.push(format!(
            "manifest /generatedPlaylists/default: `{default}` is not one of generatedPlaylists.frequencies"
        ));
    }
    if let Some(version) = instance.get("minServerVersion").and_then(Value::as_str)
        && let Ok(version) = semver::Version::parse(version)
        && version < semver::Version::new(0, 2, 0)
    {
        errors.push(
            "manifest /minServerVersion: generatedPlaylists needs minServerVersion 0.2.0 or later"
                .to_owned(),
        );
    }
}

/// Locates the component that `check` and `pack` read when no `--wasm` is
/// given.
///
/// Two candidates are tried in order. A Rust project (a `Cargo.toml` next to
/// the manifest) yields the `wasm32-wasip2` release artifact, see
/// [`cargo_artifact`]. Every project also yields `build/plugin.wasm`, the path
/// non-Rust builds write to. The first candidate that exists wins.
///
/// # Parameters
///
/// - `manifest_path`: path to the plugin's `manifest.json`.
///
/// # Returns
///
/// The path of the first existing candidate.
///
/// # Errors
///
/// Returns a message when a Rust project's `Cargo.toml` cannot be read or
/// parsed or has no `package.name`, or when neither candidate exists.
pub(crate) fn resolve_wasm(manifest_path: &Path) -> Result<PathBuf, String> {
    let manifest_dir = manifest_path.parent().unwrap_or(Path::new("."));
    let mut candidates = Vec::new();
    let cargo_toml = manifest_dir.join("Cargo.toml");
    if cargo_toml.is_file() {
        candidates.push(cargo_artifact(manifest_dir, &cargo_toml)?);
    }
    candidates.push(manifest_dir.join("build").join("plugin.wasm"));
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok(found.clone());
    }
    let looked: Vec<String> = candidates
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Err(format!(
        "component not found; looked at {}; build it with `hsplugin build` or pass --wasm",
        looked.join(", ")
    ))
}

/// Derives the cargo release artifact path for the package in `cargo_toml`.
///
/// The artifact is `<target dir>/wasm32-wasip2/release/<package name>.wasm`,
/// where `<target dir>` is `CARGO_TARGET_DIR` when set (relative paths resolve
/// against `manifest_dir`) and `target` otherwise, and the package name is the
/// `package.name` of `cargo_toml` with dashes replaced by underscores.
///
/// # Errors
///
/// Returns a message when `cargo_toml` cannot be read or parsed or has no
/// `package.name`.
fn cargo_artifact(manifest_dir: &Path, cargo_toml: &Path) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(cargo_toml)
        .map_err(|error| format!("{}: {error}", cargo_toml.display()))?;
    let value: toml::Value =
        toml::from_str(&text).map_err(|error| format!("{}: {error}", cargo_toml.display()))?;
    let name = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| format!("{}: no package.name", cargo_toml.display()))?;

    let target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                dir
            } else {
                manifest_dir.join(dir)
            }
        }
        None => manifest_dir.join("target"),
    };
    let file = format!("{}.wasm", name.replace('-', "_"));
    Ok(target_dir.join("wasm32-wasip2").join("release").join(file))
}

/// Renders an empty JSON pointer as `/`.
fn pointer(path: &str) -> &str {
    if path.is_empty() { "/" } else { path }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{check_generated_playlists, check_schema};

    /// Builds the example catalog manifest as a discovery plugin.
    fn discovery_manifest() -> Value {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../examples/hello-catalog/manifest.json"
        ))
        .expect("example manifest is JSON");
        value["provides"] = json!(["discovery"]);
        value
    }

    /// Runs the schema pass and the generated-playlist pass.
    fn check(instance: &Value) -> Vec<String> {
        let mut errors = Vec::new();
        check_schema(instance, &mut errors);
        check_generated_playlists(instance, &mut errors);
        errors
    }

    #[test]
    fn a_valid_generated_playlists_section_passes() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({
            "frequencies": ["daily", "weekly"],
            "default": "daily",
            "timePrecision": "hour"
        });
        assert_eq!(check(&manifest), Vec::<String>::new());
    }

    #[test]
    fn a_default_outside_the_frequency_list_is_reported() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({
            "frequencies": ["daily", "weekly"],
            "default": "hourly"
        });
        let errors = check(&manifest);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("/generatedPlaylists/default")),
            "{errors:?}"
        );
    }

    #[test]
    fn an_empty_frequency_list_is_rejected() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({ "frequencies": [] });
        assert!(!check(&manifest).is_empty());
    }

    #[test]
    fn an_unknown_frequency_is_rejected() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({ "frequencies": ["fortnightly"] });
        assert!(!check(&manifest).is_empty());
    }

    #[test]
    fn an_unknown_time_precision_is_rejected() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({ "timePrecision": "second" });
        assert!(!check(&manifest).is_empty());
    }

    #[test]
    fn the_section_requires_discovery() {
        let mut manifest = discovery_manifest();
        manifest["provides"] = json!(["catalog"]);
        manifest["minServerVersion"] = json!("0.2.0");
        manifest["generatedPlaylists"] = json!({ "default": "daily" });
        assert!(!check(&manifest).is_empty());
    }

    #[test]
    fn the_section_requires_min_server_version() {
        let mut manifest = discovery_manifest();
        manifest["generatedPlaylists"] = json!({ "default": "daily" });
        assert!(!check(&manifest).is_empty());
    }

    #[test]
    fn an_older_min_server_version_is_rejected() {
        let mut manifest = discovery_manifest();
        manifest["minServerVersion"] = json!("0.1.7");
        manifest["generatedPlaylists"] = json!({ "default": "daily" });
        let errors = check(&manifest);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("minServerVersion 0.2.0 or later")),
            "{errors:?}"
        );
    }
}
