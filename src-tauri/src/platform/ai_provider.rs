#![forbid(unsafe_code)]

use serde_json::{json, Value};

use crate::domain::settings::{AiProviderFormat, AiSummaryMode};

pub const MAX_PROVIDER_RESPONSE_BYTES: usize = 64 * 1024;
pub const MAX_EXPLANATION_CHARS: usize = 4_096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAiEndpoint {
    pub normalized_url: String,
    pub origin: String,
    pub host_for_connect: String,
    pub port: u16,
    pub path_and_query: String,
    pub use_tls: bool,
    pub is_loopback: bool,
}

#[derive(Debug, Clone)]
pub struct AiCompletionTransportRequest {
    pub endpoint: ParsedAiEndpoint,
    pub provider_format: AiProviderFormat,
    pub model_name: String,
    pub api_key: Option<String>,
    pub system_prompt: String,
    pub user_payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCompletionTransportResponse {
    pub http_status: u16,
    pub plain_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiProviderError {
    RedirectConfigurationFailed(String),
    RedirectBlocked { status: u16 },
    OfflineOrUnreachable(String),
    Timeout,
    Unauthorized(u16),
    RateLimited,
    HttpError { status: u16, detail: String },
    InvalidResponse(String),
}

impl AiProviderError {
    pub const fn audit_code(&self) -> &'static str {
        match self {
            Self::RedirectConfigurationFailed(_) => "redirect_config_failed",
            Self::RedirectBlocked { .. } => "redirect_blocked",
            Self::OfflineOrUnreachable(_) => "offline_or_unreachable",
            Self::Timeout => "timeout",
            Self::Unauthorized(_) => "unauthorized",
            Self::RateLimited => "rate_limited",
            Self::HttpError { .. } => "http_error",
            Self::InvalidResponse(_) => "invalid_response",
        }
    }

    pub const fn http_status(&self) -> Option<u16> {
        match self {
            Self::RedirectBlocked { status } => Some(*status),
            Self::Unauthorized(code) => Some(*code),
            Self::RateLimited => Some(429),
            Self::HttpError { status, .. } => Some(*status),
            Self::RedirectConfigurationFailed(_)
            | Self::OfflineOrUnreachable(_)
            | Self::Timeout
            | Self::InvalidResponse(_) => None,
        }
    }
}

impl std::fmt::Display for AiProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RedirectConfigurationFailed(msg) => write!(
                f,
                "GRAVITY could not enforce no-redirect protection on the AI HTTP client ({msg}), so the request was stopped before sending. GRAVITY's built-in offline summary remains available."
            ),
            Self::RedirectBlocked { status } => write!(
                f,
                "The AI endpoint returned HTTP {status} (redirect). Automatic redirects are disabled so approved measurements and credentials are never forwarded. GRAVITY's built-in offline summary remains available."
            ),
            Self::OfflineOrUnreachable(msg) => write!(
                f,
                "Could not reach the configured AI endpoint ({msg}). GRAVITY's built-in offline summary remains available."
            ),
            Self::Timeout => write!(
                f,
                "The configured AI endpoint timed out before responding. GRAVITY's built-in offline summary remains available."
            ),
            Self::Unauthorized(status) => write!(
                f,
                "The AI provider rejected the request with HTTP {status} (check your saved API key in Settings)."
            ),
            Self::RateLimited => write!(
                f,
                "The AI provider returned HTTP 429 (rate limit reached). GRAVITY's built-in offline summary remains available."
            ),
            Self::HttpError { status, detail } => write!(
                f,
                "The AI provider returned HTTP {status} ({detail}). GRAVITY's built-in offline summary remains available."
            ),
            Self::InvalidResponse(msg) => write!(
                f,
                "The AI provider returned an unreadable or empty response ({msg}). GRAVITY's built-in offline summary remains available."
            ),
        }
    }
}

/// Safe cross-platform secret vault for storing an optional user-supplied AI API key
/// without persisting plaintext secrets in `gravity.db` or logs.
pub trait SecretStore: Send + Sync {
    fn is_available(&self) -> bool {
        true
    }
    fn save_secret(&self, raw_secret: &str) -> Result<(), String>;
    fn load_secret(&self) -> Result<Option<String>, String>;
    fn clear_secret(&self) -> Result<(), String>;

    fn masked_status(&self) -> (bool, Option<String>) {
        match self.load_secret() {
            Ok(Some(secret)) if !secret.trim().is_empty() => {
                let trimmed = secret.trim();
                let tail: String = trimmed
                    .chars()
                    .rev()
                    .take(4)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                (true, Some(format!("••••{tail}")))
            }
            _ => (false, None),
        }
    }
}

/// Read-only, stateless text-completion transport. Exposes zero file, shell, or tool capabilities.
pub trait AiProviderClient: Send + Sync {
    fn send_completion(
        &self,
        req: &AiCompletionTransportRequest,
    ) -> Result<AiCompletionTransportResponse, AiProviderError>;
}

