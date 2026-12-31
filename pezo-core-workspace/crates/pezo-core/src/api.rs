use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::info;

use crate::agent::{AgentEngine, ChatAttachment, ChatOptions};
use crate::brain::NewNode;
use crate::error::PezoError;
use crate::llm::{curated_model_presets, LlmOverride, ProviderKind, ThinkingEffort};
use crate::mcp_catalog::{CatalogSearchQuery, CustomMcpSpec};
use crate::mcp_sandbox::McpSandboxManager;
use crate::safety::ApprovalPolicy;
use crate::secrets::{sha256_hex, SecretVault};
use crate::state::PortableState;
use crate::telegram::TelegramBot;
use crate::tools::ToolCall;
use crate::voice::{SttRequest, TtsRequest, VoiceEngine};
use crate::web::{WebFetchRequest, WebFetcher};
use crate::PezoRuntime;

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<AgentEngine>,
    pub mcp: Arc<McpSandboxManager>,
    pub voice: Arc<VoiceEngine>,
    pub web: Arc<WebFetcher>,
    pub telegram: Arc<TelegramBot>,
    pub secrets: Arc<SecretVault>,
    pub db_path: PathBuf,
    pub mcp_sync_limit: usize,
}

/// Builds the full `v0.4` Axum HTTP API router for `pezo-core` (used by Desktop UI/CLI and Kotlin Android).
pub fn build_router_from_runtime(runtime: &PezoRuntime) -> Router {
    let state = AppState {
        engine: runtime.engine.clone(),
        mcp: runtime.mcp.clone(),
        voice: runtime.voice.clone(),
        web: runtime.web.clone(),
        telegram: runtime.telegram.clone(),
        secrets: runtime.secrets.clone(),
        db_path: runtime.config.db_path.clone(),
        mcp_sync_limit: runtime.config.mcp.sync_limit,
    };
    build_router_with_state(state)
}

/// Builds the router when constructed with explicit state dependencies.
pub fn build_router_with_state(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/chat", post(chat_message))
        .route("/api/v1/chat", post(chat_message))
        .route("/models", get(list_models))
        .route("/api/v1/models", get(list_models))
        .route("/api/v1/state", get(get_state))
        .route("/api/v1/tasks", get(list_tasks).post(create_and_run_task))
        .route("/api/v1/tasks/{id}", get(get_task))
        .route("/api/v1/tasks/{id}/resume", post(resume_task))
        .route("/api/v1/approvals", get(list_approvals))
        .route("/api/v1/approvals/{id}", post(resolve_approval))
        .route("/api/v1/memory/nodes", get(list_nodes).post(add_node))
        .route("/api/v1/memory/synapses", post(upsert_synapse))
        .route("/api/v1/memory/recall", get(recall_memory))
        .route("/api/v1/tools/execute", post(execute_tool))
        // ---------------------------------------------------------------------
        // MCP Store (Curated 100-MCP Catalog) + Isolated Sandbox Manager
        // ---------------------------------------------------------------------
        .route("/mcp/catalog", get(search_mcp_catalog))
        .route("/api/v1/mcp/catalog", get(search_mcp_catalog))
        .route("/mcp/catalog/sync", post(sync_mcp_catalog))
        .route("/api/v1/mcp/catalog/sync", post(sync_mcp_catalog))
        .route("/mcp/catalog/custom", post(register_custom_mcp))
        .route("/api/v1/mcp/catalog/custom", post(register_custom_mcp))
        .route("/mcp/active", get(list_active_mcps))
        .route("/api/v1/mcp/active", get(list_active_mcps))
        .route("/mcp/toggle", post(toggle_mcp_body))
        .route("/api/v1/mcp/toggle", post(toggle_mcp_body))
        .route("/mcp/{id}/toggle", post(toggle_mcp_path))
        .route("/api/v1/mcp/{id}/toggle", post(toggle_mcp_path))
        .route("/mcp/{id}/pin", patch(pin_mcp_path))
        .route("/api/v1/mcp/{id}/pin", patch(pin_mcp_path))
        .route("/mcp/{id}/config", patch(update_mcp_config))
        .route("/api/v1/mcp/{id}/config", patch(update_mcp_config))
        .route("/mcp/{id}/call", post(call_mcp_tool))
        .route("/api/v1/mcp/{id}/call", post(call_mcp_tool))
        // ---------------------------------------------------------------------
        // Lightweight Bilingual Voice Engine (Arabic + English)
        // ---------------------------------------------------------------------
        .route("/voice/status", get(voice_status))
        .route("/api/v1/voice/status", get(voice_status))
        .route("/voice/tts", post(voice_tts))
        .route("/api/v1/voice/tts", post(voice_tts))
        .route("/voice/stt", post(voice_stt))
        .route("/api/v1/voice/stt", post(voice_stt))
        // ---------------------------------------------------------------------
        // Obscura/HTML-to-Markdown Web Fetcher + Telegram Bot
        // ---------------------------------------------------------------------
        .route("/web/status", get(web_status))
        .route("/api/v1/web/status", get(web_status))
        .route("/web/fetch", post(web_fetch))
        .route("/api/v1/web/fetch", post(web_fetch))
        .route("/telegram/status", get(telegram_status))
        .route("/api/v1/telegram/status", get(telegram_status))
        .route("/telegram/notify", post(telegram_notify))
        .route("/api/v1/telegram/notify", post(telegram_notify))
        .route("/telegram/poll", post(telegram_poll))
        .route("/api/v1/telegram/poll", post(telegram_poll))
        // ---------------------------------------------------------------------
        // Secure API Keys Vault (with live Test Connection) + Brain/State Sync
        // ---------------------------------------------------------------------
        .route("/config/keys", get(get_keys_status).post(update_keys_vault))
        .route("/api/v1/config/keys", get(get_keys_status).post(update_keys_vault))
        .route("/config/keys/test", post(test_key_connection))
        .route("/api/v1/config/keys/test", post(test_key_connection))
        .route("/sync/status", get(sync_status))
        .route("/api/v1/sync/status", get(sync_status))
        .route("/sync/bundle", get(export_sync_bundle).post(import_sync_bundle))
        .route("/api/v1/sync/bundle", get(export_sync_bundle).post(import_sync_bundle))
        // ---------------------------------------------------------------------
        // v0.5 Live Model Pulse, Chat Sessions & Archive, Neural Graph, Self-Learning & Skills
        // ---------------------------------------------------------------------
        .route("/models/pulse", get(pulse_live_models).post(pulse_live_models))
        .route("/api/v1/models/pulse", get(pulse_live_models).post(pulse_live_models))
        .route("/sessions", get(list_chat_sessions).post(create_chat_session))
        .route("/sessions/{id}", patch(update_chat_session).delete(delete_chat_session))
        .route("/sessions/{id}/messages", get(get_session_messages))
        .route("/memory/graph", get(get_memory_graph))
        .route("/memory/nodes/{id}", patch(update_memory_node).delete(delete_memory_node))
        .route("/learning/rules", get(list_learning_rules).post(create_learning_rule))
        .route("/learning/rules/{id}", patch(toggle_learning_rule).delete(delete_learning_rule))
        .route("/skills", get(list_skills).post(upsert_skill))
        .route("/skills/{id}", patch(toggle_skill).delete(delete_skill))
        .route("/loop/status", get(get_loop_status))
        .route("/api/v1/loop/status", get(get_loop_status))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

/// Serves the HTTP API strictly on a loopback address (`127.0.0.1` / `::1`) with graceful
/// shutdown that terminates any active MCP sandbox processes.
pub async fn serve_runtime(runtime: &PezoRuntime, bind_addr: SocketAddr) -> crate::error::Result<()> {
    if !bind_addr.ip().is_loopback() {
        return Err(PezoError::Config(format!(
            "refusing to bind pezo-core API to non-loopback address {bind_addr}"
        )));
    }
    let router = build_router_from_runtime(runtime);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    info!(%bind_addr, "Pezo Core v0.2 localhost HTTP API listening");

    let mcp_for_shutdown = runtime.mcp.clone();
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            info!("Shutdown signal received; terminating active MCP sandboxes");
            mcp_for_shutdown.shutdown_all().await;
        })
        .await?;
    Ok(())
}

