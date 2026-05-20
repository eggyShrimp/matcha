use std::io::{IsTerminal, Read};
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::sync::Arc;

use chrono::Utc;
use clap::{ColorChoice, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};

use matcha::compiler::compile::{compile_vault, compile_vault_with_progress};
use matcha::compiler::model_config::{model_summary_from_env, ModelSummary};
use matcha::compiler::types::{CompileOptions, CompileProgressEvent, CompileProgressReporter, Verbosity};
use matcha::config::{expand_home, matcha_config_path, Config};
use matcha::writer::{write_note, WriteInput};

const MATCHA_LOGO: &str = concat!(
    "\n",
    "\x1b[38;2;120;161;86m                 _       _\x1b[0m\n",
    "\x1b[38;2;120;161;86m _ __ ___   __ _| |_ ___| |__   __ _\x1b[0m\n",
    "\x1b[38;2;120;161;86m| '_ ` _ \\ / _` | __/ __| '_ \\ / _` |\x1b[0m\n",
    "\x1b[38;2;120;161;86m| | | | | | (_| | || (__| | | | (_| |\x1b[0m\n",
    "\x1b[38;2;120;161;86m|_| |_| |_|\\__,_|\\__\\___|_| |_|\\__,_|\x1b[0m\n",
);

/// Controls how much progress detail `compile` prints to stderr.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum InfoLevel {
    /// Only final result summary.
    Quiet,
    /// Flow skeleton: config, scan, project start/end.
    Normal,
    /// Full detail: tool calls, fingerprint checks, wiki structure.
    Verbose,
    /// Agent internals: turn-level messages and raw events.
    Debug,
}

