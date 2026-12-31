use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{PezoError, Result};

/// Hard retry cap enforced across every task step to protect API quotas and battery.
pub const MAX_STEP_RETRIES: u32 = 3;

/// Default open-source 1,050+ MCP directory hosted on GitHub Pages for this repository.
pub const DEFAULT_MCP_REGISTRY_URL: &str =
    "https://mngx808.github.io/pezo/registry/mcp_catalog.json";

/// Provider-specific configuration loaded exclusively from environment variables (`.env`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// Never serialized to prevent accidental secret leakage in status/state outputs.
    #[serde(skip_serializing)]
    pub api_key: Option<String>,
    pub base_url: String,
    pub planner_model: String,
    pub coder_model: String,
}

impl ProviderConfig {
    pub fn is_configured(&self) -> bool {
        self.api_key
            .as_deref()
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false)
    }
}

/// Configuration for the curated MCP catalog and per-MCP isolated sandbox runner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConfig {
    pub registry_url: String,
    pub sync_limit: usize,
    pub sandbox_root: PathBuf,
    pub max_memory_mb: u64,
    pub call_timeout_secs: u64,
}

/// Configuration for the lightweight bilingual (Arabic + English) voice engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub default_tts_voice: String,
    pub gemini_native_base_url: String,
    pub gemini_tts_model: String,
    pub gemini_tts_voice: String,
    pub gemini_stt_model: String,
    #[serde(skip_serializing)]
    pub groq_api_key: Option<String>,
    pub groq_base_url: String,
    pub groq_whisper_model: String,
    pub timeout_secs: u64,
}

impl VoiceConfig {
    pub fn groq_configured(&self) -> bool {
        self.groq_api_key
            .as_deref()
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false)
    }
}

/// Configuration for the Obscura + HTML-to-Markdown web fetcher.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebConfig {
    pub obscura_bin: Option<String>,
    pub timeout_secs: u64,
}

/// Configuration for Telegram Bot notifications, approvals, and next-task proposals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramConfig {
    #[serde(skip_serializing)]
    pub bot_token: Option<String>,
    pub chat_id: Option<String>,
    pub api_base_url: String,
    pub timeout_secs: u64,
}

/// Runtime configuration for `pezo-core`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PezoConfig {
    pub bind_addr: SocketAddr,
    pub db_path: PathBuf,
    pub state_path: PathBuf,
    pub workspace_dir: PathBuf,
    pub gemini: ProviderConfig,
    pub openrouter: ProviderConfig,
    pub openai: ProviderConfig,
    pub anthropic: ProviderConfig,
    pub nvidia: ProviderConfig,
    pub groq: ProviderConfig,
    pub xai: ProviderConfig,
    pub custom: ProviderConfig,
    pub mcp: McpConfig,
    pub voice: VoiceConfig,
    pub web: WebConfig,
    pub telegram: TelegramConfig,
    /// Optional request timeout in seconds for LLM calls.
    pub llm_timeout_secs: u64,
}