struct ApiError(PezoError);

impl From<PezoError> for ApiError {
    fn from(value: PezoError) -> Self {
        Self(value)
    }
}

impl From<std::io::Error> for ApiError {
    fn from(value: std::io::Error) -> Self {
        Self(PezoError::Io(value))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = match &self.0 {
            PezoError::NotFound(msg) => (
                StatusCode::NOT_FOUND,
                json!({ "error": "not_found", "message": msg }),
            ),
            PezoError::Config(msg) | PezoError::Tool(msg) => (
                StatusCode::BAD_REQUEST,
                json!({ "error": "bad_request", "message": msg }),
            ),
            PezoError::Mcp(msg) => (
                StatusCode::BAD_GATEWAY,
                json!({ "error": "mcp_error", "message": msg }),
            ),
            PezoError::Voice(msg) => (
                StatusCode::BAD_GATEWAY,
                json!({ "error": "voice_error", "message": msg }),
            ),
            PezoError::SafetyRejected(msg) => (
                StatusCode::FORBIDDEN,
                json!({ "error": "safety_rejected", "message": msg }),
            ),
            PezoError::ApprovalRequired {
                approval_id,
                reason,
            } => (
                StatusCode::ACCEPTED,
                json!({
                    "status": "awaiting_approval",
                    "approval_id": approval_id,
                    "reason": reason
                }),
            ),
            PezoError::RetryLimitExceeded {
                max_retries,
                last_error,
            } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({
                    "error": "retry_limit_exceeded",
                    "max_retries": max_retries,
                    "message": last_error
                }),
            ),
            other => (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": "internal_error", "message": other.to_string() }),
            ),
        };
        (status, Json(body)).into_response()
    }
}

type ApiResult<T> = std::result::Result<T, ApiError>;

async fn health(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let stats = state.engine.brain().stats()?;
    let providers = state.engine.llm().provider_statuses();
    let total_mcp = state.mcp.catalog().total_count()?;
    let enabled_mcp = state.mcp.catalog().enabled_count()?;
    let active_mcps = state.mcp.list_active().await;

    Ok(Json(json!({
        "status": "ok",
        "name": "pezo-core",
        "version": env!("CARGO_PKG_VERSION"),
        "workspace": state.engine.tools().workspace_root(),
        "brain": stats,
        "providers": providers,
        "mcp": {
            "total_catalog": total_mcp,
            "enabled_count": enabled_mcp,
            "active_sandboxes": active_mcps.len(),
            "bwrap_available": state.mcp.bwrap_available(),
        },
        "voice": state.voice.status(),
        "web": state.web.status(),
        "telegram": state.telegram.status(),
    })))
}