pub fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    lower == "127.0.0.1" || lower == "localhost" || lower == "[::1]" || lower == "::1"
}

pub fn parse_and_validate_ai_endpoint(
    raw_url: &str,
    mode: AiSummaryMode,
) -> Result<ParsedAiEndpoint, String> {
    if mode == AiSummaryMode::Off {
        return Err("Optional AI summaries are currently turned off in Settings.".into());
    }
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("Configure an AI endpoint URL in Settings first.".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("AI endpoint URL must not contain whitespace or control characters.".into());
    }

    let (use_tls, rest, default_port) = if let Some(after) = trimmed.strip_prefix("https://") {
        (true, after, 443u16)
    } else if let Some(after) = trimmed.strip_prefix("http://") {
        (false, after, 80u16)
    } else {
        return Err(
            "AI endpoint URL must start with https:// (or http://127.0.0.1 for local loopback)."
                .into(),
        );
    };

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("AI endpoint URL has an invalid host authority.".into());
    }

    let (host_raw, port) = if let Some(bracket_end) = authority.find(']') {
        if !authority.starts_with('[') {
            return Err("Invalid IPv6 host syntax in AI endpoint URL.".into());
        }
        let host_slice = &authority[..=bracket_end];
        let after_bracket = &authority[bracket_end + 1..];
        if after_bracket.is_empty() {
            (host_slice, default_port)
        } else if let Some(port_str) = after_bracket.strip_prefix(':') {
            let p = port_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| "Invalid port number in AI endpoint URL.".to_string())?;
            (host_slice, p)
        } else {
            return Err("Invalid authority suffix in AI endpoint URL.".into());
        }
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let p = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "Invalid port number in AI endpoint URL.".to_string())?;
        (h, p)
    } else {
        (authority, default_port)
    };

    if host_raw.is_empty() {
        return Err("AI endpoint host cannot be empty.".into());
    }

    let loopback = is_loopback_host(host_raw);
    match mode {
        AiSummaryMode::LocalLoopback => {
            if !loopback {
                return Err(
                    "Local Loopback AI mode restricts connections strictly to 127.0.0.1, localhost, or [::1]."
                        .into(),
                );
            }
        }
        AiSummaryMode::ExternalHttps => {
            if !use_tls {
                return Err("External AI mode requires an encrypted https:// endpoint URL.".into());
            }
            if loopback {
                return Err(
                    "Switch AI mode to Local Loopback to connect to a localhost / 127.0.0.1 server."
                        .into(),
                );
            }
        }
        AiSummaryMode::Off => unreachable!(),
    }

    let scheme = if use_tls { "https" } else { "http" };
    let origin = if port == default_port {
        format!("{scheme}://{host_raw}")
    } else {
        format!("{scheme}://{host_raw}:{port}")
    };
    let host_for_connect = host_raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();

    Ok(ParsedAiEndpoint {
        normalized_url: format!("{origin}{path_part}"),
        origin,
        host_for_connect,
        port,
        path_and_query: path_part.to_string(),
        use_tls,
        is_loopback: loopback,
    })
}

/// Builds the stateless JSON request body for the selected provider format with ZERO tools/functions.
pub fn build_provider_request_body(req: &AiCompletionTransportRequest) -> Result<Vec<u8>, String> {
    let body_val = match req.provider_format {
        AiProviderFormat::OpenaiCompatible => json!({
            "model": req.model_name,
            "temperature": 0.1,
            "max_tokens": 600,
            "messages": [
                { "role": "system", "content": req.system_prompt },
                { "role": "user", "content": req.user_payload_json }
            ]
        }),
        AiProviderFormat::GoogleGemini => json!({
            "systemInstruction": {
                "parts": [{ "text": req.system_prompt }]
            },
            "contents": [
                {
                    "role": "user",
                    "parts": [{ "text": req.user_payload_json }]
                }
            ],
            "generationConfig": {
                "temperature": 0.1,
                "maxOutputTokens": 600
            }
        }),
        AiProviderFormat::OllamaChat => json!({
            "model": req.model_name,
            "stream": false,
            "options": {
                "temperature": 0.1
            },
            "messages": [
                { "role": "system", "content": req.system_prompt },
                { "role": "user", "content": req.user_payload_json }
            ]
        }),
    };

    serde_json::to_vec(&body_val).map_err(|e| format!("Failed serializing AI request JSON: {e}"))
}