impl From<InfoLevel> for Verbosity {
    fn from(level: InfoLevel) -> Self {
        match level {
            InfoLevel::Quiet => Verbosity::Quiet,
            InfoLevel::Normal => Verbosity::Normal,
            InfoLevel::Verbose => Verbosity::Verbose,
            InfoLevel::Debug => Verbosity::Debug,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "matcha",
    version,
    about = "Vault write gateway and knowledge compiler",
    color = ColorChoice::Always,
    before_long_help = MATCHA_LOGO,
    long_about = "matcha is a local-first write gateway and knowledge compiler for Obsidian vaults.\n\n\
        It accepts content from callers, applies redaction and deduplication, writes raw notes into\n\
        the vault, and can compile durable raw notes into structured wiki pages.\n\n\
        Quick start:\n\
        \x20 1. matcha init             # configure vault and model\n\
        \x20 2. matcha write --meta '{}' # write stdin into raw notes\n\
        \x20 3. matcha compile          # compile raw notes into wiki pages"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Write content to the vault.
    ///
    /// Reads body content from stdin (markdown or plain text).
    Write {
        /// JSON metadata: {"type":"note","title":"...","source":"...","project":"...","tags":["..."]}
        #[arg(long, default_value = "{}")]
        meta: String,
    },

    /// Print resolved vault configuration.
    Config {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },

    /// Check whether matcha can write to the vault.
    Status {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },

    /// Compile raw notes into structured knowledge.
    Compile {
        /// Compile only one project under raw/<project>.
        #[arg(long)]
        project: Option<String>,

        /// Compile specific files (comma-separated paths relative to vault).
        #[arg(long, value_delimiter = ',')]
        files: Vec<String>,

        /// Preview compile results without writing wiki files.
        #[arg(long)]
        dry_run: bool,

        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,

        /// Progress output level [default: normal].
        #[arg(long, value_enum, default_value_t = InfoLevel::Normal)]
        info_level: InfoLevel,
    },

    /// Create a Matcha config file interactively, or via flags for scripting.
    Init {
        /// Config file path. Defaults to ~/.config/matcha/config.toml.
        #[arg(long)]
        config: Option<PathBuf>,

        /// Vault directory to write into. If omitted, Matcha tries the current resolved vault.
        #[arg(long)]
        vault_dir: Option<String>,

        /// Model provider, for example openai, anthropic, google, or an OpenAI-compatible service name.
        #[arg(long)]
        provider: Option<String>,

        /// Model name used by compile.
        #[arg(long)]
        model: Option<String>,

        /// Optional API key to write into the file.
        #[arg(long)]
        api_key: Option<String>,

        /// Optional model service URL.
        #[arg(long)]
        base_url: Option<String>,

        /// Model context window.
        #[arg(long)]
        context_window: Option<u32>,

        /// Single response output limit.
        #[arg(long)]
        max_tokens: Option<u32>,

        /// Maximum agent turns for compile.
        #[arg(long)]
        max_turns: Option<u32>,

        /// Reasoning strength: off, minimal, low, medium, high, xhigh.
        #[arg(long)]
        thinking: Option<String>,

        /// Overwrite an existing config file.
        #[arg(long)]
        force: bool,

        /// Print machine-readable JSON (disables interactive mode).
        #[arg(long)]
        json: bool,
    },
}

#[derive(Serialize)]
struct ConfigOutput {
    config_path: Option<String>,
    vault_dir: Option<String>,
    vault_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelSummary>,
}

#[derive(Serialize)]
struct StatusOutput {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    vault_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_notes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct WriteOutput {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct InitOutput {
    status: String,
    config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vault_templates: Option<Vec<String>>,
}

struct InitArgs {
    config: Option<PathBuf>,
    vault_dir: Option<String>,
    provider: String,
    model: String,
    api_key: Option<String>,
    base_url: Option<String>,
    context_window: u32,
    max_tokens: u32,
    max_turns: u32,
    thinking: String,
    force: bool,
}

#[derive(Debug, Deserialize)]
struct WriteMeta {
    #[serde(default = "default_note_type", rename = "type")]
    note_type: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    tags: Vec<String>,
}

fn main() {
    let cli = Cli::parse();

    match cli.command {
        Commands::Write { meta } => cmd_write(&meta),
        Commands::Config { json } => cmd_config(json),
        Commands::Status { json } => cmd_status(json),
        Commands::Compile {
            project,
            files,
            dry_run,
            json,
            info_level,
        } => cmd_compile(project, files, dry_run, json, info_level),
        Commands::Init {
            config,
            vault_dir,
            provider,
            model,
            api_key,
            base_url,
            context_window,
            max_tokens,
            max_turns,
            thinking,
            force,
            json,
        } => {
            // Determine if we have enough explicit flags to skip interactive mode.
            let has_explicit_flags = provider.is_some() || model.is_some();
            let is_tty = std::io::stdin().is_terminal();

            if is_tty && !json && !has_explicit_flags {
                cmd_init_interactive(config, vault_dir, force);
            } else {
                cmd_init(
                    InitArgs {
                        config,
                        vault_dir,
                        provider: provider.unwrap_or_else(|| "openai".to_string()),
                        model: model.unwrap_or_else(|| "gpt-4o".to_string()),
                        api_key,
                        base_url,
                        context_window: context_window.unwrap_or(128_000),
                        max_tokens: max_tokens.unwrap_or(8_192),
                        max_turns: max_turns.unwrap_or(12),
                        thinking: thinking.unwrap_or_else(|| "medium".to_string()),
                        force,
                    },
                    json,
                );
            }
        }
    }
}

fn cmd_write(meta_json: &str) {
    let config = Config::from_env();

    let meta = match parse_write_meta(meta_json) {
        Ok(meta) => meta,
        Err(e) => {
            let output = WriteOutput {
                status: "error".to_string(),
                output_path: None,
                fingerprint: None,
                error: Some(format!("invalid meta JSON: {}", e)),
            };
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
            process::exit(1);
        }
    };

    // Read content from stdin
    let mut content = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut content) {
        let output = WriteOutput {
            status: "error".to_string(),
            output_path: None,
            fingerprint: None,
            error: Some(format!("failed to read stdin: {}", e)),
        };
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        process::exit(1);
    }

    let content = content.trim().to_string();
    if content.is_empty() {
        let output = WriteOutput {
            status: "skipped".to_string(),
            output_path: None,
            fingerprint: None,
            error: Some("empty content".to_string()),
        };
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return;
    }

    // Default title from first line if not provided
    let effective_title = if meta.title.is_empty() {
        content
            .lines()
            .next()
            .unwrap_or("untitled")
            .chars()
            .take(60)
            .collect::<String>()
    } else {
        meta.title
    };

    let input = WriteInput {
        note_type: meta.note_type,
        title: effective_title,
        content,
        source: meta.source,
        project: meta.project,
        tags: meta.tags,
    };

    let now = Utc::now();

    match write_note(&input, &config, now) {
        Ok(result) => {
            let output = WriteOutput {
                status: "written".to_string(),
                output_path: Some(result.output_path.to_string_lossy().to_string()),
                fingerprint: Some(result.fingerprint),
                error: None,
            };
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
        }
        Err(e) => {
            let output = WriteOutput {
                status: "error".to_string(),
                output_path: None,
                fingerprint: None,
                error: Some(e.to_string()),
            };
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
            process::exit(1);
        }
    }
}

fn parse_write_meta(meta_json: &str) -> Result<WriteMeta, serde_json::Error> {
    serde_json::from_str(meta_json)
}

fn default_note_type() -> String {
    "note".to_string()
}

fn cmd_config(json: bool) {
    let config = Config::from_env();
    let model = model_summary_from_env().ok();
    let output = ConfigOutput {
        config_path: config
            .config_path
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        vault_dir: config.vault_dir.clone(),
        vault_source: format!("{:?}", config.vault_source),
        model,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    } else {
        println!(
            "config: {}",
            output.config_path.as_deref().unwrap_or("<not available>")
        );
        println!(
            "vault: {}",
            output.vault_dir.as_deref().unwrap_or("<not configured>")
        );
        println!("source: {}", output.vault_source);
        match output.model {
            Some(model) => {
                println!("model: {} ({})", model.name, model.provider);
                println!(
                    "model key: {}",
                    if model.api_key_configured {
                        "configured"
                    } else {
                        "not configured"
                    }
                );
            }
            None => println!("model: <not configured>"),
        }
    }
}

fn cmd_init_interactive(config: Option<PathBuf>, vault_dir: Option<String>, force: bool) {
    let config_path = match config {
        Some(ref path) => PathBuf::from(expand_home(path.to_string_lossy().as_ref())),
        None => match matcha_config_path() {
            Some(path) => path,
            None => {
                eprintln!("error: home directory is not available");
                process::exit(1);
            }
        },
    };

    cliclack::clear_screen().ok();
    cliclack::intro("matcha · Setup").unwrap_or(());

    // Check existing config
    if config_path.exists() && !force {
        let overwrite: bool = cliclack::confirm("Config file already exists. Overwrite?")
            .initial_value(false)
            .interact()
            .unwrap_or(false);
        if !overwrite {
            cliclack::outro("Aborted.").ok();
            return;
        }
    }

    // 1. Vault directory
    let resolved_vault = vault_dir
        .as_deref()
        .map(expand_home)
        .or_else(|| Config::from_env().vault_dir)
        .unwrap_or_default();

    let vault_input: String = cliclack::input("Vault directory")
        .placeholder("/path/to/obsidian/vault")
        .default_input(&resolved_vault)
        .interact()
        .unwrap_or(resolved_vault);

    let vault_dir_final = if vault_input.trim().is_empty() {
        None
    } else {
        Some(expand_home(vault_input.trim()))
    };

    // 2. Provider selection
    let provider: String = cliclack::select("Model provider")
        .item("openai", "OpenAI", "gpt-4o, o3, etc.")
        .item("anthropic", "Anthropic", "claude-sonnet, claude-opus")
        .item("google", "Google / Gemini", "gemini-2.5-pro, etc.")
        .item(
            "custom",
            "Custom (OpenAI-compatible)",
            "deepseek, ollama, vllm, etc.",
        )
        .interact()
        .unwrap_or("openai")
        .to_string();

    // For custom providers, the config file still writes provider = "openai" since
    // matcha treats anything other than "anthropic"/"google" as OpenAI-compatible.
    let config_provider = match provider.as_str() {
        "custom" => "openai".to_string(),
        other => other.to_string(),
    };

    // 3. Model name
    let default_model = match provider.as_str() {
        "anthropic" => "claude-sonnet-4-20250514",
        "google" => "gemini-2.5-pro",
        "custom" => "",
        _ => "gpt-4o",
    };

    let model: String = cliclack::input("Model name")
        .placeholder(if default_model.is_empty() {
            "your-model-name"
        } else {
            default_model
        })
        .default_input(default_model)
        .interact()
        .unwrap_or_else(|_| default_model.to_string());

    // 4. Base URL
    let default_url = match provider.as_str() {
        "anthropic" => "https://api.anthropic.com",
        "google" => "https://generativelanguage.googleapis.com",
        "openai" => "https://api.openai.com/v1",
        _ => "", // custom: no default, user must provide
    };

    let base_url: String = cliclack::input(if provider == "custom" {
        "Base URL (required)"
    } else {
        "Base URL (leave empty for default)"
    })
    .placeholder(if default_url.is_empty() {
        "https://api.example.com/v1"
    } else {
        default_url
    })
    .default_input(default_url)
    .required(provider == "custom")
    .interact()
    .unwrap_or_default();

    // 5. API key
    let api_key: String = cliclack::input("API key")
        .placeholder("sk-...")
        .required(false)
        .interact()
        .unwrap_or_default();

    // 6. Thinking level
    let thinking: String = cliclack::select("Reasoning strength")
        .item("off", "Off", "no extended thinking")
        .item("low", "Low", "fast, less reasoning")
        .item("medium", "Medium", "balanced (recommended)")
        .item("high", "High", "slower, deeper reasoning")
        .interact()
        .unwrap_or("medium")
        .to_string();

    // Build args and write
    let args = InitArgs {
        config: Some(config_path.clone()),
        vault_dir: vault_dir_final.clone(),
        provider: config_provider,
        model,
        api_key: if api_key.trim().is_empty() {
            None
        } else {
            Some(api_key)
        },
        base_url: Some(base_url),
        context_window: 128_000,
        max_tokens: 8_192,
        max_turns: 12,
        thinking,
        force: true, // we already confirmed overwrite above
    };

    // Create directory and write
    if let Some(parent) = config_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            cliclack::log::error(format!("Failed to create config directory: {}", e)).ok();
            process::exit(1);
        }
    }

    let content = render_init_config(&args, vault_dir_final.as_deref());
    if let Err(e) = std::fs::write(&config_path, &content) {
        cliclack::log::error(format!("Failed to write config file: {}", e)).ok();
        process::exit(1);
    }

    cliclack::outro(format!("Config saved to {}", config_path.to_string_lossy())).ok();

    if let Some(ref vault) = vault_dir_final {
        let written = write_vault_templates(vault);
        if !written.is_empty() {
            cliclack::log::info(format!("Vault templates: {}", written.join(", "))).ok();
        }
    }

    println!();
    println!("  Next steps:");
    println!("    $ matcha status        # verify vault access");
    println!("    $ matcha compile       # compile raw notes");
    println!();
}

fn cmd_init(args: InitArgs, json: bool) {
    let config_path = match args.config {
        Some(ref path) => PathBuf::from(expand_home(path.to_string_lossy().as_ref())),
        None => match matcha_config_path() {
            Some(path) => path,
            None => {
                print_init_error(json, "<not available>", "home directory is not available");
                process::exit(1);
            }
        },
    };
    let config_path_text = config_path.to_string_lossy().to_string();

    if config_path.exists() && !args.force {
        print_init_error(
            json,
            &config_path_text,
            "config file already exists; pass --force to overwrite",
        );
        process::exit(1);
    }

    if let Some(parent) = config_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            print_init_error(
                json,
                &config_path_text,
                &format!("failed to create config directory: {}", e),
            );
            process::exit(1);
        }
    }

    let resolved_vault = args
        .vault_dir
        .as_deref()
        .map(expand_home)
        .or_else(|| Config::from_env().vault_dir);
    let content = render_init_config(&args, resolved_vault.as_deref());

    if let Err(e) = std::fs::write(&config_path, content) {
        print_init_error(
            json,
            &config_path_text,
            &format!("failed to write config file: {}", e),
        );
        process::exit(1);
    }

    let vault_templates = resolved_vault
        .as_ref()
        .map(|vault| write_vault_templates(vault));

    let output = InitOutput {
        status: "written".to_string(),
        config_path: config_path_text,
        error: None,
        vault_templates,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    } else {
        println!("matcha init: OK");
        println!("config: {}", output.config_path);
        if let Some(ref templates) = output.vault_templates {
            if !templates.is_empty() {
                println!("vault templates: {}", templates.join(", "));
            }
        }
    }
}