async fn get_state(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let portable = state.engine.state_store().load()?;
    Ok(Json(serde_json::to_value(portable).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CreateTaskBody {
    goal: String,
}

async fn create_and_run_task(
    State(state): State<AppState>,
    Json(body): Json<CreateTaskBody>,
) -> ApiResult<Json<Value>> {
    if body.goal.trim().is_empty() {
        return Err(ApiError(PezoError::Config("goal cannot be empty".into())));
    }
    let result = state
        .engine
        .run_goal(&body.goal, &ApprovalPolicy::PersistAndPause)
        .await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default = "default_limit")]
    limit: usize,
    kind: Option<String>,
}

fn default_limit() -> usize {
    25
}

async fn list_tasks(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    let tasks = state.engine.brain().list_tasks(q.limit.clamp(1, 200))?;
    Ok(Json(json!({ "tasks": tasks })))
}

async fn get_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let task = state
        .engine
        .brain()
        .get_task(&id)?
        .ok_or_else(|| PezoError::NotFound(format!("task '{id}' not found")))?;
    let checkpoints = state.engine.brain().list_checkpoints(&id)?;
    Ok(Json(json!({
        "task": task,
        "checkpoints": checkpoints,
    })))
}

async fn resume_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let result = state
        .engine
        .resume_task(&id, &ApprovalPolicy::PersistAndPause)
        .await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

async fn list_approvals(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let approvals = state.engine.brain().list_pending_approvals()?;
    Ok(Json(json!({ "approvals": approvals })))
}

#[derive(Deserialize)]
struct ApprovalDecisionBody {
    approve: bool,
    #[serde(default)]
    auto_resume: bool,
}

async fn resolve_approval(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ApprovalDecisionBody>,
) -> ApiResult<Json<Value>> {
    let approval = state.engine.brain().resolve_approval(&id, body.approve)?;

    let resumed = if body.approve && body.auto_resume {
        if let Some(ref task_id) = approval.task_id {
            Some(
                state
                    .engine
                    .resume_task(task_id, &ApprovalPolicy::PersistAndPause)
                    .await?,
            )
        } else {
            None
        }
    } else {
        None
    };

    Ok(Json(json!({
        "approval": approval,
        "resumed": resumed,
    })))
}

async fn add_node(
    State(state): State<AppState>,
    Json(body): Json<NewNode>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let node = state.engine.brain().add_node(body)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(node).unwrap_or_default()),
    ))
}

async fn list_nodes(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    let nodes = state
        .engine
        .brain()
        .list_nodes(q.kind.as_deref(), q.limit.clamp(1, 200))?;
    Ok(Json(json!({ "nodes": nodes })))
}

#[derive(Deserialize)]
struct UpsertSynapseBody {
    source_id: String,
    target_id: String,
    relation: String,
    #[serde(default = "default_weight")]
    weight: f64,
}

fn default_weight() -> f64 {
    0.5
}

async fn upsert_synapse(
    State(state): State<AppState>,
    Json(body): Json<UpsertSynapseBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let synapse = state.engine.brain().upsert_synapse(
        &body.source_id,
        &body.target_id,
        &body.relation,
        body.weight,
    )?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(synapse).unwrap_or_default()),
    ))
}

#[derive(Deserialize)]
struct RecallQuery {
    q: String,
    #[serde(default = "default_recall_limit")]
    limit: usize,
    #[serde(default = "default_hops")]
    hops: usize,
}

fn default_recall_limit() -> usize {
    6
}

fn default_hops() -> usize {
    2
}

async fn recall_memory(
    State(state): State<AppState>,
    Query(query): Query<RecallQuery>,
) -> ApiResult<Json<Value>> {
    let activated = state.engine.brain().recall_spreading_activation(
        &query.q,
        query.limit.clamp(1, 50),
        query.hops.clamp(0, 4),
    )?;
    Ok(Json(json!({
        "query": query.q,
        "results": activated,
    })))
}

#[derive(Serialize)]
struct DirectToolResponse {
    status: &'static str,
    output: crate::tools::ToolOutput,
}

async fn execute_tool(
    State(state): State<AppState>,
    Json(call): Json<ToolCall>,
) -> ApiResult<Json<DirectToolResponse>> {
    let output = state
        .engine
        .execute_tool_direct(&call, &ApprovalPolicy::PersistAndPause)
        .await?;
    Ok(Json(DirectToolResponse {
        status: "completed",
        output,
    }))
}

// =============================================================================
// MCP Catalog & Isolated Sandbox Endpoints
// =============================================================================

#[derive(Deserialize)]
struct McpCatalogParams {
    q: Option<String>,
    category: Option<String>,
    #[serde(default)]
    enabled_only: bool,
    #[serde(default)]
    pinned_or_enabled_only: bool,
    #[serde(default = "default_mcp_limit")]
    limit: usize,
    #[serde(default)]
    offset: usize,
}

fn default_mcp_limit() -> usize {
    100
}

