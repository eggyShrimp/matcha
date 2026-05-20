//! Matcha — vault write gateway and knowledge compiler.
//!
//! Matcha is the unified write entry point for an Obsidian vault.
//! It accepts content from any source (supervisor, web clips, Feishu,
//! manual notes), formats it with proper frontmatter, and writes it
//! atomically to the correct vault location.

pub mod compiler;
pub mod config;
pub mod note;
pub mod redact;
pub mod writer;

pub use compiler::compile::compile_vault;
pub use compiler::compile::compile_vault_with_progress;
pub use compiler::model_config::model_summary_from_config_file;
pub use compiler::model_config::model_summary_from_env;
pub use compiler::types::CompileOptions;
pub use compiler::types::CompileProgressEvent;
pub use compiler::types::CompileProgressReporter;
pub use compiler::types::CompileResult;
pub use compiler::model_config::ModelSummary;
pub use config::{
    load_matcha_config_file, matcha_config_path, resolve_vault_dir, Config, MatchaConfigFile,
    VaultSource,
};
pub use note::render_note;
pub use redact::redact_text;
pub use writer::{write_note, WriteInput, WriteResult};
