use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

use super::types::CompileError;

#[derive(Debug, Clone)]
pub struct RawNote {
    pub path: PathBuf,
    pub project: String,
    pub title: String,
    pub note_type: String,
    pub source: Option<String>,
    pub date: Option<String>,
    pub tags: Vec<String>,
    pub body: String,
    pub explicit_project: bool,
    pub compiled: bool,
    pub compiled_hash: Option<String>,
    pub compiled_version: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Frontmatter {
    pub title: Option<String>,
    #[serde(rename = "type")]
    pub note_type: Option<String>,
    pub source: Option<String>,
    pub project: Option<String>,
    pub date: Option<String>,
    pub tags: Option<Vec<String>>,
    pub compiled: Option<bool>,
    pub compiled_hash: Option<String>,
    pub compiled_version: Option<String>,
}

pub fn collect_raw_notes(
    raw_dir: &Path,
    project_filter: Option<&str>,
) -> Result<Vec<RawNote>, CompileError> {
    if !raw_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut paths = Vec::new();
    collect_markdown_paths(raw_dir, &mut paths)?;
    paths.sort();

    let mut notes = Vec::new();
    for path in paths {
        let project = project_from_path(raw_dir, &path);
        if project_filter.is_some_and(|filter| filter != project) {
            continue;
        }
        let content = fs::read_to_string(&path)?;
        notes.push(parse_raw_note(&path, &project, &content));
    }

    Ok(notes)
}

pub fn collect_markdown_paths(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<(), CompileError> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_markdown_paths(&path, paths)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            paths.push(path);
        }
    }
    Ok(())
}

pub fn parse_raw_note(path: &Path, fallback_project: &str, content: &str) -> RawNote {
    let (frontmatter, body) = split_frontmatter(content);
    let parsed = frontmatter
        .and_then(|yaml| serde_yaml::from_str::<Frontmatter>(yaml).ok())
        .unwrap_or_default();
    let explicit_project = parsed
        .project
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty());

    RawNote {
        path: path.to_path_buf(),
        project: parsed
            .project
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| fallback_project.to_string()),
        title: parsed
            .title
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
                    .unwrap_or_else(|| "untitled".to_string())
            }),
        note_type: parsed
            .note_type
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "note".to_string()),
        source: parsed.source.filter(|value| !value.trim().is_empty()),
        date: parsed.date.filter(|value| !value.trim().is_empty()),
        tags: parsed.tags.unwrap_or_default(),
        compiled: parsed.compiled.unwrap_or(false),
        compiled_hash: parsed.compiled_hash,
        compiled_version: parsed.compiled_version,
        body: body.trim().to_string(),
        explicit_project,
    }
}

pub fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
    let Some(rest) = content.strip_prefix("---\n") else {
        return (None, content);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (None, content);
    };
    let yaml = &rest[..end];
    let body = &rest[end + "\n---\n".len()..];
    (Some(yaml), body)
}

pub fn normalize_key(value: &str) -> String {
    value.trim().to_lowercase()
}

pub fn project_from_path(raw_dir: &Path, path: &Path) -> String {
    path.strip_prefix(raw_dir)
        .ok()
        .and_then(|relative| relative.components().next())
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "inbox".to_string())
}

pub fn compact_body(body: &str, max_chars: usize) -> String {
    if body.chars().count() <= max_chars {
        return body.to_string();
    }
    let mut compacted = body.chars().take(max_chars).collect::<String>();
    compacted.push_str("\n[truncated]");
    compacted
}

pub fn safe_name(value: &str) -> String {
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
        "inbox".to_string()
    } else {
        truncate_file_stem(trimmed, 80)
    }
}

fn truncate_file_stem(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

pub fn path_relative_to(base: &std::path::Path, path: &std::path::Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

use sha2::{Digest, Sha256};
use std::io::Write;

pub fn write_file_atomic(path: &std::path::Path, content: &str) -> Result<(), CompileError> {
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

pub fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub fn hash_body(body: &str) -> String {
    hash_text(body)
}

pub fn mark_raw_note_compiled(path: &std::path::Path, body: &str) -> Result<(), CompileError> {
    let content = fs::read_to_string(path)?;
    let (frontmatter, fm_body) = split_frontmatter(&content);
    let compiled_hash = hash_body(body.trim());

    let mut new_content = String::new();
    if let Some(yaml) = frontmatter {
        new_content.push_str("---\n");

        let mut has_compiled = false;
        let mut has_hash = false;
        let mut has_version = false;
        for line in yaml.lines() {
            if line.starts_with("compiled:") {
                new_content.push_str("compiled: true\n");
                has_compiled = true;
            } else if line.starts_with("compiled_hash:") {
                new_content.push_str(&format!("compiled_hash: \"{}\"\n", compiled_hash));
                has_hash = true;
            } else if line.starts_with("compiled_version:") {
                new_content.push_str(&format!(
                    "compiled_version: \"{}\"\n",
                    super::types::COMPILE_AGENT_VERSION
                ));
                has_version = true;
            } else {
                new_content.push_str(line);
                new_content.push('\n');
            }
        }
        if !has_compiled {
            new_content.push_str("compiled: true\n");
        }
        if !has_hash {
            new_content.push_str(&format!("compiled_hash: \"{}\"\n", compiled_hash));
        }
        if !has_version {
            new_content.push_str(&format!(
                "compiled_version: \"{}\"\n",
                super::types::COMPILE_AGENT_VERSION
            ));
        }

        new_content.push_str("---\n");
        new_content.push_str(fm_body);
    } else {
        new_content.push_str(&format!(
            "---\ncompiled: true\ncompiled_hash: \"{}\"\ncompiled_version: \"{}\"\n---\n",
            compiled_hash, super::types::COMPILE_AGENT_VERSION
        ));
        new_content.push_str(&content);
    }

    write_file_atomic(path, &new_content)
}