async fn search_mcp_catalog(
    State(state): State<AppState>,
    Query(p): Query<McpCatalogParams>,
) -> ApiResult<Json<Value>> {
    let res = state.mcp.catalog().search(&CatalogSearchQuery {
        q: p.q,
        category: p.category,
        enabled_only: p.enabled_only,
        pinned_or_enabled_only: p.pinned_or_enabled_only,
        limit: p.limit,
        offset: p.offset,
    })?;
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
struct SyncCatalogBody {
    limit: Option<usize>,
    registry_url: Option<String>,
}

async fn sync_mcp_catalog(
    State(state): State<AppState>,
    body: Option<Json<SyncCatalogBody>>,
) -> ApiResult<Json<Value>> {
    let parsed = body.map(|b| b.0).unwrap_or_default();
    let limit = parsed.limit.unwrap_or(state.mcp_sync_limit);
    let report = match parsed.registry_url.as_deref().filter(|u| !u.trim().is_empty()) {
        Some(url) => state.mcp.catalog().sync_from_url(url, limit).await?,
        None => state.mcp.catalog().sync_from_registry(limit).await?,
    };
    Ok(Json(serde_json::to_value(report).unwrap_or_default()))
}

#[derive(Deserialize)]
struct PinMcpBody {
    pinned: bool,
}

async fn pin_mcp_path(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PinMcpBody>,
) -> ApiResult<Json<Value>> {
    let entry = state.mcp.catalog().set_pinned(&id, body.pinned)?;
    Ok(Json(serde_json::to_value(entry).unwrap_or_default()))
}

async fn register_custom_mcp(
    State(state): State<AppState>,
    Json(spec): Json<CustomMcpSpec>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let entry = state.mcp.catalog().register_custom(spec)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(entry).unwrap_or_default()),
    ))
}

async fn list_active_mcps(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let active = state.mcp.list_active().await;
    let tools = state.mcp.active_tools().await;
    Ok(Json(json!({
        "active_count": active.len(),
        "active_tool_count": tools.len(),
        "bwrap_available": state.mcp.bwrap_available(),
        "servers": active,
        "tools": tools,
    })))
}

#[derive(Deserialize)]
struct TogglePathBody {
    enabled: bool,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    allow_network: Option<bool>,
}

async fn toggle_mcp_path(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TogglePathBody>,
) -> ApiResult<Json<Value>> {
    if body.env.is_some() || body.args.is_some() || body.allow_network.is_some() {
        state
            .mcp
            .catalog()
            .update_config(&id, body.env, body.args, body.allow_network)?;
    }
    let result = state.mcp.toggle(&id, body.enabled).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

#[derive(Deserialize)]
struct ToggleFullBody {
    id: String,
    enabled: bool,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    allow_network: Option<bool>,
}

async fn toggle_mcp_body(
    State(state): State<AppState>,
    Json(body): Json<ToggleFullBody>,
) -> ApiResult<Json<Value>> {
    if body.env.is_some() || body.args.is_some() || body.allow_network.is_some() {
        state
            .mcp
            .catalog()
            .update_config(&body.id, body.env, body.args, body.allow_network)?;
    }
    let result = state.mcp.toggle(&body.id, body.enabled).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

#[derive(Deserialize)]
struct UpdateMcpConfigBody {
    #[serde(default)]
    env: Option<HashMap<String, String>>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    allow_network: Option<bool>,
}

async fn update_mcp_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMcpConfigBody>,
) -> ApiResult<Json<Value>> {
    let entry = state
        .mcp
        .catalog()
        .update_config(&id, body.env, body.args, body.allow_network)?;
    Ok(Json(serde_json::to_value(entry).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CallMcpBody {
    tool_name: String,
    #[serde(default)]
    arguments: Value,
}

async fn call_mcp_tool(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CallMcpBody>,
) -> ApiResult<Json<DirectToolResponse>> {
    let call = ToolCall::McpCall {
        server_id: id,
        tool_name: body.tool_name,
        arguments: body.arguments,
    };
    let output = state
        .engine
        .execute_tool_direct(&call, &ApprovalPolicy::PersistAndPause)
        .await?;
    Ok(Json(DirectToolResponse {
        status: "completed",
        output,
    }))
}

// =============================================================================
// Lightweight Bilingual Voice Endpoints (TTS + STT)
// =============================================================================

async fn voice_status(State(state): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(state.voice.status()).unwrap_or_default())
}

#[derive(Deserialize)]
struct TtsHttpBody {
    text: String,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default = "default_tts_rate")]
    rate: String,
    #[serde(default = "default_tts_pitch")]
    pitch: String,
    #[serde(default)]
    return_base64: bool,
}

fn default_tts_rate() -> String {
    "+0%".to_string()
}

fn default_tts_pitch() -> String {
    "+0Hz".to_string()
}

async fn voice_tts(
    State(state): State<AppState>,
    Json(body): Json<TtsHttpBody>,
) -> ApiResult<Response> {
    let res = state
        .voice
        .synthesize(&TtsRequest {
            text: body.text,
            voice: body.voice,
            rate: body.rate,
            pitch: body.pitch,
        })
        .await?;

    if body.return_base64 {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&res.audio_bytes);
        return Ok(Json(json!({
            "provider": res.provider,
            "voice": res.voice,
            "content_type": res.content_type,
            "fallback_used": res.fallback_used,
            "bytes": res.audio_bytes.len(),
            "audio_base64": b64,
        }))
        .into_response());
    }

    let mut headers = HeaderMap::new();
    if let Ok(ct) = HeaderValue::from_str(&res.content_type) {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(pv) = HeaderValue::from_str(&res.provider.to_string()) {
        headers.insert(HeaderName::from_static("x-pezo-voice-provider"), pv);
    }
    if let Ok(vn) = HeaderValue::from_str(&res.voice) {
        headers.insert(HeaderName::from_static("x-pezo-voice-name"), vn);
    }
    headers.insert(
        HeaderName::from_static("x-pezo-fallback-used"),
        HeaderValue::from_static(if res.fallback_used { "true" } else { "false" }),
    );

    Ok((StatusCode::OK, headers, res.audio_bytes).into_response())
}

#[derive(Deserialize)]
struct SttJsonBody {
    audio_base64: String,
    #[serde(default = "default_audio_mime")]
    mime_type: String,
    #[serde(default = "default_audio_filename")]
    filename: String,
    #[serde(default)]
    language_hint: Option<String>,
}

fn default_audio_mime() -> String {
    "audio/wav".to_string()
}

fn default_audio_filename() -> String {
    "recording.wav".to_string()
}

async fn voice_stt(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: axum::extract::Request,
) -> ApiResult<Json<Value>> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    let stt_req = if ct.starts_with("multipart/form-data") {
        let mut multipart =
            <Multipart as axum::extract::FromRequest<AppState>>::from_request(request, &state)
                .await
                .map_err(|e| {
                    ApiError(PezoError::Voice(format!("invalid multipart request: {e}")))
                })?;

        let mut audio_bytes: Option<Vec<u8>> = None;
        let mut mime_type = "audio/webm".to_string();
        let mut filename = "recording.webm".to_string();
        let mut language_hint: Option<String> = None;

        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError(PezoError::Voice(format!("multipart read error: {e}"))))?
        {
            let name = field.name().unwrap_or("").to_string();
            if name == "audio" || name == "file" {
                if let Some(f) = field.file_name() {
                    filename = f.to_string();
                }
                if let Some(m) = field.content_type() {
                    mime_type = m.to_string();
                }
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError(PezoError::Voice(format!("audio bytes read error: {e}"))))?;
                audio_bytes = Some(data.to_vec());
            } else if name == "language_hint" || name == "language" {
                if let Ok(text) = field.text().await {
                    if !text.trim().is_empty() {
                        language_hint = Some(text);
                    }
                }
            }
        }

        let bytes = audio_bytes.ok_or_else(|| {
            ApiError(PezoError::Config(
                "multipart STT upload requires an 'audio' or 'file' field".into(),
            ))
        })?;
        SttRequest {
            audio_bytes: bytes,
            mime_type,
            filename,
            language_hint,
        }
    } else {
        let Json(body) =
            <Json<SttJsonBody> as axum::extract::FromRequest<AppState>>::from_request(
                request, &state,
            )
            .await
            .map_err(|e| ApiError(PezoError::Config(format!("invalid JSON STT body: {e}"))))?;
        let audio_bytes = base64::engine::general_purpose::STANDARD
            .decode(body.audio_base64.trim())
            .map_err(|e| ApiError(PezoError::Config(format!("invalid audio_base64: {e}"))))?;
        SttRequest {
            audio_bytes,
            mime_type: body.mime_type,
            filename: body.filename,
            language_hint: body.language_hint,
        }
    };

    let result = state.voice.transcribe(&stt_req).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

