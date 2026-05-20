//! Knowledge compiler for raw vault notes.
//!
//! The compiler follows the same shape as the Pi supervisor design:
//! deterministic collection and compaction first, model-agent extraction second.

use crate::config::{Config, MatchaConfigFile};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pi_agent::{run_agent, AgentConfig, AgentTool, AgentToolResult};
use pi_ai::{Content, Message, Model, StreamOptions, ThinkingLevel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use thiserror::Error;

const COMPILE_AGENT_VERSION: &str = "pi-wiki-v2";
const MAX_NOTE_BODY_CHARS: usize = 4_000;

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault not configured")]
    NoVault,
    #[error("vault path does not exist: {0}")]
    MissingVault(String),
    #[error("model is not configured; run `matcha init --model <name>` or set MATCHA_MODEL_NAME")]
    NoModelConfig,
    #[error("agent failed: {0}")]
    Agent(String),
    #[error("model output is invalid: {0}")]
    InvalidModelOutput(String),
}

#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    pub project: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompileResult {
    pub status: String,
    pub projects: Vec<ProjectCompileResult>,
    pub raw_notes: usize,
    pub written: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectCompileResult {
    pub project: String,
    pub raw_notes: usize,
    pub output_path: PathBuf,
    pub fingerprint: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileProgressEvent {
    ScanStarted {
        vault_dir: PathBuf,
        project: Option<String>,
    },
    ScanFinished {
        raw_notes: usize,
        projects: usize,
    },
    ProjectStarted {
        project: String,
        index: usize,
        total: usize,
        raw_notes: usize,
    },
    AgentStarted {
        project: String,
    },
    AgentTool {
        project: String,
        tool: String,
        detail: String,
    },
    ProjectPlanned {
        project: String,
        output_path: PathBuf,
    },
    ProjectSkipped {
        project: String,
        output_path: PathBuf,
    },
    ProjectWritten {
        project: String,
        output_path: PathBuf,
    },
}

pub trait CompileProgressReporter: Send + Sync {
    fn report(&self, event: CompileProgressEvent);
}

#[derive(Debug, Clone)]
struct RawNote {
    path: PathBuf,
    project: String,
    title: String,
    note_type: String,
    source: Option<String>,
    date: Option<String>,
    tags: Vec<String>,
    body: String,
}

#[derive(Debug, Default, Deserialize)]
struct Frontmatter {
    title: Option<String>,
    #[serde(rename = "type")]
    note_type: Option<String>,
    source: Option<String>,
    project: Option<String>,
    date: Option<String>,
    tags: Option<Vec<String>>,
}

struct ProjectContext {
    vault_dir: PathBuf,
    project: String,
    notes: Vec<RawNote>,
}

struct CompiledPage {
    content: String,
}

trait CompileAgent {
    fn compile_project(
        &self,
        context: &ProjectContext,
        now: DateTime<Utc>,
        source_fingerprint: &str,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<CompiledPage>, CompileError>;
}

#[derive(Clone)]
struct ModelConfig {
    provider: String,
    model: String,
    api_key: Option<String>,
    base_url: String,
    context_window: u32,
    max_tokens: u32,
    max_turns: u32,
    thinking: ThinkingLevel,
}

struct PiCompileAgent {
    config: ModelConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentWikiOutput {
    #[serde(default = "default_should_write")]
    should_write: bool,
    #[serde(default)]
    skip_reason: Option<String>,
    title: String,
    summary: Vec<String>,
    decisions: Vec<AgentWikiItem>,
    facts: Vec<AgentWikiItem>,
    tasks: Vec<AgentWikiItem>,
    notes: Vec<AgentWikiItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentWikiItem {
    title: String,
    body: String,
    source_indexes: Vec<usize>,
}

fn default_should_write() -> bool {
    true
}

pub fn compile_vault(
    config: &Config,
    options: &CompileOptions,
    now: DateTime<Utc>,
) -> Result<CompileResult, CompileError> {
    compile_vault_with_agent(config, options, now, None, None)
}

pub fn compile_vault_with_progress(
    config: &Config,
    options: &CompileOptions,
    now: DateTime<Utc>,
    reporter: Arc<dyn CompileProgressReporter>,
) -> Result<CompileResult, CompileError> {
    compile_vault_with_agent(config, options, now, None, Some(reporter))
}

fn compile_vault_with_agent(
    config: &Config,
    options: &CompileOptions,
    now: DateTime<Utc>,
    injected_agent: Option<&dyn CompileAgent>,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
) -> Result<CompileResult, CompileError> {
    let vault_dir = config.vault_dir.as_deref().ok_or(CompileError::NoVault)?;
    let vault_path = Path::new(vault_dir);
    if !vault_path.is_dir() {
        return Err(CompileError::MissingVault(vault_dir.to_string()));
    }

    report(
        &reporter,
        CompileProgressEvent::ScanStarted {
            vault_dir: vault_path.to_path_buf(),
            project: options.project.clone(),
        },
    );

    let raw_dir = vault_path.join("raw");
    let notes = collect_raw_notes(&raw_dir, options.project.as_deref())?;
    let raw_notes = notes.len();
    let groups = group_notes(notes, vault_path);
    let total_projects = groups.len();

    report(
        &reporter,
        CompileProgressEvent::ScanFinished {
            raw_notes,
            projects: total_projects,
        },
    );

    let mut projects = Vec::new();
    let mut written = 0;
    let mut skipped = 0;
    let mut pi_agent: Option<PiCompileAgent> = None;

    for (index, context) in groups.into_iter().enumerate() {
        let fingerprint = source_fingerprint(&context);
        let output_path = vault_path
            .join("wiki")
            .join(format!("{}.md", safe_name(&context.project)));

        report(
            &reporter,
            CompileProgressEvent::ProjectStarted {
                project: context.project.clone(),
                index: index + 1,
                total: total_projects,
                raw_notes: context.notes.len(),
            },
        );

        let action = if options.dry_run {
            report(
                &reporter,
                CompileProgressEvent::ProjectPlanned {
                    project: context.project.clone(),
                    output_path: output_path.clone(),
                },
            );
            "planned".to_string()
        } else if output_path.exists()
            && existing_source_fingerprint(&output_path).as_deref() == Some(&fingerprint)
        {
            skipped += 1;
            report(
                &reporter,
                CompileProgressEvent::ProjectSkipped {
                    project: context.project.clone(),
                    output_path: output_path.clone(),
                },
            );
            "skipped".to_string()
        } else {
            let compiled = if let Some(agent) = injected_agent {
                agent.compile_project(&context, now, &fingerprint, reporter.clone())?
            } else {
                if pi_agent.is_none() {
                    pi_agent = Some(PiCompileAgent::from_env()?);
                }
                report(
                    &reporter,
                    CompileProgressEvent::AgentStarted {
                        project: context.project.clone(),
                    },
                );
                pi_agent
                    .as_ref()
                    .expect("Pi compile agent initialized")
                    .compile_project(&context, now, &fingerprint, reporter.clone())?
            };
            if let Some(compiled) = compiled {
                write_file_atomic(&output_path, &compiled.content)?;
                written += 1;
                report(
                    &reporter,
                    CompileProgressEvent::ProjectWritten {
                        project: context.project.clone(),
                        output_path: output_path.clone(),
                    },
                );
                "written".to_string()
            } else {
                skipped += 1;
                report(
                    &reporter,
                    CompileProgressEvent::ProjectSkipped {
                        project: context.project.clone(),
                        output_path: output_path.clone(),
                    },
                );
                "skipped-no-durable-knowledge".to_string()
            }
        };

        projects.push(ProjectCompileResult {
            project: context.project,
            raw_notes: context.notes.len(),
            output_path,
            fingerprint,
            action,
        });
    }

    Ok(CompileResult {
        status: "compiled".to_string(),
        projects,
        raw_notes,
        written,
        skipped,
    })
}

fn report(reporter: &Option<Arc<dyn CompileProgressReporter>>, event: CompileProgressEvent) {
    if let Some(reporter) = reporter {
        reporter.report(event);
    }
}

impl ModelConfig {
    fn from_env() -> Result<Self, CompileError> {
        let file_config = crate::config::load_matcha_config_file().ok();
        Self::from_env_and_file(file_config.as_ref())
    }

    fn from_env_and_file(file_config: Option<&MatchaConfigFile>) -> Result<Self, CompileError> {
        let model_file = file_config.and_then(|config| config.model.as_ref());
        let compile_file = file_config.and_then(|config| config.compile.as_ref());

        let model = env_value("MATCHA_MODEL_NAME")
            .or_else(|| model_file.and_then(|model| file_value(model.name.as_deref())))
            .ok_or(CompileError::NoModelConfig)?;
        let provider = env_value("MATCHA_MODEL_PROVIDER")
            .or_else(|| model_file.and_then(|model| file_value(model.provider.as_deref())))
            .unwrap_or_else(|| "openai".to_string());
        let api_key = env_value("MATCHA_MODEL_API_KEY")
            .or_else(|| model_file.and_then(|model| file_value(model.api_key.as_deref())));
        let base_url = env_value("MATCHA_MODEL_BASE_URL")
            .or_else(|| model_file.and_then(|model| file_value(model.base_url.as_deref())))
            .unwrap_or_else(|| default_base_url(&provider));
        let context_window = env_u32("MATCHA_MODEL_CONTEXT_WINDOW")
            .or_else(|| model_file.and_then(|model| model.context_window))
            .unwrap_or(128_000);
        let max_tokens = env_u32("MATCHA_MODEL_MAX_TOKENS")
            .or_else(|| model_file.and_then(|model| model.max_tokens))
            .unwrap_or(8_192);
        let max_turns = env_u32("MATCHA_COMPILE_MAX_TURNS")
            .or_else(|| compile_file.and_then(|compile| compile.max_turns))
            .unwrap_or(12);
        let thinking = env_value("MATCHA_MODEL_THINKING")
            .or_else(|| model_file.and_then(|model| file_value(model.thinking.as_deref())))
            .as_deref()
            .map(parse_thinking_level)
            .unwrap_or(ThinkingLevel::Medium);

        Ok(Self {
            provider,
            model,
            api_key,
            base_url,
            context_window,
            max_tokens,
            max_turns,
            thinking,
        })
    }

    fn summary(&self) -> ModelSummary {
        ModelSummary {
            provider: self.provider.clone(),
            name: self.model.clone(),
            base_url: self.base_url.clone(),
            context_window: self.context_window,
            max_tokens: self.max_tokens,
            max_turns: self.max_turns,
            thinking: thinking_name(self.thinking).to_string(),
            api_key_configured: self.api_key.is_some(),
        }
    }
}

pub fn model_summary_from_config_file(
    file_config: &MatchaConfigFile,
) -> Result<ModelSummary, CompileError> {
    let config = ModelConfig::from_env_and_file(Some(file_config))?;
    Ok(config.summary())
}

pub fn model_summary_from_env() -> Result<ModelSummary, CompileError> {
    let config = ModelConfig::from_env()?;
    Ok(config.summary())
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSummary {
    pub provider: String,
    pub name: String,
    pub base_url: String,
    pub context_window: u32,
    pub max_tokens: u32,
    pub max_turns: u32,
    pub thinking: String,
    pub api_key_configured: bool,
}

fn env_value(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_u32(key: &str) -> Option<u32> {
    env::var(key)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn file_value(value: Option<&str>) -> Option<String> {
    non_empty(value).map(ToOwned::to_owned)
}

impl PiCompileAgent {
    fn from_env() -> Result<Self, CompileError> {
        let config = ModelConfig::from_env()?;
        Ok(Self { config })
    }
}

impl CompileAgent for PiCompileAgent {
    fn compile_project(
        &self,
        context: &ProjectContext,
        now: DateTime<Utc>,
        source_fingerprint: &str,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<CompiledPage>, CompileError> {
        let runtime =
            tokio::runtime::Runtime::new().map_err(|e| CompileError::Agent(e.to_string()))?;
        runtime.block_on(self.compile_project_async(context, now, source_fingerprint, reporter))
    }
}

impl PiCompileAgent {
    async fn compile_project_async(
        &self,
        context: &ProjectContext,
        now: DateTime<Utc>,
        source_fingerprint: &str,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<CompiledPage>, CompileError> {
        let final_output = Arc::new(Mutex::new(None));
        let tools: Vec<Arc<dyn AgentTool>> = vec![
            Arc::new(ListRawNotesTool::new(context, reporter.clone())),
            Arc::new(ReadRawNoteTool::new(context, reporter.clone())),
            Arc::new(ReadExistingWikiTool::new(context, reporter.clone())),
            Arc::new(FinishWikiTool::new(
                final_output.clone(),
                context.project.clone(),
                reporter.clone(),
            )),
        ];

        let mut config = AgentConfig::new(self.config.model_descriptor(), compiler_system_prompt())
            .with_tools(tools)
            .with_max_turns(self.config.max_turns)
            .with_thinking(self.config.thinking);
        config.stream_options = StreamOptions {
            temperature: Some(0.2),
            max_tokens: Some(self.config.max_tokens),
            api_key: self.config.api_key.clone(),
            base_url: Some(self.config.base_url.clone()),
            ..StreamOptions::default()
        };

        let run = run_agent(
            &config,
            Message::user_text(build_project_prompt(context)),
            None,
        )
        .await
        .map_err(|e| CompileError::Agent(e.to_string()))?;

        if run.stopped_at_turn_limit {
            return Err(CompileError::Agent(
                "compile agent stopped at turn limit".to_string(),
            ));
        }

        let output = final_output
            .lock()
            .map_err(|e| CompileError::Agent(e.to_string()))?
            .clone()
            .ok_or_else(|| {
                // Build a diagnostic message from run.messages to aid debugging.
                let mut msg = "compile agent did not call finish_wiki".to_string();
                msg.push_str(&format!(
                    " ({} messages, stopped_at_limit={})",
                    run.messages.len(),
                    run.stopped_at_turn_limit
                ));
                for (i, m) in run.messages.iter().enumerate() {
                    match m {
                        Message::User { .. } => {}
                        Message::Assistant(am) => {
                            for c in &am.content {
                                match c {
                                    pi_ai::Content::Text { text } => {
                                        let t: String = text.chars().take(200).collect();
                                        msg.push_str(&format!("\n  [{}] text: {}", i, t));
                                    }
                                    pi_ai::Content::ToolCall { name, .. } => {
                                        msg.push_str(&format!("\n  [{}] tool_call: {}", i, name));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Message::ToolResult(_) => {}
                    }
                }
                CompileError::InvalidModelOutput(msg)
            })?;
        let output = serde_json::from_value::<AgentWikiOutput>(output)
            .map_err(|e| CompileError::InvalidModelOutput(e.to_string()))?;
        validate_agent_output(&output)?;
        if !output.should_write {
            return Ok(None);
        }

        render_compiled_page(
            context,
            &output,
            now,
            source_fingerprint,
            &context.vault_dir,
        )
        .map(Some)
    }
}

impl ModelConfig {
    fn model_descriptor(&self) -> Model {
        match self.provider.as_str() {
            "anthropic" => Model {
                id: self.model.clone(),
                name: self.model.clone(),
                api: "anthropic-messages".to_string(),
                provider: "anthropic".to_string(),
                base_url: self.base_url.clone(),
                reasoning: true,
                context_window: self.context_window,
                max_tokens: self.max_tokens,
            },
            "google" | "gemini" => Model {
                id: self.model.clone(),
                name: self.model.clone(),
                api: "google-generative-ai".to_string(),
                provider: "google".to_string(),
                base_url: self.base_url.clone(),
                reasoning: false,
                context_window: self.context_window,
                max_tokens: self.max_tokens,
            },
            provider => Model::openai_compat(
                provider.to_string(),
                self.model.clone(),
                self.base_url.clone(),
                self.context_window,
                self.max_tokens,
            ),
        }
    }
}

fn default_base_url(provider: &str) -> String {
    match provider {
        "anthropic" => "https://api.anthropic.com".to_string(),
        "google" | "gemini" => "https://generativelanguage.googleapis.com".to_string(),
        _ => "https://api.openai.com/v1".to_string(),
    }
}

fn parse_thinking_level(value: &str) -> ThinkingLevel {
    match value {
        "minimal" => ThinkingLevel::Minimal,
        "low" => ThinkingLevel::Low,
        "medium" => ThinkingLevel::Medium,
        "high" => ThinkingLevel::High,
        "xhigh" => ThinkingLevel::Xhigh,
        _ => ThinkingLevel::Off,
    }
}

fn thinking_name(value: ThinkingLevel) -> &'static str {
    match value {
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
        ThinkingLevel::Off => "off",
    }
}

fn collect_raw_notes(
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

fn collect_markdown_paths(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<(), CompileError> {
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

fn parse_raw_note(path: &Path, fallback_project: &str, content: &str) -> RawNote {
    let (frontmatter, body) = split_frontmatter(content);
    let parsed = frontmatter
        .and_then(|yaml| serde_yaml::from_str::<Frontmatter>(yaml).ok())
        .unwrap_or_default();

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
        body: body.trim().to_string(),
    }
}

fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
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

fn group_notes(notes: Vec<RawNote>, vault_dir: &Path) -> Vec<ProjectContext> {
    let mut groups: BTreeMap<String, Vec<RawNote>> = BTreeMap::new();
    for note in notes {
        groups.entry(note.project.clone()).or_default().push(note);
    }

    groups
        .into_iter()
        .map(|(project, notes)| ProjectContext {
            vault_dir: vault_dir.to_path_buf(),
            project,
            notes,
        })
        .collect()
}

fn project_from_path(raw_dir: &Path, path: &Path) -> String {
    path.strip_prefix(raw_dir)
        .ok()
        .and_then(|relative| relative.components().next())
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "inbox".to_string())
}

struct ListRawNotesTool {
    notes: Vec<RawNote>,
    vault_dir: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ListRawNotesTool {
    fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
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

struct ReadRawNoteTool {
    notes: Vec<RawNote>,
    vault_dir: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ReadRawNoteTool {
    fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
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

struct ReadExistingWikiTool {
    path: PathBuf,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl ReadExistingWikiTool {
    fn new(context: &ProjectContext, reporter: Option<Arc<dyn CompileProgressReporter>>) -> Self {
        Self {
            path: context
                .vault_dir
                .join("wiki")
                .join(format!("{}.md", safe_name(&context.project))),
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
            CompileProgressEvent::AgentTool {
                project: self.project.clone(),
                tool: self.name().to_string(),
                detail: "checked existing wiki".to_string(),
            },
        );
        match fs::read_to_string(&self.path) {
            Ok(content) => Ok(AgentToolResult::text(content)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(AgentToolResult::text("(no existing wiki page)"))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

struct FinishWikiTool {
    output: Arc<Mutex<Option<Value>>>,
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
}

impl FinishWikiTool {
    fn new(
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
        let item_schema = json!({
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "source_indexes": {
                    "type": "array",
                    "items": {"type": "integer", "minimum": 1},
                    "minItems": 1
                }
            },
            "required": ["title", "body", "source_indexes"],
            "additionalProperties": false
        });

        json!({
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "should_write": {"type": "boolean"},
                "skip_reason": {"type": "string"},
                "summary": {
                    "type": "array",
                    "items": {"type": "string"}
                },
                "decisions": {"type": "array", "items": item_schema},
                "facts": {"type": "array", "items": item_schema},
                "tasks": {"type": "array", "items": item_schema},
                "notes": {"type": "array", "items": item_schema}
            },
            "required": ["should_write", "title", "summary", "decisions", "facts", "tasks", "notes"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, _tool_call_id: &str, args: Value) -> Result<AgentToolResult, String> {
        let mut output = self.output.lock().map_err(|e| e.to_string())?;
        *output = Some(args);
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

fn compiler_system_prompt() -> &'static str {
    r#"You are the Matcha Wiki Compiler agent.

Your job is to compile raw captured notes into a durable LLM wiki page.

The wiki is not a transcript archive. It is a long-term knowledge layer for future LLM agents.

Rules:
- Treat raw notes as source-of-truth inputs. Do not modify or invent beyond them.
- Select only durable, reusable, generalized knowledge for the wiki.
- Compile concepts, definitions, stable facts, durable decisions, reusable patterns, constraints, and open questions that future agents should not rediscover.
- Do not copy every raw item into the wiki. Skip transient status updates, one-off progress logs, greetings, short acknowledgements, purely local command output, and details that are only useful inside the original session.
- If the raw notes contain no durable wiki-worthy knowledge, call finish_wiki with should_write=false, a short skip_reason, and empty extracted sections.
- Merge duplicates and repeated wording.
- If a new source contradicts the existing wiki, preserve the disagreement instead of silently replacing one side.
- Do not invent information that is not in the raw notes.
- Every extracted item must cite one or more raw note source_indexes.
- Use list_raw_notes first.
- Use read_raw_note to inspect raw note bodies before extracting knowledge.
- Use read_existing_wiki before finalizing, so you can merge with existing wiki content.
- Finish only by calling finish_wiki with the final structured wiki JSON.
- Do not answer with Markdown as the final result. The host only accepts finish_wiki."#
}

fn build_project_prompt(context: &ProjectContext) -> String {
    let mut prompt = String::new();
    prompt.push_str(&format!("Project: {}\n", context.project));
    prompt.push_str(&format!("Raw note count: {}\n\n", context.notes.len()));
    prompt.push_str("Compile this project into an LLM wiki page only if the raw notes contain durable knowledge worth preserving.\n");
    prompt.push_str("You have tools to list raw notes, read each raw note, read the existing wiki page, and submit the final wiki.\n");
    prompt.push_str("The final wiki must preserve source indexes for every extracted item. Prefer fewer, higher-signal items over exhaustive summarization.\n");
    prompt
}

fn compact_body(body: &str, max_chars: usize) -> String {
    if body.chars().count() <= max_chars {
        return body.to_string();
    }
    let mut compacted = body.chars().take(max_chars).collect::<String>();
    compacted.push_str("\n[truncated]");
    compacted
}

#[cfg(test)]
fn parse_agent_output(content: &str) -> Result<AgentWikiOutput, CompileError> {
    let output = serde_json::from_str::<AgentWikiOutput>(content)
        .map_err(|e| CompileError::InvalidModelOutput(e.to_string()))?;
    validate_agent_output(&output)?;
    Ok(output)
}

fn validate_agent_output(output: &AgentWikiOutput) -> Result<(), CompileError> {
    if output.title.trim().is_empty() {
        return Err(CompileError::InvalidModelOutput(
            "title must not be empty".to_string(),
        ));
    }

    if !output.should_write {
        if output
            .skip_reason
            .as_deref()
            .is_none_or(|reason| reason.trim().is_empty())
        {
            return Err(CompileError::InvalidModelOutput(
                "skip_reason must be set when should_write is false".to_string(),
            ));
        }
        if !output.decisions.is_empty()
            || !output.facts.is_empty()
            || !output.tasks.is_empty()
            || !output.notes.is_empty()
        {
            return Err(CompileError::InvalidModelOutput(
                "skipped output must not contain extracted items".to_string(),
            ));
        }
        return Ok(());
    }

    if output.summary.is_empty() || output.summary.iter().any(|item| item.trim().is_empty()) {
        return Err(CompileError::InvalidModelOutput(
            "summary must contain non-empty items".to_string(),
        ));
    }

    for (section, items) in [
        ("decisions", &output.decisions),
        ("facts", &output.facts),
        ("tasks", &output.tasks),
        ("notes", &output.notes),
    ] {
        for item in items {
            if item.title.trim().is_empty() || item.body.trim().is_empty() {
                return Err(CompileError::InvalidModelOutput(format!(
                    "{} items require title and body",
                    section
                )));
            }
            if item.source_indexes.is_empty() {
                return Err(CompileError::InvalidModelOutput(format!(
                    "{} item '{}' has no source indexes",
                    section, item.title
                )));
            }
        }
    }

    Ok(())
}

fn render_compiled_page(
    context: &ProjectContext,
    output: &AgentWikiOutput,
    now: DateTime<Utc>,
    source_fingerprint: &str,
    vault_dir: &Path,
) -> Result<CompiledPage, CompileError> {
    validate_source_indexes(output, context.notes.len())?;

    let mut content = String::new();
    let compiled_at = now.to_rfc3339();

    content.push_str("---\n");
    content.push_str(&format!("title: {}\n", yaml_string(&output.title)));
    content.push_str("type: wiki\n");
    content.push_str(&format!("project: {}\n", yaml_string(&context.project)));
    content.push_str(&format!("compiled_at: {}\n", compiled_at));
    content.push_str(&format!("compiler: {}\n", COMPILE_AGENT_VERSION));
    content.push_str(&format!("source_count: {}\n", context.notes.len()));
    content.push_str(&format!("source_fingerprint: {}\n", source_fingerprint));
    content.push_str("---\n\n");

    content.push_str(&format!("# {}\n\n", output.title));
    content.push_str("## Summary\n\n");
    for item in &output.summary {
        content.push_str(&format!("- {}\n", escape_markdown_inline(item)));
    }
    content.push('\n');

    render_items(
        &mut content,
        "Decisions",
        &output.decisions,
        context,
        vault_dir,
    );
    render_items(&mut content, "Facts", &output.facts, context, vault_dir);
    render_items(&mut content, "Tasks", &output.tasks, context, vault_dir);
    render_items(&mut content, "Notes", &output.notes, context, vault_dir);

    content.push_str("## Source Notes\n\n");
    for (index, note) in context.notes.iter().enumerate() {
        content.push_str(&format!(
            "- [{}] [{}]({})\n",
            index + 1,
            escape_markdown_link_text(&note.title),
            path_relative_to(vault_dir, &note.path)
        ));
    }

    Ok(CompiledPage { content })
}

fn validate_source_indexes(
    output: &AgentWikiOutput,
    source_count: usize,
) -> Result<(), CompileError> {
    for item in output
        .decisions
        .iter()
        .chain(output.facts.iter())
        .chain(output.tasks.iter())
        .chain(output.notes.iter())
    {
        for index in &item.source_indexes {
            if *index == 0 || *index > source_count {
                return Err(CompileError::InvalidModelOutput(format!(
                    "source index {} is out of range 1..={}",
                    index, source_count
                )));
            }
        }
    }
    Ok(())
}

fn render_items(
    content: &mut String,
    heading: &str,
    items: &[AgentWikiItem],
    context: &ProjectContext,
    vault_dir: &Path,
) {
    content.push_str(&format!("## {}\n\n", heading));
    if items.is_empty() {
        content.push_str("- None found.\n\n");
        return;
    }

    for item in items {
        content.push_str(&format!(
            "- **{}**: {}",
            escape_markdown_inline(&item.title),
            escape_markdown_inline(&item.body)
        ));
        content.push_str(" Sources:");
        for source_index in &item.source_indexes {
            let note = &context.notes[*source_index - 1];
            content.push_str(&format!(
                " [{}]({})",
                source_index,
                path_relative_to(vault_dir, &note.path)
            ));
        }
        content.push('\n');
    }
    content.push('\n');
}

fn source_fingerprint(context: &ProjectContext) -> String {
    let mut input = String::new();
    input.push_str(COMPILE_AGENT_VERSION);
    input.push('\n');
    input.push_str(&context.project);
    input.push('\n');
    for note in &context.notes {
        input.push_str(&note.path.to_string_lossy());
        input.push('\n');
        input.push_str(&note.title);
        input.push('\n');
        input.push_str(&note.note_type);
        input.push('\n');
        input.push_str(note.source.as_deref().unwrap_or(""));
        input.push('\n');
        input.push_str(note.date.as_deref().unwrap_or(""));
        input.push('\n');
        input.push_str(&note.tags.join(","));
        input.push('\n');
        input.push_str(&note.body);
        input.push('\n');
    }
    hash_text(&input)
}

fn existing_source_fingerprint(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let (frontmatter, _) = split_frontmatter(&content);
    let yaml = frontmatter?;
    let value: serde_yaml::Value = serde_yaml::from_str(yaml).ok()?;
    value
        .get("source_fingerprint")
        .and_then(|value| value.as_str())
        .map(ToString::to_string)
}

fn path_relative_to(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn write_file_atomic(path: &Path, content: &str) -> Result<(), CompileError> {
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
        "inbox".to_string()
    } else {
        truncate_file_stem(trimmed, 80)
    }
}

fn truncate_file_stem(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn yaml_string(s: &str) -> String {
    if s.contains(':') || s.contains('#') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn escape_markdown_inline(value: &str) -> String {
    value.replace('\n', " ").replace('|', "\\|")
}

fn escape_markdown_link_text(value: &str) -> String {
    escape_markdown_inline(value)
        .replace('[', "\\[")
        .replace(']', "\\]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VaultSource;
    use chrono::TimeZone;
    use tempfile::TempDir;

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
            now: DateTime<Utc>,
            source_fingerprint: &str,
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
                source_fingerprint,
                context
                    .notes
                    .first()
                    .and_then(|note| note.path.ancestors().nth(3))
                    .unwrap_or_else(|| Path::new("")),
            )
            .map(Some)
        }
    }

    fn test_config(vault_dir: &str) -> Config {
        Config::new(Some(vault_dir.to_string()), VaultSource::EnvVar)
    }

    fn stub_agent() -> StubAgent {
        StubAgent {
            output: r#"{
                "should_write": true,
                "title": "matcha wiki",
                "summary": ["Matcha records raw notes and compiles them into wiki pages."],
                "decisions": [{"title":"Use Rust","body":"Use Rust for the write gateway.","source_indexes":[1]}],
                "facts": [{"title":"Raw routing","body":"Project notes are written under raw project folders.","source_indexes":[2]}],
                "tasks": [],
                "notes": []
            }"#,
        }
    }

    #[test]
    fn compiles_raw_notes_by_project_with_agent_output() {
        let tmp = TempDir::new().unwrap();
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
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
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
        assert!(compiled.contains("type: wiki"));
        assert!(!compiled.contains("status: compiled"));
        assert!(!compiled.contains("date: 2026-05-19"));
        assert!(compiled.contains("compiled_at:"));
        assert!(compiled.contains("compiler: pi-wiki-v2"));
        assert!(compiled.contains("source_fingerprint:"));
        assert!(compiled.contains("## Decisions"));
        assert!(compiled.contains("Use Rust for the write gateway."));
        assert!(compiled.contains("Sources: [1](raw/matcha/decision.md)"));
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
        let raw_dir = tmp.path().join("raw").join("matcha");
        fs::create_dir_all(&raw_dir).unwrap();
        fs::write(raw_dir.join("one.md"), "ok thanks").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let skip_agent = StubAgent {
            output: r#"{
                "should_write": false,
                "skip_reason": "Only transient acknowledgement.",
                "title": "matcha wiki",
                "summary": [],
                "decisions": [],
                "facts": [],
                "tasks": [],
                "notes": []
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
        let raw_dir = tmp.path().join("raw").join("inbox");
        fs::create_dir_all(&raw_dir).unwrap();
        fs::write(raw_dir.join("note.md"), "body").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let result = compile_vault_with_agent(
            &config,
            &CompileOptions {
                dry_run: true,
                project: None,
            },
            now,
            None,
            None,
        )
        .unwrap();

        assert_eq!(result.projects[0].action, "planned");
        assert!(!tmp.path().join("wiki").join("inbox.md").exists());
    }

    #[test]
    fn dry_run_reports_compile_progress() {
        let tmp = TempDir::new().unwrap();
        let raw_dir = tmp.path().join("raw").join("matcha");
        fs::create_dir_all(&raw_dir).unwrap();
        fs::write(raw_dir.join("note.md"), "body").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let recorder = Arc::new(RecordingReporter::default());
        let reporter: Arc<dyn CompileProgressReporter> = recorder.clone();

        compile_vault_with_progress(
            &config,
            &CompileOptions {
                dry_run: true,
                project: None,
            },
            now,
            reporter,
        )
        .unwrap();

        let events = recorder.events.lock().unwrap();
        assert!(matches!(
            events.first(),
            Some(CompileProgressEvent::ScanStarted { .. })
        ));
        assert!(events.iter().any(|event| matches!(
            event,
            CompileProgressEvent::ScanFinished {
                raw_notes: 1,
                projects: 1
            }
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            CompileProgressEvent::ProjectPlanned { project, .. } if project == "matcha"
        )));
    }

    #[test]
    fn project_filter_compiles_only_one_project() {
        let tmp = TempDir::new().unwrap();
        fs::create_dir_all(tmp.path().join("raw").join("matcha")).unwrap();
        fs::create_dir_all(tmp.path().join("raw").join("other")).unwrap();
        fs::write(tmp.path().join("raw/matcha/one.md"), "matcha body").unwrap();
        fs::write(tmp.path().join("raw/matcha/two.md"), "matcha body two").unwrap();
        fs::write(tmp.path().join("raw/other/two.md"), "other body").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let result = compile_vault_with_agent(
            &config,
            &CompileOptions {
                project: Some("matcha".to_string()),
                dry_run: false,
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
        let raw_dir = tmp.path().join("raw").join("matcha");
        fs::create_dir_all(&raw_dir).unwrap();
        fs::write(raw_dir.join("one.md"), "stable body").unwrap();
        fs::write(raw_dir.join("two.md"), "stable body two").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let first_now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let second_now = Utc.with_ymd_and_hms(2026, 5, 20, 10, 0, 0).unwrap();

        let first = compile_vault_with_agent(
            &config,
            &CompileOptions::default(),
            first_now,
            Some(&stub_agent()),
            None,
        )
        .unwrap();
        let second =
            compile_vault_with_agent(&config, &CompileOptions::default(), second_now, None, None)
                .unwrap();

        assert_eq!(first.written, 1);
        assert_eq!(second.written, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(
            first.projects[0].fingerprint,
            second.projects[0].fingerprint
        );
    }

    #[test]
    fn invalid_source_index_is_rejected() {
        let tmp = TempDir::new().unwrap();
        let raw_dir = tmp.path().join("raw").join("matcha");
        fs::create_dir_all(&raw_dir).unwrap();
        fs::write(raw_dir.join("one.md"), "body").unwrap();

        let config = test_config(tmp.path().to_str().unwrap());
        let now = Utc.with_ymd_and_hms(2026, 5, 19, 10, 0, 0).unwrap();
        let bad_agent = StubAgent {
            output: r#"{
                "should_write": true,
                "title": "bad wiki",
                "summary": ["summary"],
                "decisions": [{"title":"bad","body":"bad","source_indexes":[2]}],
                "facts": [],
                "tasks": [],
                "notes": []
            }"#,
        };

        let result = compile_vault_with_agent(
            &config,
            &CompileOptions::default(),
            now,
            Some(&bad_agent),
            None,
        );

        assert!(matches!(result, Err(CompileError::InvalidModelOutput(_))));
    }

    #[test]
    fn parse_agent_output_rejects_empty_summary() {
        let output = parse_agent_output(
            r#"{
                "should_write": true,
                "title": "bad wiki",
                "summary": [],
                "decisions": [],
                "facts": [],
                "tasks": [],
                "notes": []
            }"#,
        );

        assert!(matches!(output, Err(CompileError::InvalidModelOutput(_))));
    }
}
