use chrono::{DateTime, Utc};
use pi_agent::{run_agent, AgentConfig, AgentEvent, AgentTool};
use pi_ai::{Content, Message, StreamOptions};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::agent_tools::{
    AgentWikiOutput, FinishWikiTool, ListRawNotesTool, ReadExistingWikiTool, ReadRawNoteTool,
    validate_agent_output,
};
use super::grouping::ProjectContext;
use super::model_config::ModelConfig;
use super::render::{render_compiled_page, CompiledPage};
use super::types::{report, CompileAgent, CompileError, CompileProgressEvent, CompileProgressReporter};

pub(crate) struct PiCompileAgent {
    pub config: ModelConfig,
    pub schema: String,
    pub glossary: String,
    pub agents: String,
}

impl PiCompileAgent {
    pub fn from_env(schema: String, glossary: String, agents: String) -> Result<Self, CompileError> {
        let config = ModelConfig::from_env()?;
        Ok(Self { config, schema, glossary, agents })
    }
}

impl CompileAgent for PiCompileAgent {
    fn compile_project(
        &self,
        context: &ProjectContext,
        now: DateTime<Utc>,
        debug: bool,
        reporter: Option<Arc<dyn CompileProgressReporter>>,
    ) -> Result<Option<CompiledPage>, CompileError> {
        let runtime =
            tokio::runtime::Runtime::new().map_err(|e| CompileError::Agent(e.to_string()))?;
        runtime.block_on(self.compile_project_async(context, now, debug, reporter))
    }
}

impl PiCompileAgent {
    async fn compile_project_async(
        &self,
        context: &ProjectContext,
        now: DateTime<Utc>,
        debug: bool,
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

        let mut config = AgentConfig::new(self.config.model_descriptor(), compiler_system_prompt(&self.schema, &self.glossary, &self.agents))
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

        let (events, debug_task) = if debug {
            let (tx, task) = debug_event_channel(context.project.clone(), reporter.clone());
            (Some(tx), Some(task))
        } else {
            (None, None)
        };
        let run_result = run_agent(
            &config,
            Message::user_text(build_project_prompt(context)),
            events,
        )
        .await;
        if let Some(task) = debug_task {
            let _ = task.await;
        }
        let run = run_result.map_err(|e| CompileError::Agent(e.to_string()))?;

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

        render_compiled_page(context, &output, now, &context.vault_dir).map(|page| {
            Some(CompiledPage {
                content: page.content,
                used_source_indexes: HashSet::new(),
            })
        })
    }
}

fn debug_event_channel(
    project: String,
    reporter: Option<Arc<dyn CompileProgressReporter>>,
) -> (mpsc::UnboundedSender<AgentEvent>, JoinHandle<()>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let Some(detail) = describe_agent_event(event) {
                report(
                    &reporter,
                    CompileProgressEvent::AgentDebug {
                        project: project.clone(),
                        detail,
                    },
                );
            }
        }
    });
    (tx, task)
}

fn describe_agent_event(event: AgentEvent) -> Option<String> {
    match event {
        AgentEvent::AgentStart => Some("agent started".to_string()),
        AgentEvent::AgentEnd { messages } => {
            Some(format!("agent ended with {} message(s)", messages.len()))
        }
        AgentEvent::TurnStart => Some("turn started".to_string()),
        AgentEvent::TurnEnd => Some("turn ended".to_string()),
        AgentEvent::AssistantMessage { message } => {
            Some(format!("assistant message: {}", describe_message(&message)))
        }
        AgentEvent::ToolExecutionStart {
            tool_name, args, ..
        } => Some(format!(
            "tool call {tool_name} args={}",
            compact_debug_json(&args, 800)
        )),
        AgentEvent::ToolExecutionEnd {
            tool_name,
            is_error,
            content,
            ..
        } => Some(format!(
            "tool result {tool_name} error={is_error} content={}",
            compact_debug_content(&content, 400)
        )),
        AgentEvent::PermissionDenied { tool_name, reason } => {
            Some(format!("permission denied for {tool_name}: {reason}"))
        }
        AgentEvent::TextDelta { .. } | AgentEvent::ThinkingDelta { .. } => None,
        AgentEvent::UserMessage { .. } => None,
    }
}

fn describe_message(message: &Message) -> String {
    match message {
        Message::Assistant(message) => message
            .content
            .iter()
            .map(|content| match content {
                Content::Text { text } => format!("text={}", compact_debug_text(text, 200)),
                Content::ToolCall {
                    name, arguments, ..
                } => format!("{name}({})", compact_debug_json(arguments, 400)),
                _ => "non-text content".to_string(),
            })
            .collect::<Vec<_>>()
            .join("; "),
        Message::User { .. } => "user message".to_string(),
        Message::ToolResult(result) => format!("tool result {}", result.tool_name),
    }
}