// =============================================================================
// Obscura / HTML-to-Markdown Web Fetcher & Telegram Bot Endpoints
// =============================================================================

async fn web_status(State(state): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(state.web.status()).unwrap_or_default())
}

async fn web_fetch(
    State(state): State<AppState>,
    Json(body): Json<WebFetchRequest>,
) -> ApiResult<Json<Value>> {
    let result = state.web.fetch(&body).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

async fn telegram_status(State(state): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(state.telegram.status()).unwrap_or_default())
}

#[derive(Deserialize)]
struct TelegramNotifyBody {
    message: String,
}

async fn telegram_notify(
    State(state): State<AppState>,
    Json(body): Json<TelegramNotifyBody>,
) -> ApiResult<Json<Value>> {
    let res = state.telegram.send_message(&body.message, None).await?;
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
struct TelegramPollBody {
    offset: Option<i64>,
    #[serde(default)]
    timeout_secs: u64,
}

async fn telegram_poll(
    State(state): State<AppState>,
    body: Option<Json<TelegramPollBody>>,
) -> ApiResult<Json<Value>> {
    let p = body.map(|b| b.0).unwrap_or_default();
    let res = state
        .telegram
        .poll_updates(&state.engine, p.offset, p.timeout_secs)
        .await?;
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

// =============================================================================
// v0.3 Secure API Keys Vault & Portable State/Brain Sync Endpoints
// =============================================================================

async fn get_keys_status(State(state): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(state.secrets.status()).unwrap_or_default())
}

#[derive(Deserialize)]
struct UpdateKeysBody {
    keys: HashMap<String, String>,
}

async fn update_keys_vault(
    State(state): State<AppState>,
    Json(body): Json<UpdateKeysBody>,
) -> ApiResult<Json<Value>> {
    let status = state.secrets.update_keys(&body.keys)?;
    Ok(Json(json!({
        "saved": true,
        "status": status,
    })))
}

async fn sync_status(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let _ = state.engine.brain().checkpoint_wal();
    let portable = state.engine.state_store().load()?;
    let (brain_bytes, brain_sha256) = if state.db_path.is_file() {
        let bytes = std::fs::read(&state.db_path)?;
        (bytes.len(), Some(sha256_hex(&bytes)))
    } else {
        (0, None)
    };
    let stats = state.engine.brain().stats()?;

    Ok(Json(json!({
        "brain_path": state.db_path,
        "brain_bytes": brain_bytes,
        "brain_sha256": brain_sha256,
        "brain_stats": stats,
        "state": portable,
    })))
}

async fn export_sync_bundle(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    state.engine.brain().checkpoint_wal()?;
    let portable = state.engine.state_store().load()?;
    let db_bytes = if state.db_path.is_file() {
        std::fs::read(&state.db_path)?
    } else {
        Vec::new()
    };
    let sha = sha256_hex(&db_bytes);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&db_bytes);

    Ok(Json(json!({
        "schema_version": 1,
        "brain_bytes": db_bytes.len(),
        "brain_sha256": sha,
        "brain_db_base64": b64,
        "state": portable,
    })))
}