fn print_init_error(json: bool, config_path: &str, error: &str) {
    let output = InitOutput {
        status: "error".to_string(),
        config_path: config_path.to_string(),
        error: Some(error.to_string()),
        vault_templates: None,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    } else {
        println!("matcha init: ERROR");
        println!("config: {}", config_path);
        println!("{}", error);
    }
}

const TEMPLATES: &[(&str, &str)] = &[
    ("SCHEMA.md", include_str!("../templates/SCHEMA.md")),
    ("AGENTS.md", include_str!("../templates/AGENTS.md")),
    ("GLOSSARY.md", include_str!("../templates/GLOSSARY.md")),
];

fn write_vault_templates(vault_dir: &str) -> Vec<String> {
    let vault = Path::new(vault_dir);
    if !vault.is_dir() {
        return vec![];
    }
    let mut written = vec![];
    for (name, content) in TEMPLATES {
        let path = vault.join(name);
        if !path.exists() && std::fs::write(&path, content).is_ok() {
            written.push(name.to_string());
        }
    }
    written
}

fn render_init_config(args: &InitArgs, vault_dir: Option<&str>) -> String {
    let mut content = String::new();
    content.push_str("# Matcha local config\n");
    if let Some(vault_dir) = vault_dir {
        content.push_str(&format!("vault_dir = {}\n", toml_string(vault_dir)));
    } else {
        content.push_str("# vault_dir = \"/path/to/obsidian/vault\"\n");
    }
    content.push('\n');
    content.push_str("[model]\n");
    content.push_str(&format!("provider = {}\n", toml_string(&args.provider)));
    content.push_str(&format!("name = {}\n", toml_string(&args.model)));
    if let Some(api_key) = args
        .api_key
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        content.push_str(&format!("api_key = {}\n", toml_string(api_key.trim())));
    } else {
        content.push_str("# api_key = \"\"\n");
    }
    if let Some(base_url) = args
        .base_url
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        content.push_str(&format!("base_url = {}\n", toml_string(base_url.trim())));
    } else {
        content.push_str("# base_url = \"https://api.openai.com/v1\"\n");
    }
    content.push_str(&format!("context_window = {}\n", args.context_window));
    content.push_str(&format!("max_tokens = {}\n", args.max_tokens));
    content.push_str(&format!("thinking = {}\n", toml_string(&args.thinking)));
    content.push('\n');
    content.push_str("[compile]\n");
    content.push_str(&format!("max_turns = {}\n", args.max_turns));
    content
}

fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn cmd_status(json: bool) {
    let config = Config::from_env();
    let output = status_output(&config);

    if json {
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return;
    }

    let status = output.status.clone();
    match status.as_str() {
        "not_configured" => {
            println!("matcha: NOT CONFIGURED");
            if let Some(error) = output.error {
                println!("{}", error);
            }
        }
        "ok" => {
            println!("matcha: OK");
            if let Some(vault_dir) = output.vault_dir {
                println!("vault: {}", vault_dir);
            }
            if let Some(raw_notes) = output.raw_notes {
                println!("raw notes: {}", raw_notes);
            }
        }
        "missing_vault" => {
            println!("matcha: MISSING VAULT");
            if let Some(vault_dir) = output.vault_dir {
                println!("vault: {}", vault_dir);
            }
        }
        _ => unreachable!("unexpected status"),
    }
}

fn status_output(config: &Config) -> StatusOutput {
    match &config.vault_dir {
        None => StatusOutput {
            status: "not_configured".to_string(),
            vault_dir: None,
            raw_notes: None,
            error: Some("Set MATCHA_VAULT_DIR or configure Pearl to resolve a vault.".to_string()),
        },
        Some(dir) => {
            let vault_path = Path::new(dir);
            if !vault_path.is_dir() {
                return StatusOutput {
                    status: "missing_vault".to_string(),
                    vault_dir: Some(dir.clone()),
                    raw_notes: None,
                    error: Some("Configured vault path does not exist.".to_string()),
                };
            }

            let raw_dir = vault_path.join("raw");
            let raw_notes = if raw_dir.is_dir() {
                count_md_files_recursive(&raw_dir)
            } else {
                0
            };

            StatusOutput {
                status: "ok".to_string(),
                vault_dir: Some(dir.clone()),
                raw_notes: Some(raw_notes),
                error: None,
            }
        }
    }
}