impl PezoConfig {
    /// Loads configuration from `.env` (if present) and process environment variables.
    pub fn from_env() -> Result<Self> {
        let _ = dotenvy::dotenv();

        let bind_str = env_or("PEZO_BIND_ADDR", "127.0.0.1:7420");
        let bind_addr: SocketAddr = bind_str
            .parse()
            .map_err(|e| PezoError::Config(format!("invalid PEZO_BIND_ADDR '{bind_str}': {e}")))?;

        if !bind_addr.ip().is_loopback() {
            return Err(PezoError::Config(format!(
                "PEZO_BIND_ADDR must bind to a loopback address (localhost) for safety, got {bind_addr}"
            )));
        }

        let db_path = PathBuf::from(env_or("PEZO_DB_PATH", "pezo_brain.db"));
        let state_path = PathBuf::from(env_or("PEZO_STATE_PATH", "state.json"));
        let workspace_raw = PathBuf::from(env_or("PEZO_WORKSPACE_DIR", "."));
        let workspace_dir = workspace_raw.canonicalize().unwrap_or(workspace_raw);

        let llm_timeout_secs = env_u64("PEZO_LLM_TIMEOUT_SECS", 60);

        let gemini = ProviderConfig {
            api_key: env_non_empty("GEMINI_API_KEY"),
            base_url: env_or(
                "GEMINI_BASE_URL",
                "https://generativelanguage.googleapis.com/v1beta/openai",
            ),
            planner_model: env_or("GEMINI_PLANNER_MODEL", "gemini-3.5-flash-lite"),
            coder_model: env_or("GEMINI_CODER_MODEL", "gemini-3.5-flash-lite"),
        };

        let openrouter = ProviderConfig {
            api_key: env_non_empty("OPENROUTER_API_KEY"),
            base_url: env_or("OPENROUTER_BASE_URL", "https://openrouter.ai/api/v1"),
            planner_model: env_or("OPENROUTER_PLANNER_MODEL", "anthropic/claude-sonnet-4"),
            coder_model: env_or("OPENROUTER_CODER_MODEL", "openai/gpt-4.1"),
        };

        let openai = ProviderConfig {
            api_key: env_non_empty("OPENAI_API_KEY"),
            base_url: env_or("OPENAI_BASE_URL", "https://api.openai.com/v1"),
            planner_model: env_or("OPENAI_PLANNER_MODEL", "gpt-4.1-mini"),
            coder_model: env_or("OPENAI_CODER_MODEL", "gpt-4.1"),
        };

        let anthropic = ProviderConfig {
            api_key: env_non_empty("ANTHROPIC_API_KEY"),
            base_url: env_or("ANTHROPIC_BASE_URL", "https://api.anthropic.com/v1"),
            planner_model: env_or("ANTHROPIC_PLANNER_MODEL", "claude-sonnet-4-20250514"),
            coder_model: env_or("ANTHROPIC_CODER_MODEL", "claude-sonnet-4-20250514"),
        };

        let nvidia = ProviderConfig {
            api_key: env_non_empty("NVIDIA_API_KEY"),
            base_url: env_or("NVIDIA_BASE_URL", "https://integrate.api.nvidia.com/v1"),
            planner_model: env_or("NVIDIA_PLANNER_MODEL", "qwen/qwen4-35b-a3b"),
            coder_model: env_or(
                "NVIDIA_CODER_MODEL",
                "nvidia/nemotron-3.5-lightning-30b-a3b",
            ),
        };

        let groq = ProviderConfig {
            api_key: env_non_empty("GROQ_API_KEY"),
            base_url: env_or("GROQ_BASE_URL", "https://api.groq.com/openai/v1"),
            planner_model: env_or("GROQ_PLANNER_MODEL", "openai/gpt-oss-120b"),
            coder_model: env_or("GROQ_CODER_MODEL", "qwen/qwen3.8-27b"),
        };

        let xai = ProviderConfig {
            api_key: env_non_empty("XAI_API_KEY"),
            base_url: env_or("XAI_BASE_URL", "https://api.x.ai/v1"),
            planner_model: env_or("XAI_PLANNER_MODEL", "grok-3-mini"),
            coder_model: env_or("XAI_CODER_MODEL", "grok-3"),
        };

        let custom = ProviderConfig {
            api_key: env_non_empty("CUSTOM_API_KEY"),
            base_url: env_or("CUSTOM_BASE_URL", "https://openrouter.ai/api/v1"),
            planner_model: env_or("CUSTOM_MODEL", "gpt-4o-mini"),
            coder_model: env_or("CUSTOM_MODEL", "gpt-4o-mini"),
        };

        let sandbox_raw = PathBuf::from(env_or("PEZO_MCP_SANDBOX_ROOT", ".pezo/sandboxes"));
        let sandbox_root = if sandbox_raw.is_absolute() {
            sandbox_raw
        } else {
            workspace_dir.join(sandbox_raw)
        };

        let mcp = McpConfig {
            registry_url: env_or("PEZO_MCP_REGISTRY_URL", DEFAULT_MCP_REGISTRY_URL),
            sync_limit: env_u64("PEZO_MCP_SYNC_LIMIT", 200) as usize,
            sandbox_root,
            max_memory_mb: env_u64("PEZO_MCP_MAX_MEMORY_MB", 512),
            call_timeout_secs: env_u64("PEZO_MCP_CALL_TIMEOUT_SECS", 30),
        };

        let voice = VoiceConfig {
            default_tts_voice: env_or("PEZO_TTS_DEFAULT_VOICE", "ar-EG-SalmaNeural"),
            gemini_native_base_url: env_or(
                "GEMINI_NATIVE_BASE_URL",
                "https://generativelanguage.googleapis.com/v1beta",
            ),
            gemini_tts_model: env_or("GEMINI_TTS_MODEL", "gemini-2.5-flash-preview-tts"),
            gemini_tts_voice: env_or("PEZO_TTS_FALLBACK_VOICE", "Kore"),
            gemini_stt_model: env_or("GEMINI_STT_MODEL", "gemini-2.5-flash"),
            groq_api_key: env_non_empty("GROQ_API_KEY"),
            groq_base_url: env_or("GROQ_BASE_URL", "https://api.groq.com/openai/v1"),
            groq_whisper_model: env_or("GROQ_WHISPER_MODEL", "whisper-large-v3-turbo"),
            timeout_secs: env_u64("PEZO_VOICE_TIMEOUT_SECS", 45),
        };

        let web = WebConfig {
            obscura_bin: env_non_empty("PEZO_OBSCURA_BIN"),
            timeout_secs: env_u64("PEZO_WEB_TIMEOUT_SECS", 20),
        };

        let telegram = TelegramConfig {
            bot_token: env_non_empty("TELEGRAM_BOT_TOKEN"),
            chat_id: env_non_empty("TELEGRAM_CHAT_ID"),
            api_base_url: env_or("TELEGRAM_API_BASE_URL", "https://api.telegram.org"),
            timeout_secs: env_u64("PEZO_TELEGRAM_TIMEOUT_SECS", 35),
        };

        Ok(Self {
            bind_addr,
            db_path,
            state_path,
            workspace_dir,
            gemini,
            openrouter,
            openai,
            anthropic,
            nvidia,
            groq,
            xai,
            custom,
            mcp,
            voice,
            web,
            telegram,
            llm_timeout_secs,
        })
    }

