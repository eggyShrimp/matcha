use super::types::*;
use super::compile::*;
use super::agent_tools::*;
use super::grouping::*;
use super::raw_notes::*;
use super::render::*;
use crate::config::{Config, VaultSource};
use chrono::TimeZone;
use tempfile::TempDir;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use pi_agent::AgentTool;

struct StubAgent {
    output: &'static str,
}

#[derive(Default)]
struct RecordingReporter {
    events: Mutex<Vec<CompileProgressEvent>>,
}

impl CompileProgressReporter for RecordingReporter {
    fn report(&self, event: CompileProgressEvent) {
        self.events.lock().unwrap().push(event);
    }
}

impl CompileAgent for StubAgent {
    fn compile_project(
        &self,
        context: &ProjectContext,
        now: chrono::DateTime<chrono::Utc>,
        _debug: bool,
        _reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<CompiledPage>, CompileError> {
        let output = parse_agent_output(self.output)?;
        if !output.should_write {
            return Ok(None);
        }
        render_compiled_page(
            context,
            &output,
            now,
            context
                .notes
                .first()
                .and_then(|note| note.path.ancestors().nth(3))
                .unwrap_or_else(|| Path::new("")),
        )
        .map(|page| {
            Some(CompiledPage {
                content: page.content,
                used_source_indexes: std::collections::HashSet::new(),
            })
        })
    }
}

fn test_config(vault_dir: &str) -> Config {
    Config::new(Some(vault_dir.to_string()), VaultSource::EnvVar)
}

fn setup_vault(tmp: &TempDir) {
    let vault = tmp.path();
    fs::write(vault.join("SCHEMA.md"), "# Schema\n\nDefault test schema.\n").unwrap();
    fs::write(vault.join("GLOSSARY.md"), "# Glossary\n\nDefault test glossary.\n").unwrap();
    fs::write(vault.join("AGENTS.md"), "# Agents\n\nDefault test agents.\n").unwrap();
}

fn stub_agent() -> StubAgent {
    StubAgent {
        output: "{\"should_write\": true, \"title\": \"matcha wiki\", \"content\": \"# matcha wiki\\n\\nMatcha records raw notes and compiles them into wiki pages.\\n\\n## Decisions\\n\\n- **Use Rust**: Use Rust for the write gateway.\\n\\n## Facts\\n\\n- **Raw routing**: Project notes are written under raw project folders.\"}",
    }
}

fn parse_agent_output(content: &str) -> Result<AgentWikiOutput, CompileError> {
    let output = serde_json::from_str::<AgentWikiOutput>(content)
        .map_err(|e| CompileError::InvalidModelOutput(e.to_string()))?;
    validate_agent_output(&output)?;
    Ok(output)
}

#[test]
fn compiles_raw_notes_by_project_with_agent_output() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("matcha");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(
        raw_dir.join("decision.md"),
        "\
---
title: use Rust
type: decision
date: 2026-05-19
source: session:abc
tags:
  - architecture
---

Use Rust for the write gateway.
",
    )
    .unwrap();
    fs::write(
        raw_dir.join("fact.md"),
        "\
---
title: raw routing
type: fact
date: 2026-05-19
---

Project notes are written under raw project folders.
",
    )
    .unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let result = compile_vault_with_agent(
        &config,
        &CompileOptions::default(),
        now,
        Some(&stub_agent()),
        None,
    )
    .unwrap();

    assert_eq!(result.status, "compiled");
    assert_eq!(result.raw_notes, 2);
    assert_eq!(result.written, 1);
    assert_eq!(result.projects[0].project, "matcha");

    let compiled = fs::read_to_string(tmp.path().join("wiki").join("matcha.md")).unwrap();
    assert!(compiled.contains("type: topic"));
    assert!(!compiled.contains("status: compiled"));
    assert!(!compiled.contains("date: 2026-05-19"));
    assert!(compiled.contains("compiled_at:"));
    assert!(compiled.contains("compiler: pi-wiki-v2"));
    assert!(!compiled.contains("source_fingerprint:"));
    assert!(compiled.contains("## Decisions"));
    assert!(compiled.contains("Use Rust for the write gateway."));
}