fn cmd_compile(project: Option<String>, files: Vec<String>, dry_run: bool, json: bool, info_level: InfoLevel) {
    let verbosity: Verbosity = info_level.into();

    let config = Config::from_env();
    let options = CompileOptions {
        project,
        files,
        dry_run,
        debug: verbosity >= Verbosity::Debug,
    };
    let now = Utc::now();

    let result = if json && verbosity < Verbosity::Debug {
        compile_vault(&config, &options, now)
    } else {
        let vault_dir = config.vault_dir.clone().unwrap_or_default();
        let reporter = Arc::new(HumanCompileProgress {
            verbosity,
            vault_dir: PathBuf::from(&vault_dir),
            intro_emitted: std::sync::atomic::AtomicBool::new(false),
            agent_active: std::sync::atomic::AtomicBool::new(false),
            spinner_index: std::sync::atomic::AtomicUsize::new(0),
        });
        compile_vault_with_progress(&config, &options, now, reporter)
    };

    match result {
        Ok(result) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&result).unwrap());
            } else {
                // Final summary via cliclack outro.
                let summary = format!(
                    "{} raw notes, {} written, {} skipped",
                    result.raw_notes, result.written, result.skipped
                );
                let _ = cliclack::outro(summary);
            }
        }
        Err(e) => {
            if json {
                let output = WriteOutput {
                    status: "error".to_string(),
                    output_path: None,
                    fingerprint: None,
                    error: Some(e.to_string()),
                };
                println!("{}", serde_json::to_string_pretty(&output).unwrap());
            } else {
                let _ = cliclack::log::error(format!("{e}"));
            }
            process::exit(1);
        }
    }
}