fn compact_debug_json(value: &Value, max_chars: usize) -> String {
    let rendered = serde_json::to_string(value).unwrap_or_else(|_| "<invalid-json>".to_string());
    compact_debug_text(&rendered, max_chars)
}

fn compact_debug_content(content: &[Content], max_chars: usize) -> String {
    let rendered = content
        .iter()
        .map(|content| match content {
            Content::Text { text } => text.clone(),
            Content::ToolCall { name, .. } => format!("tool_call:{name}"),
            _ => "non-text content".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" | ");
    compact_debug_text(&rendered, max_chars)
}

fn compact_debug_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut compacted = text.chars().take(max_chars).collect::<String>();
    compacted.push_str("...");
    compacted
}

fn compiler_system_prompt(schema: &str, glossary: &str, agents: &str) -> String {
    let mut prompt = r#"You are the Matcha Wiki Compiler agent.

Your job is to compile raw captured notes into a durable LLM wiki page.

The wiki is not a transcript archive. It is a long-term knowledge layer for future LLM agents.
You maintain the vault wiki structure. Do not behave like a general article summarizer.

Rules:
- Treat raw notes as source-of-truth inputs. Do not modify or invent beyond them.
- Select only durable, reusable, generalized knowledge for the wiki.
- The raw notes have already been grouped by project, existing wiki page, or stable tag. Update that knowledge structure; do not create a new topic from isolated source material unless the group clearly supports it.
- Compile concepts, definitions, stable facts, durable decisions, reusable patterns, constraints, and open questions that future agents should not rediscover.
- Do not copy every raw item into the wiki. Skip transient status updates, one-off progress logs, greetings, short acknowledgements, purely local command output, and details that are only useful inside the original session.
- Skip external material when it is only a standalone source summary and does not change the vault's reusable knowledge.
- If the raw notes contain no durable wiki-worthy knowledge, call finish_wiki with should_write=false, a short skip_reason, and empty extracted sections.
- Merge duplicates and repeated wording.
- If a new source contradicts the existing wiki, preserve the disagreement instead of silently replacing one side.
- Do not invent information that is not in the raw notes.
- Every extracted item must cite one or more raw note source_indexes.
- Use list_raw_notes first.
- Use read_raw_note to inspect raw note bodies before extracting knowledge.
- Use read_existing_wiki before finalizing, so you can merge with existing wiki content.
- Finish only by calling finish_wiki with the final structured wiki JSON.
- Do not answer with Markdown as the final result. The host only accepts finish_wiki.
- The content field should NOT include frontmatter (---...---). Only include the markdown body starting from the first heading (# ...). The frontmatter (title, type, tags, summary, etc.) will be generated automatically from the finish_wiki parameters."#.to_string();

    prompt.push_str("\n\n---\n\n## Vault Schema Rules\n\nThe following is the vault's SCHEMA.md. Follow its compile rules, type routing, frontmatter requirements, and writing style when producing wiki output.\n\n");
    prompt.push_str(schema);

    prompt.push_str("\n\n---\n\n## Terminology Standards\n\nThe following is the vault's GLOSSARY.md. Replace variant forms with canonical terms when producing wiki output.\n\n");
    prompt.push_str(glossary);

    prompt.push_str("\n\n---\n\n## Agent Workflows\n\nThe following is the vault's AGENTS.md. Follow its compile workflow when producing wiki output.\n\n");
    prompt.push_str(agents);

    prompt
}

fn build_project_prompt(context: &ProjectContext) -> String {
    let mut prompt = String::new();
    prompt.push_str(&format!("Group: {}\n", context.group_key));
    prompt.push_str(&format!("Target wiki/project: {}\n", context.project));
    prompt.push_str(&format!("Grouping reason: {}\n", context.group_reason));
    prompt.push_str(&format!("Raw note count: {}\n\n", context.notes.len()));
    prompt.push_str("Compile this group into an LLM wiki page only if the raw notes contain durable knowledge that should update this target knowledge structure.\n");
    prompt.push_str("You have tools to list raw notes, read each raw note, read the existing wiki page, and submit the final wiki.\n");
    prompt.push_str("Do not summarize isolated source material just because it has general lessons. Skip when the group does not contain knowledge that should be reused by this vault.\n");
    prompt.push_str("The final wiki must preserve source indexes for every extracted item. Prefer fewer, higher-signal items over exhaustive summarization.\n");
    prompt
}