#[test]
fn safe_name_preserves_unicode_and_collapses_separators() {
    assert_eq!(
        safe_name("AI Agent：目录层级 vs 多标签 vs 知识图谱.md"),
        "AI-Agent-目录层级-vs-多标签-vs-知识图谱"
    );
}

#[test]
fn compile_skips_when_agent_finds_no_durable_knowledge() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("matcha");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(raw_dir.join("one.md"), "ok thanks").unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let skip_agent = StubAgent {
        output: r#"{
            "should_write": false,
            "skip_reason": "Only transient acknowledgement.",
            "title": "matcha wiki",
            "content": ""
        }"#,
    };

    let result = compile_vault_with_agent(
        &config,
        &CompileOptions::default(),
        now,
        Some(&skip_agent),
        None,
    )
    .unwrap();

    assert_eq!(result.written, 0);
    assert_eq!(result.skipped, 1);
    assert_eq!(result.projects[0].action, "skipped-no-durable-knowledge");
    assert!(!tmp.path().join("wiki/matcha.md").exists());
}

#[test]
fn dry_run_does_not_write_or_require_agent() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("inbox");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(raw_dir.join("note.md"), "body").unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let result = compile_vault_with_agent(
        &config,
            &CompileOptions {
                files: vec![],
                dry_run: true,
            project: None,
            debug: false,
        },
        now,
        None,
        None,
    )
    .unwrap();

    assert_eq!(result.projects[0].action, "skipped-no-structure-match");
    assert!(!tmp.path().join("wiki").join("inbox.md").exists());
}

#[test]
fn dry_run_reports_compile_progress() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("matcha");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(raw_dir.join("note.md"), "body").unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let recorder = Arc::new(RecordingReporter::default());
    let reporter: Arc<dyn CompileProgressReporter> = recorder.clone();

    compile_vault_with_progress(
        &config,
            &CompileOptions {
                files: vec![],
                dry_run: true,
            project: None,
            debug: false,
        },
        now,
        reporter,
    )
    .unwrap();

    let events = recorder.events.lock().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        CompileProgressEvent::ScanStarted { .. }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        CompileProgressEvent::ScanFinished {
            raw_notes: 1,
            projects: 1
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        CompileProgressEvent::GroupPlanned { project, .. } if project == "matcha"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        CompileProgressEvent::ProjectPlanned { project, .. } if project == "matcha"
    )));
}

#[test]
fn inbox_notes_with_repeated_tags_are_grouped_as_candidates() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("inbox");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(
        raw_dir.join("one.md"),
        "\
---
title: first
tags:
  - llm-wiki
---

first body
",
    )
    .unwrap();
    fs::write(
        raw_dir.join("two.md"),
        "\
---
title: second
tags:
  - llm-wiki
---

second body
",
    )
    .unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let result = compile_vault_with_agent(
        &config,
            &CompileOptions {
                files: vec![],
                dry_run: true,
            project: None,
            debug: false,
        },
        now,
        None,
        None,
    )
    .unwrap();

    assert_eq!(result.projects.len(), 1);
    assert_eq!(result.projects[0].project, "llm-wiki");
    assert_eq!(result.projects[0].raw_notes, 2);
    assert_eq!(result.projects[0].action, "planned");
}