struct HumanCompileProgress {
    verbosity: Verbosity,
    vault_dir: PathBuf,
    intro_emitted: std::sync::atomic::AtomicBool,
    agent_active: std::sync::atomic::AtomicBool,
    spinner_index: std::sync::atomic::AtomicUsize,
}

impl HumanCompileProgress {
    /// Convert an absolute path to a vault-relative display string.
    fn rel_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.vault_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string()
    }

    /// Shorten the vault path for display (use ~ for home).
    fn short_vault(&self) -> String {
        let path = self.vault_dir.to_string_lossy();
        if let Ok(home) = std::env::var("HOME") {
            if let Some(rest) = path.strip_prefix(&home) {
                return format!("~{rest}");
            }
        }
        path.to_string()
    }
}

impl CompileProgressReporter for HumanCompileProgress {
    fn report(&self, event: CompileProgressEvent) {
        // Filter by verbosity level.
        if event.verbosity() > self.verbosity {
            return;
        }

        match event {
            CompileProgressEvent::ConfigLoaded {
                vault_dir: _,
                model,
                provider,
            } => {
                let title = format!(
                    "matcha compile \u{2500} {model} ({provider}), vault {}",
                    self.short_vault()
                );
                let _ = cliclack::intro(title);
                self.intro_emitted
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            CompileProgressEvent::ScanStarted {
                vault_dir: _,
                project,
            } => {
                // Fallback intro if model config was not available.
                if !self
                    .intro_emitted
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    let title = format!(
                        "matcha compile \u{2500} vault {}",
                        self.short_vault()
                    );
                    let _ = cliclack::intro(title);
                    self.intro_emitted
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let target = project
                    .as_deref()
                    .map(|p| format!("project {p}"))
                    .unwrap_or_else(|| "all projects".to_string());
                let _ = cliclack::log::step(format!("Scanning ({target})"));
            }
            CompileProgressEvent::RawNotesCollected { count } => {
                let _ = cliclack::log::remark(format!(
                    "collected {count} raw note(s) from disk"
                ));
            }
            CompileProgressEvent::WikiStructureCollected {
                wiki_pages,
                known_projects,
            } => {
                let _ = cliclack::log::remark(format!(
                    "wiki structure: {wiki_pages} page(s), {known_projects} known project(s)"
                ));
            }
            CompileProgressEvent::ScanFinished {
                raw_notes,
                projects,
            } => {
                let _ = cliclack::log::info(format!(
                    "{raw_notes} raw note(s) across {projects} project(s)"
                ));
            }
            CompileProgressEvent::ProjectStarted {
                project,
                index,
                total,
                raw_notes,
            } => {
                let _ = cliclack::log::step(format!(
                    "[{index}/{total}] {project} ({raw_notes} note(s))"
                ));
            }
            CompileProgressEvent::AgentStarted { project: _ } => {
                self.agent_active.store(true, std::sync::atomic::Ordering::Relaxed);
                self.spinner_index.store(0, std::sync::atomic::Ordering::Relaxed);
                let _ = cliclack::log::remark("agent working...");
            }
            CompileProgressEvent::AgentTool {
                project: _,
                tool: _,
                detail,
            } => {
                let spinner_frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
                let idx = self.spinner_index.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let frame = spinner_frames[idx % spinner_frames.len()];
                let _ = cliclack::log::remark(format!("  {frame} {detail}"));
            }
            CompileProgressEvent::GroupPlanned {
                project,
                raw_notes,
                reason,
            } => {
                let _ = cliclack::log::remark(format!(
                    "{project}: candidate ({raw_notes} note(s), {reason})"
                ));
            }
            CompileProgressEvent::GroupSkipped {
                project,
                raw_notes: _,
                reason,
            } => {
                let _ = cliclack::log::warning(format!("{project}: skipped ({reason})"));
            }
            CompileProgressEvent::NotesAlreadyCompiled { project, count } => {
                let _ = cliclack::log::remark(format!(
                    "{project}: {count} notes already compiled, skipped"
                ));
            }
            CompileProgressEvent::AgentStatus {
                project: _,
                status,
                detail,
            } => {
                let icon = match status.as_str() {
                    "reading" => "📖",
                    "checking" => "🔍",
                    "analyzing" => "🧠",
                    _ => "⚙",
                };
                let _ = cliclack::log::remark(format!("  {icon} {status}: {detail}"));
            }
            CompileProgressEvent::AgentDebug { project, detail } => {
                let _ = cliclack::log::remark(format!("{project}: {detail}"));
            }
            CompileProgressEvent::ProjectPlanned {
                project,
                output_path,
            } => {
                let rel = self.rel_path(&output_path);
                let _ = cliclack::log::info(format!(
                    "{project} \u{25b6} {rel}"
                ));
            }
            CompileProgressEvent::ProjectSkipped {
                project: _,
                output_path: _,
            } => {
                self.agent_active.store(false, std::sync::atomic::Ordering::Relaxed);
                let _ = cliclack::log::remark("  ⊘ skipped (no durable knowledge)".to_string());
            }
            CompileProgressEvent::ProjectWritten {
                project: _,
                output_path,
            } => {
                self.agent_active.store(false, std::sync::atomic::Ordering::Relaxed);
                let rel = self.rel_path(&output_path);
                let _ = cliclack::log::success(format!(
                    "  ✓ written → {rel}"
                ));
            }
        }
    }
}

fn count_md_files_recursive(dir: &Path) -> usize {
    let mut count = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                count += count_md_files_recursive(&path);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                count += 1;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use matcha::config::VaultSource;
    use tempfile::TempDir;

    #[test]
    fn parse_write_meta_uses_defaults() {
        let meta = parse_write_meta("{}").unwrap();

        assert_eq!(meta.note_type, "note");
        assert!(meta.title.is_empty());
        assert!(meta.source.is_empty());
        assert!(meta.project.is_empty());
        assert!(meta.tags.is_empty());
    }

    #[test]
    fn parse_write_meta_reads_all_fields() {
        let meta = parse_write_meta(
            r#"{
                "type": "decision",
                "title": "use Rust",
                "source": "session:abc",
                "project": "matcha",
                "tags": ["architecture", "rust"]
            }"#,
        )
        .unwrap();

        assert_eq!(meta.note_type, "decision");
        assert_eq!(meta.title, "use Rust");
        assert_eq!(meta.source, "session:abc");
        assert_eq!(meta.project, "matcha");
        assert_eq!(meta.tags, vec!["architecture", "rust"]);
    }

