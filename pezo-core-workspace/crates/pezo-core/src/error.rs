use thiserror::Error;

/// Unified error type for `pezo-core`.
#[derive(Debug, Error)]
pub enum PezoError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("LLM routing error: {0}")]
    Llm(String),

    #[error("MCP error: {0}")]
    Mcp(String),

    #[error("voice engine error: {0}")]
    Voice(String),

    #[error("tool execution error: {0}")]
    Tool(String),

    #[error("safety gate rejected action: {0}")]
    SafetyRejected(String),

    #[error("action requires explicit user approval (approval_id={approval_id}): {reason}")]
    ApprovalRequired {
        approval_id: String,
        reason: String,
    },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("retry limit exceeded ({max_retries}): {last_error}")]
    RetryLimitExceeded {
        max_retries: u32,
        last_error: String,
    },
}

pub type Result<T> = std::result::Result<T, PezoError>;
