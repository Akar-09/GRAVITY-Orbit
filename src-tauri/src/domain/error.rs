use serde::{Serialize, Serializer};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AppErrorCode {
    PlatformUnsupported,
    VolumeNotFound,
    DriveQueryFailed,
    ScanAlreadyRunning,
    ScanNotFound,
    TreeUnavailableForScan,
    ExplorerNodeNotFound,
    SnapshotNotFound,
    IncompatibleSnapshot,
    CleanupBusy,
    AiProviderFailed,
    DatabaseError,
    ValidationError,
    InternalError,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppErrorPayload {
    pub code: AppErrorCode,
    pub message: String,
    pub recoverable: bool,
    pub details: Option<String>,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Feature unavailable on this platform: {0}")]
    PlatformUnsupported(String),

    #[error("Volume not found: {0}")]
    VolumeNotFound(String),

    #[error("Drive query failed: {message}")]
    DriveQueryFailed {
        message: String,
        details: Option<String>,
    },

    #[error("A storage scan is already running ({0}).")]
    ScanAlreadyRunning(String),

    #[error("Scan not found or already finished: {0}")]
    ScanNotFound(String),

    #[error("Nested folder index is unavailable for scan '{0}'.")]
    TreeUnavailableForScan(String),

    #[error("Requested folder ({0}) was not found in this scan.")]
    ExplorerNodeNotFound(u32),

    #[error("Snapshot not found: {0}")]
    SnapshotNotFound(String),

    #[error("Incompatible snapshot: {0}")]
    IncompatibleSnapshot(String),

    #[error("Cleanup operation already in progress: {0}")]
    CleanupBusy(String),

    #[error("{0}")]
    AiProviderFailed(String),

    #[error("Local database error: {message}")]
    Database {
        message: String,
        details: Option<String>,
    },

    #[error("Invalid request: {0}")]
    Validation(String),

    #[error("Internal application error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn database(message: impl Into<String>, err: impl std::fmt::Display) -> Self {
        Self::Database {
            message: message.into(),
            details: Some(err.to_string()),
        }
    }

    pub fn drive_query(message: impl Into<String>, details: Option<String>) -> Self {
        Self::DriveQueryFailed {
            message: message.into(),
            details,
        }
    }

    pub fn to_payload(&self) -> AppErrorPayload {
        match self {
            Self::PlatformUnsupported(msg) => AppErrorPayload {
                code: AppErrorCode::PlatformUnsupported,
                message: msg.clone(),
                recoverable: true,
                details: None,
            },
            Self::VolumeNotFound(id) => AppErrorPayload {
                code: AppErrorCode::VolumeNotFound,
                message: format!("The requested volume ({id}) is no longer available."),
                recoverable: true,
                details: Some(id.clone()),
            },
            Self::DriveQueryFailed { message, details } => AppErrorPayload {
                code: AppErrorCode::DriveQueryFailed,
                message: message.clone(),
                recoverable: true,
                details: details.clone(),
            },
            Self::ScanAlreadyRunning(active_info) => AppErrorPayload {
                code: AppErrorCode::ScanAlreadyRunning,
                message: "Another storage scan is currently in progress. Cancel it or wait for it to finish before starting a new scan.".to_string(),
                recoverable: true,
                details: Some(active_info.clone()),
            },
            Self::ScanNotFound(scan_id) => AppErrorPayload {
                code: AppErrorCode::ScanNotFound,
                message: format!("No active scan matched '{scan_id}'."),
                recoverable: true,
                details: Some(scan_id.clone()),
            },
            Self::TreeUnavailableForScan(scan_id) => AppErrorPayload {
                code: AppErrorCode::TreeUnavailableForScan,
                message: "This saved scan only contains a top-level summary. Re-analyze storage to inspect nested folders and file types.".to_string(),
                recoverable: true,
                details: Some(scan_id.clone()),
            },
            Self::ExplorerNodeNotFound(dir_id) => AppErrorPayload {
                code: AppErrorCode::ExplorerNodeNotFound,
                message: format!("Folder #{dir_id} is not present in the current scan tree."),
                recoverable: true,
                details: Some(dir_id.to_string()),
            },
            Self::SnapshotNotFound(snapshot_id) => AppErrorPayload {
                code: AppErrorCode::SnapshotNotFound,
                message: format!("The requested snapshot ({snapshot_id}) does not exist or was pruned."),
                recoverable: true,
                details: Some(snapshot_id.clone()),
            },
            Self::IncompatibleSnapshot(reason) => AppErrorPayload {
                code: AppErrorCode::IncompatibleSnapshot,
                message: reason.clone(),
                recoverable: true,
                details: None,
            },
            Self::CleanupBusy(reason) => AppErrorPayload {
                code: AppErrorCode::CleanupBusy,
                message: reason.clone(),
                recoverable: true,
                details: None,
            },
            Self::AiProviderFailed(reason) => AppErrorPayload {
                code: AppErrorCode::AiProviderFailed,
                message: reason.clone(),
                recoverable: true,
                details: None,
            },
            Self::Database { message, details } => AppErrorPayload {
                code: AppErrorCode::DatabaseError,
                message: message.clone(),
                recoverable: false,
                details: details.clone(),
            },
            Self::Validation(msg) => AppErrorPayload {
                code: AppErrorCode::ValidationError,
                message: msg.clone(),
                recoverable: true,
                details: None,
            },
            Self::Internal(msg) => AppErrorPayload {
                code: AppErrorCode::InternalError,
                message: msg.clone(),
                recoverable: false,
                details: None,
            },
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_payload().serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;