    #[test]
    fn parse_write_meta_rejects_invalid_json() {
        assert!(parse_write_meta("{invalid").is_err());
    }

    #[test]
    fn status_output_reports_missing_config() {
        let config = Config::new(None, VaultSource::None);
        let output = status_output(&config);

        assert_eq!(output.status, "not_configured");
        assert!(output.vault_dir.is_none());
        assert!(output.raw_notes.is_none());
        assert!(output.error.is_some());
    }

    #[test]
    fn status_output_counts_raw_notes() {
        let tmp = TempDir::new().unwrap();
        let raw_dir = tmp.path().join("raw").join("matcha");
        std::fs::create_dir_all(&raw_dir).unwrap();
        std::fs::write(raw_dir.join("one.md"), "one").unwrap();
        std::fs::write(raw_dir.join("two.txt"), "two").unwrap();

        let config = Config::new(
            Some(tmp.path().to_string_lossy().to_string()),
            VaultSource::EnvVar,
        );
        let output = status_output(&config);

        assert_eq!(output.status, "ok");
        assert_eq!(output.raw_notes, Some(1));
        assert!(output.error.is_none());
    }

    #[test]
    fn render_init_config_writes_model_file() {
        let args = InitArgs {
            config: None,
            vault_dir: None,
            provider: "openai".to_string(),
            model: "gpt-4o".to_string(),
            api_key: None,
            base_url: None,
            context_window: 128_000,
            max_tokens: 8_192,
            max_turns: 12,
            thinking: "medium".to_string(),
            force: false,
        };

        let content = render_init_config(&args, Some("/vault"));
        let parsed: toml::Value = toml::from_str(&content).unwrap();

        assert_eq!(
            parsed.get("vault_dir").and_then(|v| v.as_str()),
            Some("/vault")
        );
        assert_eq!(
            parsed
                .get("model")
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str()),
            Some("gpt-4o")
        );
        assert_eq!(
            parsed
                .get("compile")
                .and_then(|v| v.get("max_turns"))
                .and_then(|v| v.as_integer()),
            Some(12)
        );
    }
}