#[derive(Deserialize)]
struct ImportSyncBundleBody {
    state: Option<PortableState>,
    brain_db_base64: Option<String>,
    expected_sha256: Option<String>,
}

async fn import_sync_bundle(
    State(state): State<AppState>,
    Json(body): Json<ImportSyncBundleBody>,
) -> ApiResult<Json<Value>> {
    let mut restored_state = false;
    let mut restored_brain_bytes = 0usize;

    if let Some(ref portable) = body.state {
        state.engine.state_store().save(portable)?;
        restored_state = true;
    }

    if let Some(ref b64) = body.brain_db_base64 {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| ApiError(PezoError::Config(format!("invalid brain_db_base64: {e}"))))?;
        if let Some(ref expected) = body.expected_sha256 {
            let actual = sha256_hex(&bytes);
            if actual != expected.to_lowercase() {
                return Err(ApiError(PezoError::Config(format!(
                    "brain_sha256 mismatch: expected {expected}, got {actual}"
                ))));
            }
        }
        // Save verified backup snapshot alongside pezo_brain.db without corrupting an open WAL.
        let snapshot_path = state.db_path.with_extension("db.synced");
        std::fs::write(&snapshot_path, &bytes)?;
        restored_brain_bytes = bytes.len();
    }

    Ok(Json(json!({
        "restored_state": restored_state,
        "synced_brain_bytes": restored_brain_bytes,
    })))
}

#[derive(Deserialize)]
struct ChatRequestBody {
    #[serde(default)]
    message: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    attachments: Vec<ChatAttachment>,
}

async fn chat_message(
    State(state): State<AppState>,
    Json(body): Json<ChatRequestBody>,
) -> ApiResult<Json<Value>> {
    let provider = body
        .provider
        .as_deref()
        .filter(|p| !p.eq_ignore_ascii_case("auto"))
        .and_then(ProviderKind::from_str_opt);
    let thinking_raw = body.thinking.as_deref().unwrap_or("off").trim().to_lowercase();
    let thinking_auto = thinking_raw == "auto";
    let thinking = if thinking_auto {
        ThinkingEffort::Medium
    } else {
        ThinkingEffort::from_str_lossy(&thinking_raw)
    };

    let reply = state
        .engine
        .chat_with_options(
            &body.message,
            &LlmOverride {
                provider,
                model: body.model.filter(|m| !m.trim().is_empty() && !m.eq_ignore_ascii_case("auto")),
                thinking,
            },
            &ChatOptions {
                session_id: body.session_id,
                mode: body.mode.unwrap_or_else(|| "chat".into()),
                thinking_auto,
                attachments: body.attachments,
            },
        )
        .await?;
    Ok(Json(serde_json::to_value(reply).unwrap_or_default()))
}

async fn list_models(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "presets": curated_model_presets(),
        "providers": state.engine.llm().provider_statuses(),
        "thinking_levels": ["auto", "off", "low", "medium", "high"],
    }))
}

async fn pulse_live_models(State(state): State<AppState>) -> Json<Value> {
    let report = state.engine.llm().pulse_models().await;
    Json(serde_json::to_value(report).unwrap_or_default())
}

#[derive(Deserialize, Default)]
struct SessionsQuery {
    #[serde(default)]
    archived: bool,
    q: Option<String>,
    #[serde(default = "default_sessions_limit")]
    limit: usize,
}

fn default_sessions_limit() -> usize {
    50
}

async fn list_chat_sessions(
    State(state): State<AppState>,
    Query(q): Query<SessionsQuery>,
) -> ApiResult<Json<Value>> {
    let sessions = state
        .engine
        .brain()
        .list_sessions(q.archived, q.q.as_deref(), q.limit.clamp(1, 200))?;
    Ok(Json(json!({ "sessions": sessions })))
}

#[derive(Deserialize)]
struct CreateSessionBody {
    #[serde(default)]
    title: String,
    #[serde(default = "default_mode")]
    mode: String,
}

fn default_mode() -> String {
    "chat".into()
}

async fn create_chat_session(
    State(state): State<AppState>,
    Json(body): Json<CreateSessionBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let session = state.engine.brain().create_session(&body.title, &body.mode)?;
    Ok((StatusCode::CREATED, Json(serde_json::to_value(session).unwrap_or_default())))
}

#[derive(Deserialize)]
struct UpdateSessionBody {
    title: Option<String>,
    mode: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
}

async fn update_chat_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSessionBody>,
) -> ApiResult<Json<Value>> {
    let session = state.engine.brain().update_session(
        &id,
        body.title.as_deref(),
        body.mode.as_deref(),
        body.pinned,
        body.archived,
    )?;
    Ok(Json(serde_json::to_value(session).unwrap_or_default()))
}

async fn delete_chat_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = state.engine.brain().delete_session(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn get_session_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let messages = state.engine.brain().list_chat_messages(&id, 200)?;
    Ok(Json(json!({ "session_id": id, "messages": messages })))
}

async fn get_memory_graph(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let graph = state.engine.brain().export_neural_graph(60)?;
    Ok(Json(serde_json::to_value(graph).unwrap_or_default()))
}

