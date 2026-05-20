use chrono::{DateTime, Utc};
use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use super::agent_runner::PiCompileAgent;
use super::grouping::{collect_knowledge_structure, group_notes};
use super::raw_notes::{collect_raw_notes, hash_body, mark_raw_note_compiled, safe_name, write_file_atomic};
use super::types::*;

pub fn compile_vault(
    config: &crate::config::Config,
    options: &CompileOptions,
    now: DateTime<Utc>,
) -> Result<CompileResult, CompileError> {
    compile_vault_with_agent(config, options, now, None, None)
}

pub fn compile_vault_with_progress(
    config: &crate::config::Config,
    options: &CompileOptions,
    now: DateTime<Utc>,
    reporter: Arc<dyn CompileProgressReporter>,
) -> Result<CompileResult, CompileError> {
    compile_vault_with_agent(config, options, now, None, Some(reporter))
}

pub fn compile_vault_with_agent(
    config: &crate::config::Config,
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

    for file in &["SCHEMA.md", "GLOSSARY.md", "AGENTS.md"] {
        if !vault_path.join(file).is_file() {
            return Err(CompileError::MissingVaultFile(file.to_string()));
        }
    }

    let schema_content = fs::read_to_string(vault_path.join("SCHEMA.md"))?;
    let glossary_content = fs::read_to_string(vault_path.join("GLOSSARY.md"))?;
    let agents_content = fs::read_to_string(vault_path.join("AGENTS.md"))?;

    // Resolve model config early so we can report it (but don't fail if
    // in dry-run mode where the model is not needed).
    let model_config = super::model_config::ModelConfig::from_env().ok();
    if let Some(ref mc) = model_config {
        report(
            &reporter,
            CompileProgressEvent::ConfigLoaded {
                vault_dir: vault_path.to_path_buf(),
                model: mc.model.clone(),
                provider: mc.provider.clone(),
            },
        );
    }

    report(
        &reporter,
        CompileProgressEvent::ScanStarted {
            vault_dir: vault_path.to_path_buf(),
            project: options.project.clone(),
        },
    );

    let raw_dir = vault_path.join("raw");
    let all_notes = collect_raw_notes(&raw_dir, options.project.as_deref())?;
    let raw_notes = all_notes.len();

    // Filter by specific files if provided (supports regex patterns)
    let all_notes = if options.files.is_empty() {
        all_notes
    } else {
        let patterns: Vec<Regex> = options
            .files
            .iter()
            .filter_map(|p| Regex::new(p).ok())
            .collect();

        all_notes
            .into_iter()
            .filter(|note| {
                let relative_path = note
                    .path
                    .strip_prefix(vault_path)
                    .unwrap_or(&note.path)
                    .to_string_lossy()
                    .to_string();
                let path_str = note.path.to_string_lossy().to_string();
                patterns.iter().any(|re| {
                    re.is_match(&relative_path) || re.is_match(&path_str)
                })
            })
            .collect()
    };

    report(
        &reporter,
        CompileProgressEvent::RawNotesCollected { count: raw_notes },
    );

    let pending_notes: Vec<super::raw_notes::RawNote> = all_notes
        .into_iter()
        .filter(|note| {
            !(note.compiled
                && note
                    .compiled_hash
                    .as_deref()
                    .is_some_and(|h| h == hash_body(&note.body))
                && note
                    .compiled_version
                    .as_deref()
                    .is_some_and(|v| v == COMPILE_AGENT_VERSION))
        })
        .collect();
    let filtered_count = raw_notes - pending_notes.len();
    if filtered_count > 0 {
        report(
            &reporter,
            CompileProgressEvent::RawNotesCollected {
                count: filtered_count,
            },
        );
    }

    let structure = collect_knowledge_structure(vault_path)?;
    report(
        &reporter,
        CompileProgressEvent::WikiStructureCollected {
            wiki_pages: structure.wiki_pages.len(),
            known_projects: structure.projects.len(),
        },
    );

    let (groups, skipped_groups) = group_notes(pending_notes, vault_path, &structure);
    let total_projects = groups.len() + skipped_groups.len();
    let total_candidate_groups = groups.len();

    report(
        &reporter,
        CompileProgressEvent::ScanFinished {
            raw_notes,
            projects: total_projects,
        },
    );

    let mut projects = Vec::new();
    let mut written = 0;
    let mut skipped = skipped_groups.len();
    let mut pi_agent: Option<PiCompileAgent> = None;

    for skipped_group in skipped_groups {
        let output_path = vault_path
            .join("wiki")
            .join(format!("{}.md", safe_name(&skipped_group.project)));
        report(
            &reporter,
            CompileProgressEvent::GroupSkipped {
                project: skipped_group.project.clone(),
                raw_notes: skipped_group.notes.len(),
                reason: skipped_group.reason.clone(),
            },
        );
        projects.push(ProjectCompileResult {
            project: skipped_group.project,
            raw_notes: skipped_group.notes.len(),
            output_path,
            action: "skipped-no-structure-match".to_string(),
        });
    }

    for (index, context) in groups.into_iter().enumerate() {
        let output_path = context.existing_wiki_path.clone().unwrap_or_else(|| {
            vault_path
                .join("wiki")
                .join(format!("{}.md", safe_name(&context.project)))
        });

        report(
            &reporter,
            CompileProgressEvent::GroupPlanned {
                project: context.project.clone(),
                raw_notes: context.notes.len(),
                reason: context.group_reason.clone(),
            },
        );

        report(
            &reporter,
            CompileProgressEvent::ProjectStarted {
                project: context.project.clone(),
                index: index + 1,
                total: total_candidate_groups,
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
        } else {
            let compiled = if let Some(agent) = injected_agent {
                agent.compile_project(&context, now, options.debug, reporter.clone())?
            } else {
                if pi_agent.is_none() {
                    pi_agent = Some(PiCompileAgent::from_env(schema_content.clone(), glossary_content.clone(), agents_content.clone())?);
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
                    .compile_project(&context, now, options.debug, reporter.clone())?
            };
            if let Some(compiled) = compiled {
                write_file_atomic(&output_path, &compiled.content)?;
                
                // Mark all raw notes as compiled (since we no longer track specific indexes)
                if compiled.used_source_indexes.is_empty() {
                    for note in &context.notes {
                        if let Err(e) = mark_raw_note_compiled(&note.path, &note.body) {
                            report(
                                &reporter,
                                CompileProgressEvent::NotesAlreadyCompiled {
                                    project: context.project.clone(),
                                    count: 0,
                                },
                            );
                            let _ = e;
                        }
                    }
                } else {
                    for idx in &compiled.used_source_indexes {
                        if let Some(note) = context.notes.get(idx - 1) {
                            if let Err(e) = mark_raw_note_compiled(&note.path, &note.body) {
                                report(
                                    &reporter,
                                    CompileProgressEvent::NotesAlreadyCompiled {
                                        project: context.project.clone(),
                                        count: 0,
                                    },
                                );
                                let _ = e;
                            }
                        }
                    }
                }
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