#[test]
fn inbox_notes_matching_existing_wiki_are_grouped_to_that_wiki() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("inbox");
    let wiki_dir = tmp.path().join("wiki");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::create_dir_all(&wiki_dir).unwrap();
    fs::write(
        wiki_dir.join("llm-wiki.md"),
        "\
---
title: LLM Wiki
project: knowledge-system
tags:
  - llm-wiki
---

# LLM Wiki
",
    )
    .unwrap();
    fs::write(
        raw_dir.join("note.md"),
        "\
---
title: note
tags:
  - llm-wiki
---

body
",
    )
    .unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let result = compile_vault_with_agent(
        &config,
            &CompileOptions {
                files: vec![],
                dry_run: true,
            project: None,
            debug: false,
        },
        now,
        None,
        None,
    )
    .unwrap();

    assert_eq!(result.projects.len(), 1);
    assert_eq!(result.projects[0].project, "knowledge-system");
    assert_eq!(result.projects[0].output_path, wiki_dir.join("llm-wiki.md"));
    assert_eq!(result.projects[0].action, "planned");
}

#[test]
fn project_filter_compiles_only_one_project() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    fs::create_dir_all(tmp.path().join("raw").join("matcha")).unwrap();
    fs::create_dir_all(tmp.path().join("raw").join("other")).unwrap();
    fs::write(tmp.path().join("raw/matcha/one.md"), "matcha body").unwrap();
    fs::write(tmp.path().join("raw/matcha/two.md"), "matcha body two").unwrap();
    fs::write(tmp.path().join("raw/other/two.md"), "other body").unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let result = compile_vault_with_agent(
        &config,
        &CompileOptions {
            project: Some("matcha".to_string()),
            files: vec![],
            dry_run: false,
            debug: false,
        },
        now,
        Some(&stub_agent()),
        None,
    )
    .unwrap();

    assert_eq!(result.raw_notes, 2);
    assert_eq!(result.projects.len(), 1);
    assert_eq!(result.projects[0].project, "matcha");
    assert!(tmp.path().join("wiki/matcha.md").exists());
    assert!(!tmp.path().join("wiki/other.md").exists());
}

#[test]
fn unchanged_sources_are_skipped_after_first_compile() {
    let tmp = TempDir::new().unwrap();
    setup_vault(&tmp);
    let raw_dir = tmp.path().join("raw").join("matcha");
    fs::create_dir_all(&raw_dir).unwrap();
    fs::write(raw_dir.join("one.md"), "stable body").unwrap();
    fs::write(raw_dir.join("two.md"), "stable body two").unwrap();

    let config = test_config(tmp.path().to_str().unwrap());
    let first_now = chrono::Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
    let second_now = chrono::Utc.with_ymd_and_hms(2026, 5, 20, 10, 0, 0).unwrap();

    let first = compile_vault_with_agent(
        &config,
        &CompileOptions::default(),
        first_now,
        Some(&stub_agent()),
        None,
    )
    .unwrap();

    let one_content = fs::read_to_string(raw_dir.join("one.md")).unwrap();
    assert!(one_content.contains("compiled: true"));
    assert!(one_content.contains("compiled_hash:"));
    assert!(one_content.contains("compiled_version:"));

    let second =
        compile_vault_with_agent(&config, &CompileOptions::default(), second_now, None, None)
            .unwrap();

    assert_eq!(first.written, 1);
    assert_eq!(second.written, 0);
    assert_eq!(second.skipped, 0);
    assert_eq!(second.projects.len(), 0);
}

#[tokio::test]
async fn finish_wiki_rejects_invalid_argument_shape_before_terminating() {
    let output = Arc::new(Mutex::new(None));
    let tool = FinishWikiTool::new(output.clone(), "matcha".to_string(), None);
    let result: Result<pi_agent::AgentToolResult, String> = tool
        .execute(
            "call-1",
            serde_json::json!({
                "should_write": true,
                "title": "energy wiki"
                // Missing required "content" field
            }),
        )
        .await;

    let error = result.unwrap_err();
    assert!(error.contains("finish_wiki arguments invalid"));
    assert!(output.lock().unwrap().is_none());
}

#[test]
fn parse_agent_output_rejects_empty_content() {
    let output = parse_agent_output(
        r#"{
            "should_write": true,
            "title": "bad wiki",
            "content": ""
        }"#,
    );

    assert!(matches!(output, Err(CompileError::InvalidModelOutput(_))));
}
