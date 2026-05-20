use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) const COMPILE_AGENT_VERSION: &str = "pi-wiki-v2";
pub(crate) const MAX_NOTE_BODY_CHARS: usize = 4_000;

#[derive(Debug, thiserror::Error)]
pub enum CompileError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault not configured")]
    NoVault,
    #[error("vault path does not exist: {0}")]
    MissingVault(String),
    #[error("vault is missing required file: {0}; run `matcha init` to create it")]
    MissingVaultFile(String),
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
    pub files: Vec<String>,
    pub dry_run: bool,
    pub debug: bool,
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
    pub action: String,
}

/// Verbosity level for compile progress output.
///
/// Each level includes all events from lower levels.
/// - `Quiet`: only final result summary
/// - `Normal`: flow skeleton — config, scan, project start/end
/// - `Verbose`: all detail — agent tool calls, fingerprint checks, wiki structure
/// - `Debug`: agent-internal events (turn start/end, raw messages)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verbosity {
    Quiet = 0,
    Normal = 1,
    Verbose = 2,
    Debug = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileProgressEvent {
    /// Normal: resolved config at start of compile.
    ConfigLoaded {
        vault_dir: PathBuf,
        model: String,
        provider: String,
    },
    /// Normal: scan phase started.
    ScanStarted {
        vault_dir: PathBuf,
        project: Option<String>,
    },
    /// Verbose: raw notes collected from disk.
    RawNotesCollected {
        count: usize,
    },
    /// Verbose: existing wiki structure scanned.
    WikiStructureCollected {
        wiki_pages: usize,
        known_projects: usize,
    },
    /// Normal: scan phase finished with grouping result.
    ScanFinished {
        raw_notes: usize,
        projects: usize,
    },
    /// Normal: project compile started.
    ProjectStarted {
        project: String,
        index: usize,
        total: usize,
        raw_notes: usize,
    },
    /// Normal: agent started for project.
    AgentStarted {
        project: String,
    },
    /// Verbose: agent called a tool.
    AgentTool {
        project: String,
        tool: String,
        detail: String,
    },
    /// Verbose: group planned as candidate.
    GroupPlanned {
        project: String,
        raw_notes: usize,
        reason: String,
    },
    /// Normal: group skipped (no structure match).
    GroupSkipped {
        project: String,
        raw_notes: usize,
        reason: String,
    },
    /// Verbose: notes skipped because they are already compiled and unchanged.
    NotesAlreadyCompiled {
        project: String,
        count: usize,
    },
    /// Debug: raw agent event.
    AgentDebug {
        project: String,
        detail: String,
    },
    /// Normal: agent status update (reading/checking/analyzing).
    AgentStatus {
        project: String,
        status: String,
        detail: String,
    },
    /// Normal: project planned (dry-run).
    ProjectPlanned {
        project: String,
        output_path: PathBuf,
    },
    /// Normal: project skipped (unchanged or no knowledge).
    ProjectSkipped {
        project: String,
        output_path: PathBuf,
    },
    /// Normal: project written.
    ProjectWritten {
        project: String,
        output_path: PathBuf,
    },
}

impl CompileProgressEvent {
    /// Returns the minimum verbosity level required to display this event.
    pub fn verbosity(&self) -> Verbosity {
        match self {
            Self::ConfigLoaded { .. } => Verbosity::Normal,
            Self::ScanStarted { .. } => Verbosity::Normal,
            Self::RawNotesCollected { .. } => Verbosity::Verbose,
            Self::WikiStructureCollected { .. } => Verbosity::Verbose,
            Self::ScanFinished { .. } => Verbosity::Normal,
            Self::ProjectStarted { .. } => Verbosity::Normal,
            Self::AgentStarted { .. } => Verbosity::Normal,
            Self::AgentTool { .. } => Verbosity::Verbose,
            Self::GroupPlanned { .. } => Verbosity::Verbose,
            Self::GroupSkipped { .. } => Verbosity::Normal,
            Self::NotesAlreadyCompiled { .. } => Verbosity::Verbose,
            Self::AgentDebug { .. } => Verbosity::Debug,
            Self::AgentStatus { .. } => Verbosity::Normal,
            Self::ProjectPlanned { .. } => Verbosity::Normal,
            Self::ProjectSkipped { .. } => Verbosity::Normal,
            Self::ProjectWritten { .. } => Verbosity::Normal,
        }
    }
}

pub trait CompileProgressReporter: Send + Sync {
    fn report(&self, event: CompileProgressEvent);
}

pub trait CompileAgent {
    fn compile_project(
        &self,
        context: &super::grouping::ProjectContext,
        now: chrono::DateTime<chrono::Utc>,
        debug: bool,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<super::render::CompiledPage>, CompileError>;
}

pub fn report(reporter: &Option<Arc<dyn CompileProgressReporter>>, event: CompileProgressEvent) {
    if let Some(reporter) = reporter {
        reporter.report(event);
    }
}
