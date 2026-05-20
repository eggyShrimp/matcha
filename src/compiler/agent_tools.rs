use async_trait::async_trait;
use pi_agent::{AgentTool, AgentToolResult};
use pi_ai::Content;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::grouping::ProjectContext;
use super::raw_notes::{compact_body, path_relative_to, RawNote};
use super::types::{report, CompileProgressEvent, CompileProgressReporter, MAX_NOTE_BODY_CHARS};

pub struct ListRawNotesTool {
    notes: Vec<RawNote>,
    vault_dir: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ListRawNotesTool {
    pub fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
        Self {
            notes: context.notes.clone(),
            vault_dir: context.vault_dir.clone(),
            project: context.project.clone(),
            reporter,
        }
    }
}

#[async_trait]
impl AgentTool for ListRawNotesTool {
    fn name(&self) -> &str {
        "list_raw_notes"
    }

    fn description(&self) -> &str {
        "List the raw notes available for this compile run with their source indexes and metadata."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _tool_call_id: &str, _args: Value) -> Result<AgentToolResult, String> {
        report(
            &self.reporter,
            CompileProgressEvent::AgentStatus {
                project: self.project.clone(),
                status: "reading".to_string(),
                detail: format!("listing {} notes", self.notes.len()),
            },
        );
        report(
            &self.reporter,
            CompileProgressEvent::AgentTool {
                project: self.project.clone(),
                tool: self.name().to_string(),
                detail: format!("listed {} raw note(s)", self.notes.len()),
            },
        );
        let notes = self
            .notes
            .iter()
            .enumerate()
            .map(|(index, note)| {
                json!({
                    "index": index + 1,
                    "path": path_relative_to(&self.vault_dir, &note.path),
                    "title": note.title,
                    "type": note.note_type,
                    "date": note.date,
                    "source": note.source,
                    "tags": note.tags,
                    "body_preview": compact_body(&note.body, 240),
                })
            })
            .collect::<Vec<_>>();

        serde_json::to_string_pretty(&notes)
            .map(AgentToolResult::text)
            .map_err(|e| e.to_string())
    }
}

pub struct ReadRawNoteTool {
    notes: Vec<RawNote>,
    vault_dir: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ReadRawNoteTool {
    pub fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
        Self {
            notes: context.notes.clone(),
            vault_dir: context.vault_dir.clone(),
            project: context.project.clone(),
            reporter,
        }
    }
}

#[async_trait]
impl AgentTool for ReadRawNoteTool {
    fn name(&self) -> &str {
        "read_raw_note"
    }

    fn description(&self) -> &str {
        "Read one raw note by source index. Use this before extracting knowledge from that note."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "index": {"type": "integer", "minimum": 1}
            },
            "required": ["index"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, _tool_call_id: &str, args: Value) -> Result<AgentToolResult, String> {
        let index = args
            .get("index")
            .and_then(|value| value.as_u64())
            .ok_or("missing index")? as usize;
        if index == 0 || index > self.notes.len() {
            return Err(format!(
                "index {index} out of range 1..={}",
                self.notes.len()
            ));
        }

        let note = &self.notes[index - 1];
        report(
            &self.reporter,
            CompileProgressEvent::AgentStatus {
                project: self.project.clone(),
                status: "reading".to_string(),
                detail: format!("note {}/{}", index, self.notes.len()),
            },
        );
        report(
            &self.reporter,
            CompileProgressEvent::AgentTool {
                project: self.project.clone(),
                tool: self.name().to_string(),
                detail: format!("read note {index}: {}", note.title),
            },
        );
        let value = json!({
            "index": index,
            "path": path_relative_to(&self.vault_dir, &note.path),
            "title": note.title,
            "type": note.note_type,
            "date": note.date,
            "source": note.source,
            "tags": note.tags,
            "body": compact_body(&note.body, MAX_NOTE_BODY_CHARS),
        });

        serde_json::to_string_pretty(&value)
            .map(AgentToolResult::text)
            .map_err(|e| e.to_string())
    }
}

pub struct ReadExistingWikiTool {
    path: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ReadExistingWikiTool {
    pub fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
        Self {
            path: context.existing_wiki_path.clone().unwrap_or_else(|| {
                context
                    .vault_dir
                    .join("wiki")
                    .join(format!("{}.md", super::raw_notes::safe_name(&context.project)))
            }),
            project: context.project.clone(),
            reporter,
        }
    }
}