#[derive(Deserialize)]
struct UpdateNodeBody {
    title: Option<String>,
    content: Option<String>,
    importance: Option<f64>,
}

async fn update_memory_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateNodeBody>,
) -> ApiResult<Json<Value>> {
    let node = state.engine.brain().update_node(
        &id,
        body.title.as_deref(),
        body.content.as_deref(),
        body.importance,
    )?;
    Ok(Json(serde_json::to_value(node).unwrap_or_default()))
}

async fn delete_memory_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = state.engine.brain().delete_node(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn list_learning_rules(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let rules = state.engine.brain().list_learning_rules(false)?;
    Ok(Json(json!({ "rules": rules })))
}

#[derive(Deserialize)]
struct CreateRuleBody {
    title: String,
    rule_text: String,
    #[serde(default = "default_rule_source")]
    source: String,
    #[serde(default = "default_confidence")]
    confidence: f64,
}

fn default_rule_source() -> String {
    "manual".into()
}
fn default_confidence() -> f64 {
    0.95
}

async fn create_learning_rule(
    State(state): State<AppState>,
    Json(body): Json<CreateRuleBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let rule = state.engine.brain().add_learning_rule(
        &body.title,
        &body.rule_text,
        &body.source,
        body.confidence,
    )?;
    Ok((StatusCode::CREATED, Json(serde_json::to_value(rule).unwrap_or_default())))
}

#[derive(Deserialize)]
struct ToggleEnabledBody {
    enabled: bool,
}

async fn toggle_learning_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleEnabledBody>,
) -> ApiResult<Json<Value>> {
    let ok = state.engine.brain().set_learning_rule_enabled(&id, body.enabled)?;
    Ok(Json(json!({ "updated": ok, "enabled": body.enabled })))
}

