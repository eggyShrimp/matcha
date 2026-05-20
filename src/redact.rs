//! Privacy filtering for captured session content.
//!
//! Removes obvious secrets, tokens, and `<private>` blocks before writing
//! candidate notes to the vault.

use regex::Regex;
use std::sync::LazyLock;

static RE_BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(Bearer\s+)[A-Za-z0-9._~+/=-]{12,}").unwrap());

static RE_SK_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(sk-[A-Za-z0-9_-]{8})[A-Za-z0-9_-]+").unwrap());

static RE_AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^(\s*(authorization|cookie|set-cookie)\s*):\s*.*$").unwrap()
});

static RE_ENV_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?im)^(\s*[A-Z0-9_]*(API[_-]?KEY|TOKEN|SECRET|PASSWORD|PASSWD)[A-Z0-9_]*|auth[_-]?token)\s*=.*$",
    )
    .unwrap()
});

static RE_PRIVATE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<private>[\s\S]*?</private>").unwrap());

/// Redact sensitive content from text.
///
/// Applies the following filters:
/// - `<private>...</private>` blocks → `[PRIVATE BLOCK REDACTED]`
/// - `Authorization:`, `Cookie:`, `Set-Cookie:` headers → value redacted
/// - Environment variable lines with KEY/TOKEN/SECRET/PASSWORD → value redacted
/// - `Bearer <token>` → `Bearer [REDACTED]`
/// - `sk-<prefix>...` → `sk-<prefix>[REDACTED]`
pub fn redact_text(text: &str) -> String {
    // First handle private blocks
    let result = RE_PRIVATE_BLOCK.replace_all(text, "[PRIVATE BLOCK REDACTED]");

    // Process line by line for header and env var redaction
    let lines: Vec<String> = result.lines().map(redact_line).collect();

    lines.join("\n")
}

fn redact_line(line: &str) -> String {
    let trimmed = line.trim();

    // Check for auth headers
    if RE_AUTH_HEADER.is_match(line) {
        if let Some(colon_pos) = line.find(':') {
            return format!("{}: [REDACTED]", &line[..colon_pos]);
        }
    }

    // Check for environment variable secrets
    if RE_ENV_SECRET.is_match(trimmed) {
        if let Some(eq_pos) = line.find('=') {
            return format!("{}=[REDACTED]", &line[..eq_pos]);
        }
    }

    // Redact Bearer tokens
    let result = RE_BEARER.replace_all(line, "${1}[REDACTED]");

    // Redact sk- keys
    let result = RE_SK_KEY.replace_all(&result, "${1}[REDACTED]");

    result.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_private_blocks() {
        let input = "before <private>secret stuff</private> after";
        let result = redact_text(input);
        assert!(result.contains("[PRIVATE BLOCK REDACTED]"));
        assert!(!result.contains("secret stuff"));
    }

    #[test]
    fn redacts_authorization_header() {
        let input = "Authorization: Bearer abcdefghijklmnopqrstuvwxyz";
        let result = redact_text(input);
        assert!(result.contains("Authorization: [REDACTED]"));
        assert!(!result.contains("abcdefghijklmnopqrstuvwxyz"));
    }

    #[test]
    fn redacts_env_secrets() {
        let input = "OPENAI_API_KEY=sk-abcdefghijklmnopqrstuvwxyz";
        let result = redact_text(input);
        assert!(result.contains("OPENAI_API_KEY=[REDACTED]"));
        assert!(!result.contains("sk-abcdefghijklmnopqrstuvwxyz"));
    }

    #[test]
    fn redacts_bearer_tokens() {
        let input = "token is Bearer abcdefghijklmn in the middle";
        let result = redact_text(input);
        assert!(result.contains("Bearer [REDACTED]"));
        assert!(!result.contains("abcdefghijklmn"));
    }

    #[test]
    fn redacts_sk_keys() {
        let input = "key: sk-abcdefghijklmnopqrstuvwxyz";
        let result = redact_text(input);
        assert!(result.contains("sk-abcdefgh[REDACTED]"));
        assert!(!result.contains("ijklmnopqrstuvwxyz"));
    }

    #[test]
    fn preserves_normal_text() {
        let input = "This is normal text without any secrets.";
        let result = redact_text(input);
        assert_eq!(result, input);
    }
}
