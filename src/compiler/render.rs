use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use super::agent_tools::AgentWikiOutput;
use super::grouping::ProjectContext;
use super::raw_notes::split_frontmatter;
use super::types::{CompileError, COMPILE_AGENT_VERSION};

fn strip_frontmatter(content: &str) -> &str {
    split_frontmatter(content).1
}

pub struct CompiledPage {
    pub content: String,
    pub used_source_indexes: HashSet<usize>,
}

pub fn render_compiled_page(
    context: &ProjectContext,
    output: &AgentWikiOutput,
    now: DateTime<Utc>,
    _vault_dir: &Path,
) -> Result<CompiledPage, CompileError> {
    let mut content = String::new();
    let compiled_at = now.to_rfc3339();

    content.push_str("---\n");
    content.push_str(&format!("title: {}\n", yaml_string(&output.title)));
    
    // Use agent-provided type, or default to "topic"
    let page_type = output.page_type.as_deref().unwrap_or("topic");
    content.push_str(&format!("type: {}\n", page_type));
    
    // Use agent-provided tags, or collect from source notes as fallback
    let tags = output.tags.clone().unwrap_or_else(|| {
        context
            .notes
            .iter()
            .flat_map(|note| note.tags.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect()
    });
    if !tags.is_empty() {
        content.push_str(&format!("tags: [{}]\n", tags.iter().map(|t| yaml_string(t)).collect::<Vec<_>>().join(", ")));
    }
    
    // Use agent-provided summary if available
    if let Some(summary) = &output.summary {
        content.push_str(&format!("summary: {}\n", yaml_string(summary)));
    }
    
    // Use agent-provided source if available
    if let Some(source) = &output.source {
        content.push_str(&format!("source: {}\n", source));
    }
    
    content.push_str(&format!("compiled_at: {}\n", compiled_at));
    content.push_str(&format!("compiler: {}\n", COMPILE_AGENT_VERSION));
    content.push_str(&format!("source_count: {}\n", context.notes.len()));
    content.push_str("---\n\n");

    // Write agent-generated content, stripping any frontmatter if present
    let body = strip_frontmatter(&output.content);
    content.push_str(body.trim());
    content.push_str("\n\n");

    // Add source notes section
    content.push_str("## Source Notes\n\n");
    for (index, note) in context.notes.iter().enumerate() {
        let page_name = note
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| "untitled".to_string());
        content.push_str(&format!("- [{}] [[{}]]\n", index + 1, page_name));
    }

    Ok(CompiledPage {
        content,
        used_source_indexes: HashSet::new(),
    })
}

pub fn write_file_atomic(path: &Path, content: &str) -> Result<(), CompileError> {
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

fn hash_body(body: &str) -> String {
    hash_text(body)
}

pub fn mark_raw_note_compiled(path: &Path, body: &str) -> Result<(), CompileError> {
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
                    COMPILE_AGENT_VERSION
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
                COMPILE_AGENT_VERSION
            ));
        }

        new_content.push_str("---\n");
        new_content.push_str(fm_body);
    } else {
        new_content.push_str(&format!(
            "---\ncompiled: true\ncompiled_hash: \"{}\"\ncompiled_version: \"{}\"\n---\n",
            compiled_hash, COMPILE_AGENT_VERSION
        ));
        new_content.push_str(&content);
    }

    write_file_atomic(path, &new_content)
}

fn yaml_string(s: &str) -> String {
    if s.contains(':') || s.contains('#') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}