#[async_trait]
impl AgentTool for ReadExistingWikiTool {
    fn name(&self) -> &str {
        "read_existing_wiki"
    }

    fn description(&self) -> &str {
        "Read the existing wiki page for this project, if one exists. Use this before finalizing so new output can merge rather than overwrite."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _tool_call_id: &str, _args: Value) -> Result<AgentToolResult, String> {
        report(
            &self.reporter,
            CompileProgressEvent::AgentStatus {
                project: self.project.clone(),
                status: "checking".to_string(),
                detail: "existing wiki".to_string(),
            },
        );
        report(
            &self.reporter,
            CompileProgressEvent::AgentTool {
                project: self.project.clone(),
                tool: self.name().to_string(),
                detail: "checked existing wiki".to_string(),
            },
        );
        match fs::read_to_string(&self.path) {
            Ok(content) => {
                // Strip frontmatter - agent only needs the body content
                let body = super::raw_notes::split_frontmatter(&content).1;
                Ok(AgentToolResult::text(body.trim().to_string()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(AgentToolResult::text("(no existing wiki page)"))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

pub struct FinishWikiTool {
    output: Arc<Mutex<Option<Value>>>,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl FinishWikiTool {
    pub fn new(
        output: Arc<Mutex<Option<Value>>>,
        project: String,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Self {
        Self {
            output,
            project,
            reporter,
        }
    }
}

#[async_trait]
impl AgentTool for FinishWikiTool {
    fn name(&self) -> &str {
        "finish_wiki"
    }

    fn description(&self) -> &str {
        "Submit the final structured wiki extraction. This ends the compile run."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": {"type": "string", "description": "Wiki page title"},
                "should_write": {"type": "boolean", "description": "Whether to write this wiki page"},
                "skip_reason": {"type": "string", "description": "Reason for skipping (when should_write=false)"},
                "content": {"type": "string", "description": "Wiki page content in markdown"},
                "type": {"type": "string", "enum": ["concept", "entity", "topic"], "description": "Wiki page type"},
                "tags": {"type": "array", "items": {"type": "string"}, "description": "Tags for the wiki page (generalized from source tags using glossary)"},
                "summary": {"type": "string", "description": "One-line summary (30-80 chars)"},
                "source": {"type": "string", "description": "Source URL if applicable"}
            },
            "required": ["should_write", "title", "content"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, _tool_call_id: &str, args: Value) -> Result<AgentToolResult, String> {
        let parsed = serde_json::from_value::<AgentWikiOutput>(args.clone())
            .map_err(|e| format!("finish_wiki arguments invalid: {e}"))?;
        validate_agent_output(&parsed)
            .map_err(|e| format!("finish_wiki arguments invalid: {e}"))?;

        let mut output = self.output.lock().map_err(|e| e.to_string())?;
        *output = Some(args);
        report(
            &self.reporter,
            CompileProgressEvent::AgentStatus {
                project: self.project.clone(),
                status: "analyzing".to_string(),
                detail: if parsed.should_write {
                    "preparing wiki".to_string()
                } else {
                    "no durable knowledge".to_string()
                },
            },
        );
        report(
            &self.reporter,
            CompileProgressEvent::AgentTool {
                project: self.project.clone(),
                tool: self.name().to_string(),
                detail: "received final wiki".to_string(),
            },
        );
        Ok(AgentToolResult {
            content: vec![Content::text("wiki accepted")],
            details: Value::Null,
            terminate: true,
        })
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentWikiOutput {
    #[serde(default = "default_should_write")]
    pub should_write: bool,
    #[serde(default)]
    pub skip_reason: Option<String>,
    pub title: String,
    pub content: String,
    #[serde(rename = "type", default)]
    pub page_type: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

fn default_should_write() -> bool {
    true
}

pub fn validate_agent_output(output: &AgentWikiOutput) -> Result<(), super::types::CompileError> {
    if output.title.trim().is_empty() {
        return Err(super::types::CompileError::InvalidModelOutput(
            "title must not be empty".to_string(),
        ));
    }

    if !output.should_write {
        if output
            .skip_reason
            .as_deref()
            .is_none_or(|reason| reason.trim().is_empty())
        {
            return Err(super::types::CompileError::InvalidModelOutput(
                "skip_reason must be set when should_write is false".to_string(),
            ));
        }
        return Ok(());
    }

    if output.content.trim().is_empty() {
        return Err(super::types::CompileError::InvalidModelOutput(
            "content must not be empty when should_write is true".to_string(),
        ));
    }

    Ok(())
}
