#![forbid(unsafe_code)]

use rusqlite::{params, Connection};

use crate::domain::error::{AppError, AppResult};
use crate::domain::settings::{AiProviderFormat, AiSummaryMode};
use crate::domain::summary::{AiAuditLogEntry, SummaryQuestionIntent, MAX_AI_AUDIT_LOG_ROWS};

pub struct NewAiAuditEntry<'a> {
    pub request_id: &'a str,
    pub created_at: &'a str,
    pub provider_mode: AiSummaryMode,
    pub provider_format: AiProviderFormat,
    pub endpoint_origin: &'a str,
    pub model_name: &'a str,
    pub question_intent: SummaryQuestionIntent,
    pub payload_bytes: usize,
    pub succeeded: bool,
    pub http_status: Option<u16>,
    pub error_code: Option<&'a str>,
}

fn mode_to_db_str(mode: AiSummaryMode) -> &'static str {
    match mode {
        AiSummaryMode::ExternalHttps => "external_https",
        AiSummaryMode::LocalLoopback | AiSummaryMode::Off => "local_loopback",
    }
}

fn mode_from_db_str(raw: &str) -> AiSummaryMode {
    match raw {
        "external_https" => AiSummaryMode::ExternalHttps,
        _ => AiSummaryMode::LocalLoopback,
    }
}

fn format_to_db_str(fmt: AiProviderFormat) -> &'static str {
    match fmt {
        AiProviderFormat::OpenaiCompatible => "openai_compatible",
        AiProviderFormat::GoogleGemini => "google_gemini",
        AiProviderFormat::OllamaChat => "ollama_chat",
    }
}

fn format_from_db_str(raw: &str) -> AiProviderFormat {
    match raw {
        "google_gemini" => AiProviderFormat::GoogleGemini,
        "ollama_chat" => AiProviderFormat::OllamaChat,
        _ => AiProviderFormat::OpenaiCompatible,
    }
}

pub fn insert_ai_audit_entry(conn: &Connection, entry: &NewAiAuditEntry<'_>) -> AppResult<()> {
    let payload_i64 = i64::try_from(entry.payload_bytes).unwrap_or(i64::MAX);
    let outcome = if entry.succeeded {
        "succeeded"
    } else {
        "failed"
    };
    let status_i64 = entry.http_status.map(i64::from);

    conn.execute(
        r#"
        INSERT INTO ai_request_audit_log (
            request_id,
            created_at,
            provider_mode,
            provider_format,
            endpoint_origin,
            model_name,
            question_intent,
            payload_bytes,
            outcome,
            http_status,
            error_code
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        "#,
        params![
            entry.request_id,
            entry.created_at,
            mode_to_db_str(entry.provider_mode),
            format_to_db_str(entry.provider_format),
            entry.endpoint_origin,
            entry.model_name,
            entry.question_intent.as_db_str(),
            payload_i64,
            outcome,
            status_i64,
            entry.error_code,
        ],
    )
    .map_err(|e| AppError::database("Failed recording AI request audit entry.", e))?;

    prune_ai_audit_log(conn)
}

pub fn count_ai_audit_entries(conn: &Connection) -> AppResult<usize> {
    let cnt: i64 = conn
        .query_row("SELECT COUNT(*) FROM ai_request_audit_log", [], |row| {
            row.get(0)
        })
        .map_err(|e| AppError::database("Failed counting AI audit log rows.", e))?;
    Ok(usize::try_from(cnt.max(0)).unwrap_or(0))
}

pub fn list_recent_ai_audit_entries(
    conn: &Connection,
    limit: usize,
) -> AppResult<Vec<AiAuditLogEntry>> {
    let lim = i64::try_from(limit).unwrap_or(20);
    let mut stmt = conn
        .prepare(
            r#"
            SELECT request_id, created_at, provider_mode, provider_format,
                   endpoint_origin, model_name, question_intent, payload_bytes,
                   outcome, http_status, error_code
            FROM ai_request_audit_log
            ORDER BY created_at DESC, request_id DESC
            LIMIT ?1
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing AI audit log query.", e))?;

    let iter = stmt
        .query_map(params![lim], |row| {
            let mode_raw: String = row.get(2)?;
            let fmt_raw: String = row.get(3)?;
            let intent_raw: String = row.get(6)?;
            let bytes_raw: i64 = row.get(7)?;
            let outcome_raw: String = row.get(8)?;
            let status_raw: Option<i64> = row.get(9)?;
            Ok(AiAuditLogEntry {
                request_id: row.get(0)?,
                created_at: row.get(1)?,
                provider_mode: mode_from_db_str(&mode_raw),
                provider_format: format_from_db_str(&fmt_raw),
                endpoint_origin: row.get(4)?,
                model_name: row.get(5)?,
                question_intent: SummaryQuestionIntent::from_db_str(&intent_raw),
                payload_bytes: u64::try_from(bytes_raw.max(0)).unwrap_or(0),
                succeeded: outcome_raw == "succeeded",
                http_status: status_raw.and_then(|s| u16::try_from(s).ok()),
                error_code: row.get(10)?,
            })
        })
        .map_err(|e| AppError::database("Failed querying AI audit log.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding AI audit log row.", e))?);
    }
    Ok(out)
}

pub fn prune_ai_audit_log(conn: &Connection) -> AppResult<()> {
    let cap = i64::try_from(MAX_AI_AUDIT_LOG_ROWS).unwrap_or(50);
    conn.execute(
        r#"
        DELETE FROM ai_request_audit_log
        WHERE request_id NOT IN (
            SELECT request_id
            FROM ai_request_audit_log
            ORDER BY created_at DESC, request_id DESC
            LIMIT ?1
        )
        "#,
        params![cap],
    )
    .map_err(|e| AppError::database("Failed pruning AI audit log.", e))?;
    Ok(())
}
