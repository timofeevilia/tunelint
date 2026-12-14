//! The `tunelint.toml` settings file.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use tunelint_core::find_rule;

pub const DEFAULT_PATH: &str = "tunelint.toml";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    /// Rule codes to turn off.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// Fail on warnings too.
    pub strict: Option<bool>,
    pub near_threshold: Option<f64>,
    /// Per-rule severity, e.g. `DUP003 = "error"`.
    #[serde(default)]
    pub severity: BTreeMap<String, Level>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Off,
    Warning,
    Error,
}

impl Config {
    /// Reads the given file, or `tunelint.toml` from the current directory.
    /// Only an explicitly named file has to exist.
    pub fn load(explicit: Option<&Path>) -> Result<Self, String> {
        let path = explicit.unwrap_or(Path::new(DEFAULT_PATH));
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound && explicit.is_none() => {
                return Ok(Self::default())
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        toml::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e.message()))
    }
}

pub fn require_rule(code: &str) -> Result<(), String> {
    match find_rule(&code.to_ascii_uppercase()) {
        Some(_) => Ok(()),
        None => Err(format!(
            "unknown rule `{code}`; run `tunelint rules` for the list"
        )),
    }
}
