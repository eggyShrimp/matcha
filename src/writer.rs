//! Core write logic for matcha.
//!
//! Accepts a `WriteInput`, renders a note, and writes it atomically
//! to the vault. Routing:
//!   - with project → raw/<project>/YYYY-MM-DD-<title>-<hash>.md
//!   - without project → raw/inbox/YYYY-MM-DD-<title>-<hash>.md

use crate::config::Config;
use crate::note::render_note;
use crate::redact::redact_text;

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WriteError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault not configured")]
    NoVault,
}

/// Input for a write operation.
#[derive(Debug, Clone)]
pub struct WriteInput {
    /// Content type: note, fact, decision, clip, raw, etc.
    pub note_type: String,
    /// Title (used in frontmatter and filename).
    pub title: String,
    /// Body content (markdown or plain text).
    pub content: String,
    /// Source identifier (e.g. session:abc, url:https://..., feishu:msg_xxx).
    pub source: String,
    /// Associated project name (determines subdirectory).
    pub project: String,
    /// Tags for frontmatter.
    pub tags: Vec<String>,
}

/// Result of a successful write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteResult {
    pub output_path: PathBuf,
    pub fingerprint: String,
}

/// Write a note to the vault.
///
/// Applies redaction, renders frontmatter, determines output path,
/// and writes atomically. Returns the written path and content fingerprint.
pub fn write_note(
    input: &WriteInput,
    config: &Config,
    now: DateTime<Utc>,
) -> Result<WriteResult, WriteError> {
    let vault_dir = config.vault_dir.as_deref().ok_or(WriteError::NoVault)?;

    // Redact sensitive content
    let redacted_content = redact_text(&input.content);

    // Compute fingerprint for dedup and filename
    let fingerprint = hash_text(&format!(
        "{}|{}|{}",
        input.source, input.title, redacted_content
    ));

    // Determine output directory
    let output_dir = resolve_output_dir(vault_dir, &input.project);

    // Build filename
    let date_str = now.format("%Y-%m-%d").to_string();
    let safe_title = safe_name(&input.title);
    let filename = format!("{}-{}-{}.md", date_str, safe_title, &fingerprint[..8]);
    let output_path = output_dir.join(&filename);

    // Skip if already exists (dedup)
    if output_path.exists() {
        return Ok(WriteResult {
            output_path,
            fingerprint,
        });
    }

    // Render note
    let note = render_note(input, &redacted_content, now);

    // Write atomically
    write_file_atomic(&output_path, &note)?;

    Ok(WriteResult {
        output_path,
        fingerprint,
    })
}

/// Route: project → raw/<project>/, no project → raw/inbox/
fn resolve_output_dir(vault_dir: &str, project: &str) -> PathBuf {
    let base = Path::new(vault_dir).join("raw");
    if project.is_empty() {
        base.join("inbox")
    } else {
        base.join(safe_name(project))
    }
}

fn write_file_atomic(path: &Path, content: &str) -> Result<(), WriteError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn safe_name(value: &str) -> String {
    let mut cleaned = String::new();
    let mut last_was_separator = false;

    for c in value.chars() {
        if c.is_alphanumeric() || c == '.' || c == '_' {
            cleaned.push(c);
            last_was_separator = false;
        } else if !last_was_separator {
            cleaned.push('-');
            last_was_separator = true;
        }
    }

    let trimmed = cleaned
        .trim_matches(|c| c == '-' || c == '.' || c == '_')
        .strip_suffix(".md")
        .unwrap_or_else(|| cleaned.trim_matches(|c| c == '-' || c == '.' || c == '_'));
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        truncate_file_stem(trimmed, 80)
    }
}

fn truncate_file_stem(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VaultSource;
    use chrono::TimeZone;
    use tempfile::TempDir;

    fn test_config(vault_dir: &str) -> Config {
        Config::new(Some(vault_dir.to_string()), VaultSource::EnvVar)
    }

    #[test]
    fn writes_note_to_inbox_without_project() {
        let tmp = TempDir::new().unwrap();
        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();

        let input = WriteInput {
            note_type: "note".to_string(),
            title: "quick thought".to_string(),
            content: "Remember to check CI logs.".to_string(),
            source: String::new(),
            project: String::new(),
            tags: vec![],
        };

        let result = write_note(&input, &config, now).unwrap();
        assert!(result.output_path.starts_with(tmp.path().join("raw/inbox")));
        assert!(result.output_path.to_str().unwrap().contains("2026-05-19"));
        assert!(result.output_path.to_str().unwrap().ends_with(".md"));

        let content = fs::read_to_string(&result.output_path).unwrap();
        assert!(content.contains("Remember to check CI logs."));
        assert!(content.contains("type: note"));
    }

    #[test]
    fn writes_note_to_project_dir() {
        let tmp = TempDir::new().unwrap();
        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();

        let input = WriteInput {
            note_type: "decision".to_string(),
            title: "use Rust for matcha".to_string(),
            content: "Decided to rewrite in Rust for performance.".to_string(),
            source: "session:abc123".to_string(),
            project: "matcha".to_string(),
            tags: vec!["architecture".to_string()],
        };

        let result = write_note(&input, &config, now).unwrap();
        assert!(result
            .output_path
            .starts_with(tmp.path().join("raw/matcha")));

        let content = fs::read_to_string(&result.output_path).unwrap();
        assert!(content.contains("type: decision"));
        assert!(content.contains("project: matcha"));
        assert!(content.contains("architecture"));
    }

    #[test]
    fn deduplicates_same_content() {
        let tmp = TempDir::new().unwrap();
        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();

        let input = WriteInput {
            note_type: "note".to_string(),
            title: "dedup test".to_string(),
            content: "Same content twice.".to_string(),
            source: "test".to_string(),
            project: String::new(),
            tags: vec![],
        };

        let first = write_note(&input, &config, now).unwrap();
        let second = write_note(&input, &config, now).unwrap();
        assert_eq!(first.output_path, second.output_path);
        assert_eq!(first.fingerprint, second.fingerprint);
    }

    #[test]
    fn redacts_secrets_before_writing() {
        let tmp = TempDir::new().unwrap();
        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();

        let input = WriteInput {
            note_type: "note".to_string(),
            title: "secret test".to_string(),
            content: "Authorization: Bearer supersecrettoken123456".to_string(),
            source: String::new(),
            project: String::new(),
            tags: vec![],
        };

        let result = write_note(&input, &config, now).unwrap();
        let content = fs::read_to_string(&result.output_path).unwrap();
        assert!(!content.contains("supersecrettoken123456"));
        assert!(content.contains("[REDACTED]"));
    }

    #[test]
    fn fails_without_vault() {
        let config = Config::new(None, VaultSource::None);
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();

        let input = WriteInput {
            note_type: "note".to_string(),
            title: "test".to_string(),
            content: "content".to_string(),
            source: String::new(),
            project: String::new(),
            tags: vec![],
        };

        let result = write_note(&input, &config, now);
        assert!(result.is_err());
    }

    #[test]
    fn safe_name_preserves_unicode_and_collapses_separators() {
        assert_eq!(
            safe_name("AI Agent：目录层级 vs 多标签 vs 知识图谱.md"),
            "AI-Agent-目录层级-vs-多标签-vs-知识图谱"
        );
    }
}
