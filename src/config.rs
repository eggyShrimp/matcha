//! Configuration resolution for Matcha.
//!
//! Matcha reads vault location from (in order of priority):
//! 1. `MATCHA_VAULT_DIR` environment variable
//! 2. `~/.config/matcha/config.toml`
//! 3. `pearl config --json` output
//! 4. `~/.config/pearl/config.toml`
//! 5. `~/.config/pearl/state.json`

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

/// How the vault directory was discovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultSource {
    EnvVar,
    MatchaConfig,
    PearlConfigJson,
    PearlConfigToml,
    PearlStateJson,
    None,
}

/// File-backed Matcha configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct MatchaConfigFile {
    pub vault_dir: Option<String>,
    pub model: Option<ModelFileConfig>,
    pub compile: Option<CompileFileConfig>,
}

/// Model settings read from Matcha's config file.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ModelFileConfig {
    pub provider: Option<String>,
    pub name: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub context_window: Option<u32>,
    pub max_tokens: Option<u32>,
    pub thinking: Option<String>,
}

/// Compile settings read from Matcha's config file.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct CompileFileConfig {
    pub max_turns: Option<u32>,
}

/// Matcha runtime configuration.
#[derive(Debug, Clone)]
pub struct Config {
    pub vault_dir: Option<String>,
    pub vault_source: VaultSource,
    pub config_path: Option<PathBuf>,
    pub file_config: Option<MatchaConfigFile>,
}

impl Config {
    /// Build configuration from the current process environment.
    pub fn from_env() -> Self {
        let config_path = matcha_config_path();
        let file_config = load_matcha_config_file().ok();
        let (vault_dir, vault_source) = resolve_vault_dir_with_file(file_config.as_ref());

        Config {
            vault_dir,
            vault_source,
            config_path,
            file_config,
        }
    }

    /// Build configuration from explicit values (useful for testing).
    pub fn new(vault_dir: Option<String>, vault_source: VaultSource) -> Self {
        Config {
            vault_dir,
            vault_source,
            config_path: None,
            file_config: None,
        }
    }
}

/// Resolve the vault directory from environment and Pearl configuration.
pub fn resolve_vault_dir() -> (Option<String>, VaultSource) {
    let file_config = load_matcha_config_file().ok();
    resolve_vault_dir_with_file(file_config.as_ref())
}

fn resolve_vault_dir_with_file(
    file_config: Option<&MatchaConfigFile>,
) -> (Option<String>, VaultSource) {
    // 1. Explicit environment variable
    if let Ok(dir) = env::var("MATCHA_VAULT_DIR") {
        let expanded = expand_home(&dir);
        if !expanded.is_empty() {
            return (Some(expanded), VaultSource::EnvVar);
        }
    }

    // 2. Matcha config file
    if let Some(dir) = file_config
        .and_then(|config| config.vault_dir.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return (Some(expand_home(dir)), VaultSource::MatchaConfig);
    }

    // 3. pearl config --json
    if let Some(path) = pearl_config_json_vault() {
        return (Some(path), VaultSource::PearlConfigJson);
    }

    // 4. ~/.config/pearl/config.toml
    if let Some(path) = pearl_config_toml_vault() {
        return (Some(path), VaultSource::PearlConfigToml);
    }

    // 5. ~/.config/pearl/state.json
    if let Some(path) = pearl_state_json_vault() {
        return (Some(path), VaultSource::PearlStateJson);
    }

    (None, VaultSource::None)
}

/// Return the Matcha config path. `MATCHA_CONFIG` overrides the default path.
pub fn matcha_config_path() -> Option<PathBuf> {
    if let Ok(path) = env::var("MATCHA_CONFIG") {
        let expanded = expand_home(path.trim());
        if !expanded.is_empty() {
            return Some(PathBuf::from(expanded));
        }
    }

    let home = dirs::home_dir()?;
    Some(home.join(".config").join("matcha").join("config.toml"))
}

/// Read and parse Matcha's config file.
pub fn load_matcha_config_file() -> Result<MatchaConfigFile, String> {
    let path = matcha_config_path().ok_or_else(|| "home directory is not available".to_string())?;
    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    toml::from_str(&content).map_err(|e| e.to_string())
}

/// Parse vault_path from `pearl config --json` output.
pub fn parse_pearl_config_json(content: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(content).ok()?;
    let path = value.get("vault_path")?.as_str()?;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(expand_home(trimmed))
    }
}