pub fn extract_provider_completion_text(
    provider_format: AiProviderFormat,
    raw_body: &[u8],
) -> Result<String, AiProviderError> {
    let parsed: Value = serde_json::from_slice(raw_body)
        .map_err(|_| AiProviderError::InvalidResponse("malformed JSON payload".into()))?;

    let raw_text_opt = match provider_format {
        AiProviderFormat::OpenaiCompatible => parsed
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|first| first.get("message"))
            .and_then(|msg| msg.get("content"))
            .and_then(Value::as_str),
        AiProviderFormat::GoogleGemini => parsed
            .get("candidates")
            .and_then(|c| c.get(0))
            .and_then(|first| first.get("content"))
            .and_then(|cnt| cnt.get("parts"))
            .and_then(|parts| parts.get(0))
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str),
        AiProviderFormat::OllamaChat => parsed
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .or_else(|| parsed.get("response").and_then(Value::as_str)),
    };

    let Some(raw_text) = raw_text_opt else {
        return Err(AiProviderError::InvalidResponse(
            "missing text completion field".into(),
        ));
    };

    let sanitized: String = raw_text
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .take(MAX_EXPLANATION_CHARS)
        .collect();
    let trimmed = sanitized.trim().to_string();
    if trimmed.is_empty() {
        return Err(AiProviderError::InvalidResponse(
            "empty completion text".into(),
        ));
    }
    Ok(trimmed)
}

pub struct UnsupportedSecretStore;

impl SecretStore for UnsupportedSecretStore {
    fn is_available(&self) -> bool {
        false
    }
    fn save_secret(&self, _raw_secret: &str) -> Result<(), String> {
        Err("OS secret storage is unavailable on this platform.".into())
    }
    fn load_secret(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn clear_secret(&self) -> Result<(), String> {
        Ok(())
    }
}

pub struct UnsupportedAiProviderClient;

impl AiProviderClient for UnsupportedAiProviderClient {
    fn send_completion(
        &self,
        _req: &AiCompletionTransportRequest,
    ) -> Result<AiCompletionTransportResponse, AiProviderError> {
        Err(AiProviderError::OfflineOrUnreachable(
            "AI transport is unavailable on this platform".into(),
        ))
    }
}

#[cfg(test)]
pub mod mock {
    use std::sync::{Arc, Mutex};

    use super::{
        AiCompletionTransportRequest, AiCompletionTransportResponse, AiProviderClient,
        AiProviderError, SecretStore,
    };

    pub struct MockSecretStore {
        secret: Mutex<Option<String>>,
    }

    impl MockSecretStore {
        pub fn new() -> Arc<Self> {
            Arc::new(Self {
                secret: Mutex::new(None),
            })
        }
    }

    impl SecretStore for MockSecretStore {
        fn save_secret(&self, raw_secret: &str) -> Result<(), String> {
            let trimmed = raw_secret.trim();
            if trimmed.is_empty() {
                return Err("API key cannot be empty.".into());
            }
            *self.secret.lock().unwrap() = Some(trimmed.to_string());
            Ok(())
        }

        fn load_secret(&self) -> Result<Option<String>, String> {
            Ok(self.secret.lock().unwrap().clone())
        }

        fn clear_secret(&self) -> Result<(), String> {
            *self.secret.lock().unwrap() = None;
            Ok(())
        }
    }

    type HandlerFn = dyn Fn(&AiCompletionTransportRequest) -> Result<AiCompletionTransportResponse, AiProviderError>
        + Send
        + Sync;

    pub struct MockAiProviderClient {
        calls: Mutex<Vec<AiCompletionTransportRequest>>,
        handler: Mutex<Arc<HandlerFn>>,
    }

    impl MockAiProviderClient {
        pub fn new_succeeding(text: &str) -> Arc<Self> {
            let reply = text.to_string();
            Arc::new(Self {
                calls: Mutex::new(Vec::new()),
                handler: Mutex::new(Arc::new(move |_| {
                    Ok(AiCompletionTransportResponse {
                        http_status: 200,
                        plain_text: reply.clone(),
                    })
                })),
            })
        }

        pub fn set_error(&self, err: AiProviderError) {
            *self.handler.lock().unwrap() = Arc::new(move |_| Err(err.clone()));
        }

        pub fn set_success(&self, text: &str) {
            let reply = text.to_string();
            *self.handler.lock().unwrap() = Arc::new(move |_| {
                Ok(AiCompletionTransportResponse {
                    http_status: 200,
                    plain_text: reply.clone(),
                })
            });
        }

        pub fn set_delayed_success(&self, delay: std::time::Duration, text: &str) {
            let reply = text.to_string();
            *self.handler.lock().unwrap() = Arc::new(move |_| {
                std::thread::sleep(delay);
                Ok(AiCompletionTransportResponse {
                    http_status: 200,
                    plain_text: reply.clone(),
                })
            });
        }

        pub fn recorded_calls(&self) -> Vec<AiCompletionTransportRequest> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl AiProviderClient for MockAiProviderClient {
        fn send_completion(
            &self,
            req: &AiCompletionTransportRequest,
        ) -> Result<AiCompletionTransportResponse, AiProviderError> {
            self.calls.lock().unwrap().push(req.clone());
            let h = Arc::clone(&self.handler.lock().unwrap());
            h(req)
        }
    }
}
