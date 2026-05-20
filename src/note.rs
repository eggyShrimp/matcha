//! Note rendering.
//!
//! Produces Obsidian-compatible Markdown notes with frontmatter from WriteInput.

use crate::writer::WriteInput;
use chrono::{DateTime, Utc};

/// Render a note as Markdown with YAML frontmatter.
pub fn render_note(input: &WriteInput, redacted_content: &str, now: DateTime<Utc>) -> String {
    let date = now.format("%Y-%m-%d").to_string();
    let timestamp = now.to_rfc3339();

    let title_yaml = yaml_string(&input.title);
    let tags_yaml = render_tags(&input.tags);
    let source_line = if input.source.is_empty() {
        String::new()
    } else {
        format!("source: {}\n", yaml_string(&input.source))
    };
    let project_line = if input.project.is_empty() {
        String::new()
    } else {
        format!("project: {}\n", yaml_string(&input.project))
    };

    format!(
        "\
---
title: {title}
type: {note_type}
date: {date}
created: {timestamp}
{source}{project}{tags}---

{content}
",
        title = title_yaml,
        note_type = input.note_type,
        date = date,
        timestamp = timestamp,
        source = source_line,
        project = project_line,
        tags = tags_yaml,
        content = redacted_content,
    )
}

fn render_tags(tags: &[String]) -> String {
    if tags.is_empty() {
        return String::new();
    }
    let mut out = "tags:\n".to_string();
    for tag in tags {
        out.push_str(&format!("  - {}\n", tag));
    }
    out
}

fn yaml_string(s: &str) -> String {
    // Quote if contains special chars
    if s.contains(':') || s.contains('#') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn renders_basic_note() {
        let input = WriteInput {
            note_type: "note".to_string(),
            title: "test note".to_string(),
            content: "Some content here.".to_string(),
            source: String::new(),
            project: String::new(),
            tags: vec![],
        };
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let result = render_note(&input, "Some content here.", now);

        assert!(result.starts_with("---\n"));
        assert!(result.contains("title: test note"));
        assert!(result.contains("type: note"));
        assert!(result.contains("date: 2026-05-19"));
        assert!(result.contains("Some content here."));
        // No source or project lines
        assert!(!result.contains("source:"));
        assert!(!result.contains("project:"));
    }

    #[test]
    fn renders_note_with_all_metadata() {
        let input = WriteInput {
            note_type: "decision".to_string(),
            title: "use Rust".to_string(),
            content: "We decided to use Rust.".to_string(),
            source: "session:abc123".to_string(),
            project: "matcha".to_string(),
            tags: vec!["architecture".to_string(), "rust".to_string()],
        };
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let result = render_note(&input, "We decided to use Rust.", now);

        assert!(result.contains("title: use Rust"));
        assert!(result.contains("type: decision"));
        assert!(result.contains("source: \"session:abc123\""));
        assert!(result.contains("project: matcha"));
        assert!(result.contains("tags:"));
        assert!(result.contains("  - architecture"));
        assert!(result.contains("  - rust"));
        assert!(result.contains("We decided to use Rust."));
    }

    #[test]
    fn quotes_special_chars_in_title() {
        let input = WriteInput {
            note_type: "clip".to_string(),
            title: "article: how to do X".to_string(),
            content: "body".to_string(),
            source: "url:https://example.com".to_string(),
            project: String::new(),
            tags: vec![],
        };
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let result = render_note(&input, "body", now);

        assert!(result.contains("title: \"article: how to do X\""));
        assert!(result.contains("source: \"url:https://example.com\""));
    }
}
