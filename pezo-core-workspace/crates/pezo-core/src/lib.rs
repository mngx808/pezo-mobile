pub mod agent;
pub mod api;
pub mod brain;
pub mod config;
pub mod error;
pub mod llm;
pub mod mcp_catalog;
pub mod mcp_sandbox;
pub mod safety;
pub mod secrets;
pub mod state;
pub mod telegram;
pub mod tools;
pub mod voice;
pub mod web;

use std::sync::Arc;

use agent::AgentEngine;
use brain::Brain;
use config::PezoConfig;
use error::Result;
use llm::MultiLlmRouter;
use mcp_catalog::McpCatalog;
use mcp_sandbox::McpSandboxManager;
use safety::SafetyGate;
use secrets::SecretVault;
use state::StateStore;
use telegram::TelegramBot;
use tools::ToolExecutor;
use voice::VoiceEngine;
use web::WebFetcher;

/// Full `pezo-core` v0.3 runtime combining the Agent Engine, 1000+ MCP Catalog & Sandbox Manager,
/// lightweight bilingual Voice Engine, Obscura/HTML-to-Markdown Web Fetcher, Telegram Bot,
/// and secure local `.env` SecretVault.
#[derive(Clone)]
pub struct PezoRuntime {
    pub config: PezoConfig,
    pub engine: Arc<AgentEngine>,
    pub mcp: Arc<McpSandboxManager>,
    pub voice: Arc<VoiceEngine>,
    pub web: Arc<WebFetcher>,
    pub telegram: Arc<TelegramBot>,
    pub secrets: Arc<SecretVault>,
}

/// Builds the full `v0.3` runtime wired from `PezoConfig`.
pub fn build_runtime(config: &PezoConfig) -> Result<PezoRuntime> {
    let brain = Brain::open(&config.db_path)?;
    let state_store = StateStore::new(&config.state_path);
    let llm = Arc::new(MultiLlmRouter::from_config(config)?);
    let tools = ToolExecutor::new(config.workspace_dir.clone());
    let safety = SafetyGate::default();

    let catalog = McpCatalog::open(&config.db_path, config.mcp.registry_url.clone())?;
    let mcp = Arc::new(McpSandboxManager::new(catalog, &config.mcp));
    let voice = Arc::new(VoiceEngine::from_config(config)?);
    let web = Arc::new(WebFetcher::from_config(&config.web)?);
    let telegram = Arc::new(TelegramBot::from_config(&config.telegram)?);
    let secrets = Arc::new(SecretVault::new(config.workspace_dir.join(".env")));

    let engine = Arc::new(
        AgentEngine::new(brain, state_store, llm, tools, safety)
            .with_mcp(mcp.clone())
            .with_web(web.clone())
            .with_telegram(telegram.clone()),
    );

    Ok(PezoRuntime {
        config: config.clone(),
        engine,
        mcp,
        voice,
        web,
        telegram,
        secrets,
    })
}

/// Backwards-compatible helper returning only the wired `AgentEngine`.
pub fn build_engine(config: &PezoConfig) -> Result<Arc<AgentEngine>> {
    Ok(build_runtime(config)?.engine)
}