async fn delete_learning_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = state.engine.brain().delete_learning_rule(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn list_skills(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let skills = state.engine.brain().list_skills()?;
    Ok(Json(json!({ "skills": skills })))
}

#[derive(Deserialize)]
struct UpsertSkillBody {
    id: Option<String>,
    name: String,
    #[serde(default)]
    description: String,
    instructions: String,
    #[serde(default = "default_skill_cat")]
    category: String,
    #[serde(default = "default_skill_enabled")]
    enabled: bool,
}

fn default_skill_cat() -> String {
    "custom".into()
}
fn default_skill_enabled() -> bool {
    true
}

async fn upsert_skill(
    State(state): State<AppState>,
    Json(body): Json<UpsertSkillBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let skill = state.engine.brain().upsert_skill(
        body.id.as_deref(),
        &body.name,
        &body.description,
        &body.instructions,
        &body.category,
        body.enabled,
    )?;
    Ok((StatusCode::CREATED, Json(serde_json::to_value(skill).unwrap_or_default())))
}

async fn toggle_skill(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleEnabledBody>,
) -> ApiResult<Json<Value>> {
    let ok = state.engine.brain().set_skill_enabled(&id, body.enabled)?;
    Ok(Json(json!({ "updated": ok, "enabled": body.enabled })))
}

async fn delete_skill(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = state.engine.brain().delete_skill(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

#[derive(Deserialize)]
struct TestKeyBody {
    provider: String,
    #[serde(default)]
    api_key: Option<String>,
}

async fn test_key_connection(
    State(state): State<AppState>,
    Json(body): Json<TestKeyBody>,
) -> Json<Value> {
    let p = body.provider.trim().to_lowercase();
    let res = if p == "telegram" {
        state
            .telegram
            .test_connection(body.api_key.as_deref())
            .await
    } else if let Some(kind) = ProviderKind::from_str_opt(&p) {
        state
            .engine
            .llm()
            .test_provider(kind, body.api_key.as_deref())
            .await
    } else {
        crate::llm::ProviderTestResult {
            ok: false,
            provider: p,
            latency_ms: 0,
            message: "Unknown provider (expected openrouter, openai, anthropic, gemini, nvidia_nim, groq, xai, custom, or telegram)".into(),
        }
    };
    Json(serde_json::to_value(res).unwrap_or_default())
}

async fn get_loop_status(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let status = state.engine.loop_status().await?;
    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::Brain;
    use crate::config::PezoConfig;
    use crate::llm::{
        is_chat_capable_model, LlmClient, LlmRequest, LlmResponse, ProviderKind, ProviderStatus,
        ProviderTestResult,
    };
    use crate::mcp_catalog::McpCatalog;
    use crate::safety::SafetyGate;
    use crate::state::StateStore;
    use crate::tools::ToolExecutor;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use tempfile::tempdir;
    use tower::ServiceExt;

    struct DummyLlm;

    #[async_trait]
    impl LlmClient for DummyLlm {
        async fn complete(&self, request: LlmRequest) -> crate::error::Result<LlmResponse> {
            let model = request
                .model_override
                .unwrap_or_else(|| "mock-model".to_string());
            let thinking = if request.thinking != ThinkingEffort::Off {
                Some(format!("Reasoning at {:?} effort", request.thinking))
            } else {
                None
            };
            Ok(LlmResponse {
                content: format!("Reply via {model}"),
                thinking,
                provider: request.provider_override.unwrap_or(ProviderKind::Mock),
                model,
                fallback_used: false,
            })
        }

        fn provider_statuses(&self) -> Vec<ProviderStatus> {
            vec![]
        }

        async fn test_provider(
            &self,
            provider: ProviderKind,
            _key_override: Option<&str>,
        ) -> ProviderTestResult {
            ProviderTestResult {
                ok: true,
                provider: provider.to_string(),
                latency_ms: 5,
                message: "Connected (5ms)".into(),
            }
        }
    }

    #[tokio::test]
    async fn e2e_keys_model_thinking_chat_mcp_and_safety_gate_work() {
        let dir = tempdir().unwrap();
        let cfg = PezoConfig::for_paths(
            dir.path().join("pezo_brain.db"),
            dir.path().join("state.json"),
            dir.path().to_path_buf(),
        );
        let catalog = McpCatalog::open(&cfg.db_path, cfg.mcp.registry_url.clone()).unwrap();
        let mcp = Arc::new(McpSandboxManager::new(catalog, &cfg.mcp));
        let voice = Arc::new(VoiceEngine::from_config(&cfg).unwrap());
        let web = Arc::new(WebFetcher::from_config(&cfg.web).unwrap());
        let telegram = Arc::new(TelegramBot::from_config(&cfg.telegram).unwrap());
        let secrets = Arc::new(SecretVault::new(dir.path().join(".env")));
        let engine = Arc::new(
            AgentEngine::new(
                Brain::open(&cfg.db_path).unwrap(),
                StateStore::new(&cfg.state_path),
                Arc::new(DummyLlm),
                ToolExecutor::new(dir.path().to_path_buf()),
                SafetyGate::default(),
            )
            .with_mcp(mcp.clone())
            .with_web(web.clone())
            .with_telegram(telegram.clone()),
        );
        let app = build_router_with_state(AppState {
            engine,
            mcp,
            voice,
            web,
            telegram,
            secrets,
            db_path: cfg.db_path.clone(),
            mcp_sync_limit: 100,
        });

        // 0. Strict chat-capable model filter excludes non-chat NVIDIA/Groq models
        assert!(!is_chat_capable_model("nvidia/llama-3.1-nemotron-safety-guard-8b-v3"));
        assert!(!is_chat_capable_model("fastino/gliner2-pii"));
        assert!(!is_chat_capable_model("bigcode/starcoder2-15b"));
        assert!(!is_chat_capable_model("canopylabs/orpheus-arabic-saudi"));
        assert!(is_chat_capable_model("qwen/qwen4-35b-a3b"));
        assert!(is_chat_capable_model("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning"));
        assert!(is_chat_capable_model("openai/gpt-oss-120b"));

        // 1. Health & Models endpoints
        let res = app
            .clone()
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(Request::builder().uri("/models").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 2. Save key + test provider connection
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/config/keys")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"keys":{"TELEGRAM_CHAT_ID":"424242"}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        std::env::remove_var("TELEGRAM_CHAT_ID");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/config/keys/test")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"provider":"nvidia_nim"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 3. Multi-turn chat stays in ONE single session (never creates 1 session per message!)
        let shared_sid = "chat-thread-001";
        for msg in ["مرحباً يا بيزو", "دايما رد عليا باختصار بالمصري", "كمل الشرح"] {
            let body = serde_json::json!({
                "message": msg,
                "session_id": shared_sid,
                "provider": "nvidia_nim",
                "model": "qwen/qwen4-35b-a3b",
                "thinking": "high"
            })
            .to_string();
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/chat")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64).await.unwrap();
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["session_id"], shared_sid);
        }

        let sess_res = app
            .clone()
            .oneshot(Request::builder().uri("/sessions").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let sess_bytes = axum::body::to_bytes(sess_res.into_body(), 1024 * 64).await.unwrap();
        let sess_json: Value = serde_json::from_slice(&sess_bytes).unwrap();
        assert_eq!(sess_json["sessions"].as_array().unwrap().len(), 1);

        let msgs_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/sessions/chat-thread-001/messages")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let msgs_bytes = axum::body::to_bytes(msgs_res.into_body(), 1024 * 64).await.unwrap();
        let msgs_json: Value = serde_json::from_slice(&msgs_bytes).unwrap();
        assert_eq!(msgs_json["messages"].as_array().unwrap().len(), 6);

        // 4. Famous MCPs appear FIRST in default catalog listing (never Amadeus Flights Auto!)
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp/catalog?limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mcp_bytes = axum::body::to_bytes(res.into_body(), 1024 * 128).await.unwrap();
        let mcp_json: Value = serde_json::from_slice(&mcp_bytes).unwrap();
        let first_id = mcp_json["items"][0]["id"].as_str().unwrap();
        assert_eq!(first_id, "github");
        let second_id = mcp_json["items"][1]["id"].as_str().unwrap();
        assert_eq!(second_id, "canva");

        // 5. Toggling a famous MCP ON works cleanly (via sandbox or MobileBridge)
        let toggle_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp/canva/toggle")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(toggle_res.status(), StatusCode::OK);

        // 6. 10-Step Continuous Loop executes, writes deliverable file, learns, and proposes next task
        let task_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/tasks")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"goal":"Summarize workspace architecture"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(task_res.status(), StatusCode::OK);
        let task_bytes = axum::body::to_bytes(task_res.into_body(), 1024 * 64).await.unwrap();
        let task_json: Value = serde_json::from_slice(&task_bytes).unwrap();
        assert_eq!(task_json["stages"].as_array().unwrap().len(), 10);
        let deliv = task_json["deliverable_path"].as_str().unwrap();
        assert!(dir.path().join(deliv).exists());

        let loop_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/loop/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(loop_res.status(), StatusCode::OK);

        // 7. Destructive tool call returns 202 Accepted with approval_id
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/tools/execute")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"tool":"delete_file","path":"secret.txt"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
    }
}