/// Parse vault_path from Pearl config.toml content.
pub fn parse_pearl_config_toml(content: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?m)^\s*vault_path\s*=\s*["']([^"']+)["']\s*$"#).ok()?;
    let caps = re.captures(content)?;
    let path = caps.get(1)?.as_str().trim();
    if path.is_empty() {
        None
    } else {
        Some(expand_home(path))
    }
}

/// Parse vault path from Pearl state.json content.
pub fn parse_pearl_state_json(content: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(content).ok()?;

    // Try "default" field first
    if let Some(default) = value.get("default").and_then(|v| v.as_str()) {
        let trimmed = default.trim();
        if !trimmed.is_empty() {
            return Some(expand_home(trimmed));
        }
    }

    // Fall back to first entry in "vaults" array
    if let Some(vaults) = value.get("vaults").and_then(|v| v.as_array()) {
        for vault in vaults {
            if let Some(s) = vault.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(expand_home(trimmed));
                }
            }
        }
    }

    None
}

fn pearl_config_json_vault() -> Option<String> {
    let output = Command::new("pearl")
        .args(["config", "--json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let content = String::from_utf8(output.stdout).ok()?;
    parse_pearl_config_json(&content)
}

fn pearl_config_toml_vault() -> Option<String> {
    let config_path = pearl_config_toml_path()?;
    let content = fs::read_to_string(config_path).ok()?;
    parse_pearl_config_toml(&content)
}

fn pearl_state_json_vault() -> Option<String> {
    let state_path = pearl_state_json_path()?;
    let content = fs::read_to_string(state_path).ok()?;
    parse_pearl_state_json(&content)
}

fn pearl_config_toml_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(home.join(".config").join("pearl").join("config.toml"))
}

fn pearl_state_json_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(home.join(".config").join("pearl").join("state.json"))
}

/// Expand `~` and `~/` prefixes to the user's home directory.
pub fn expand_home(path: &str) -> String {
    if path == "~" {
        dirs::home_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string())
    } else if let Some(rest) = path.strip_prefix("~/") {
        dirs::home_dir()
            .map(|p| p.join(rest).to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string())
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pearl_config_json_extracts_vault_path() {
        let input = r#"{"vault_path": "/vault/json"}"#;
        assert_eq!(
            parse_pearl_config_json(input),
            Some("/vault/json".to_string())
        );
    }

    #[test]
    fn parse_pearl_config_json_returns_none_on_empty() {
        let input = r#"{"vault_path": ""}"#;
        assert_eq!(parse_pearl_config_json(input), None);
    }

    #[test]
    fn parse_matcha_config_file_reads_vault_and_model() {
        let input = r#"
vault_dir = "~/vault"

[model]
provider = "openai"
name = "gpt-4o"
base_url = "https://api.openai.com/v1"
context_window = 128000
max_tokens = 8192
thinking = "medium"

[compile]
max_turns = 12
"#;
        let parsed: MatchaConfigFile = toml::from_str(input).unwrap();

        assert_eq!(parsed.vault_dir.as_deref(), Some("~/vault"));
        let model = parsed.model.unwrap();
        assert_eq!(model.provider.as_deref(), Some("openai"));
        assert_eq!(model.name.as_deref(), Some("gpt-4o"));
        assert_eq!(model.context_window, Some(128000));
        assert_eq!(parsed.compile.unwrap().max_turns, Some(12));
    }

    #[test]
    fn parse_pearl_config_toml_extracts_vault_path() {
        let input = "vault_path = \"/vault/toml\"\n";
        assert_eq!(
            parse_pearl_config_toml(input),
            Some("/vault/toml".to_string())
        );
    }

    #[test]
    fn parse_pearl_config_toml_single_quotes() {
        let input = "vault_path = '/vault/single'\n";
        assert_eq!(
            parse_pearl_config_toml(input),
            Some("/vault/single".to_string())
        );
    }

    #[test]
    fn parse_pearl_state_json_prefers_default() {
        let input = r#"{"default": "/vault/state", "vaults": ["/vault/other"]}"#;
        assert_eq!(
            parse_pearl_state_json(input),
            Some("/vault/state".to_string())
        );
    }

    #[test]
    fn parse_pearl_state_json_falls_back_to_first_vault() {
        let input = r#"{"vaults": ["/vault/first", "/vault/second"]}"#;
        assert_eq!(
            parse_pearl_state_json(input),
            Some("/vault/first".to_string())
        );
    }

    #[test]
    fn expand_home_handles_tilde() {
        let result = expand_home("~/Documents");
        assert!(!result.starts_with('~'));
        assert!(result.ends_with("Documents"));
    }
}
