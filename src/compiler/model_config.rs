use crate::config::MatchaConfigFile;
use pi_ai::{Model, ThinkingLevel};
use serde::Serialize;
use std::env;

use super::types::CompileError;

#[derive(Clone)]
pub(crate) struct ModelConfig {
    pub provider: String,
    pub model: String,
    pub api_key: Option<String>,
    pub base_url: String,
    pub context_window: u32,
    pub max_tokens: u32,
    pub max_turns: u32,
    pub thinking: ThinkingLevel,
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

impl ModelConfig {
    pub fn from_env() -> Result<Self, CompileError> {
        let file_config = crate::config::load_matcha_config_file().ok();
        Self::from_env_and_file(file_config.as_ref())
    }

    pub fn from_env_and_file(file_config: Option<&MatchaConfigFile>) -> Result<Self, CompileError> {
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

    pub fn summary(&self) -> ModelSummary {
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

    pub fn model_descriptor(&self) -> Model {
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