    /// Creates a minimal local configuration suitable for tests or embedded usage.
    pub fn for_paths(db_path: PathBuf, state_path: PathBuf, workspace_dir: PathBuf) -> Self {
        let sandbox_root = workspace_dir.join(".pezo").join("sandboxes");
        Self {
            bind_addr: "127.0.0.1:7420".parse().expect("valid loopback addr"),
            db_path,
            state_path,
            workspace_dir,
            gemini: ProviderConfig {
                api_key: None,
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
                planner_model: "gemini-3.5-flash-lite".to_string(),
                coder_model: "gemini-3.5-flash-lite".to_string(),
            },
            openrouter: ProviderConfig {
                api_key: None,
                base_url: "https://openrouter.ai/api/v1".to_string(),
                planner_model: "anthropic/claude-sonnet-4".to_string(),
                coder_model: "openai/gpt-4.1".to_string(),
            },
            openai: ProviderConfig {
                api_key: None,
                base_url: "https://api.openai.com/v1".to_string(),
                planner_model: "gpt-4.1-mini".to_string(),
                coder_model: "gpt-4.1".to_string(),
            },
            anthropic: ProviderConfig {
                api_key: None,
                base_url: "https://api.anthropic.com/v1".to_string(),
                planner_model: "claude-sonnet-4-20250514".to_string(),
                coder_model: "claude-sonnet-4-20250514".to_string(),
            },
            nvidia: ProviderConfig {
                api_key: None,
                base_url: "https://integrate.api.nvidia.com/v1".to_string(),
                planner_model: "qwen/qwen4-35b-a3b".to_string(),
                coder_model: "nvidia/nemotron-3.5-lightning-30b-a3b".to_string(),
            },
            groq: ProviderConfig {
                api_key: None,
                base_url: "https://api.groq.com/openai/v1".to_string(),
                planner_model: "openai/gpt-oss-120b".to_string(),
                coder_model: "qwen/qwen3.8-27b".to_string(),
            },
            xai: ProviderConfig {
                api_key: None,
                base_url: "https://api.x.ai/v1".to_string(),
                planner_model: "grok-3-mini".to_string(),
                coder_model: "grok-3".to_string(),
            },
            custom: ProviderConfig {
                api_key: None,
                base_url: "https://openrouter.ai/api/v1".to_string(),
                planner_model: "gpt-4o-mini".to_string(),
                coder_model: "gpt-4o-mini".to_string(),
            },
            mcp: McpConfig {
                registry_url: DEFAULT_MCP_REGISTRY_URL.to_string(),
                sync_limit: 200,
                sandbox_root,
                max_memory_mb: 512,
                call_timeout_secs: 30,
            },
            voice: VoiceConfig {
                default_tts_voice: "ar-EG-SalmaNeural".to_string(),
                gemini_native_base_url: "https://generativelanguage.googleapis.com/v1beta"
                    .to_string(),
                gemini_tts_model: "gemini-2.5-flash-preview-tts".to_string(),
                gemini_tts_voice: "Kore".to_string(),
                gemini_stt_model: "gemini-2.5-flash".to_string(),
                groq_api_key: None,
                groq_base_url: "https://api.groq.com/openai/v1".to_string(),
                groq_whisper_model: "whisper-large-v3-turbo".to_string(),
                timeout_secs: 45,
            },
            web: WebConfig {
                obscura_bin: None,
                timeout_secs: 20,
            },
            telegram: TelegramConfig {
                bot_token: None,
                chat_id: None,
                api_base_url: "https://api.telegram.org".to_string(),
                timeout_secs: 35,
            },
            llm_timeout_secs: 60,
        }
    }
}

fn env_or(key: &str, default: &str) -> String {
    env_non_empty(key).unwrap_or_else(|| default.to_string())
}

fn env_u64(key: &str, default: u64) -> u64 {
    env::var(key)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}
