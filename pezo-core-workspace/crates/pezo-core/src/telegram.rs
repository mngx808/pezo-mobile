use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::agent::{AgentEngine, TaskRunResult};
use crate::brain::{ApprovalRecord, TaskRecord};
use crate::config::TelegramConfig;
use crate::error::{PezoError, Result};
use crate::safety::ApprovalPolicy;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InlineButton {
    pub text: String,
    pub callback_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramStatus {
    pub configured: bool,
    pub chat_id_configured: bool,
    pub api_base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramSendResult {
    pub message_id: i64,
    pub chat_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramPollSummary {
    pub updates_processed: usize,
    pub next_offset: Option<i64>,
    pub actions: Vec<String>,
}

/// Lightweight Telegram Bot client for task status reports, Safety Gate approvals,
/// and interactive Next-Task proposals (configured exclusively via `.env`).
#[derive(Clone)]
pub struct TelegramBot {
    http: reqwest::Client,
    bot_token: Option<String>,
    chat_id: Option<String>,
    api_base_url: String,
}

impl TelegramBot {
    pub fn from_config(cfg: &TelegramConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 65)))
            .user_agent(concat!("pezo-core/", env!("CARGO_PKG_VERSION")))
            .build()?;

        Ok(Self {
            http,
            bot_token: cfg.bot_token.clone(),
            chat_id: cfg.chat_id.clone(),
            api_base_url: cfg.api_base_url.clone(),
        })
    }

    fn resolve_bot_token(&self) -> Option<String> {
        self.bot_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("TELEGRAM_BOT_TOKEN")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
    }

    fn resolve_chat_id(&self) -> Option<String> {
        self.chat_id
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("TELEGRAM_CHAT_ID")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
    }

    pub fn is_configured(&self) -> bool {
        self.resolve_bot_token().is_some() && self.resolve_chat_id().is_some()
    }

    pub fn status(&self) -> TelegramStatus {
        TelegramStatus {
            configured: self.is_configured(),
            chat_id_configured: self.resolve_chat_id().is_some(),
            api_base_url: self.api_base_url.clone(),
        }
    }

    fn endpoint(&self, method: &str) -> Result<String> {
        let token = self.resolve_bot_token().ok_or_else(|| {
            PezoError::Config("TELEGRAM_BOT_TOKEN is not configured in .env".into())
        })?;
        Ok(format!(
            "{}/bot{token}/{method}",
            self.api_base_url.trim_end_matches('/')
        ))
    }

    fn target_chat_id(&self) -> Result<String> {
        self.resolve_chat_id().ok_or_else(|| {
            PezoError::Config("TELEGRAM_CHAT_ID is not configured in .env".into())
        })
    }

    /// Tests bot token validity via Telegram `getMe` (used by the Keys screen Test Connection button).
    pub async fn test_connection(
        &self,
        token_override: Option<&str>,
    ) -> crate::llm::ProviderTestResult {
        let start = std::time::Instant::now();
        let token = token_override
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .or_else(|| self.resolve_bot_token());

        let Some(tok) = token else {
            return crate::llm::ProviderTestResult {
                ok: false,
                provider: "telegram".into(),
                latency_ms: start.elapsed().as_millis() as u64,
                message: "Missing TELEGRAM_BOT_TOKEN".into(),
            };
        };

        let url = format!("{}/bot{tok}/getMe", self.api_base_url.trim_end_matches('/'));
        match self.http.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status();
                let latency_ms = start.elapsed().as_millis() as u64;
                if let Ok(body) = resp.json::<Value>().await {
                    if status.is_success() && body["ok"].as_bool() == Some(true) {
                        let uname = body["result"]["username"].as_str().unwrap_or("bot");
                        return crate::llm::ProviderTestResult {
                            ok: true,
                            provider: "telegram".into(),
                            latency_ms,
                            message: format!("Connected @{uname} ({latency_ms}ms)"),
                        };
                    }
                    let desc = body["description"].as_str().unwrap_or("Unauthorized");
                    return crate::llm::ProviderTestResult {
                        ok: false,
                        provider: "telegram".into(),
                        latency_ms,
                        message: format!("HTTP {status}: {desc}"),
                    };
                }
                crate::llm::ProviderTestResult {
                    ok: false,
                    provider: "telegram".into(),
                    latency_ms,
                    message: format!("HTTP {status}"),
                }
            }
            Err(err) => crate::llm::ProviderTestResult {
                ok: false,
                provider: "telegram".into(),
                latency_ms: start.elapsed().as_millis() as u64,
                message: format!("Network error: {err}"),
            },
        }
    }

    /// Sends a message with optional inline keyboard buttons to the configured Telegram chat.
    pub async fn send_message(
        &self,
        text: &str,
        buttons: Option<Vec<Vec<InlineButton>>>,
    ) -> Result<TelegramSendResult> {
        let url = self.endpoint("sendMessage")?;
        let chat_id = self.target_chat_id()?.to_string();

        let mut payload = json!({
            "chat_id": chat_id,
            "text": truncate_telegram(text, 3900),
            "disable_web_page_preview": true,
        });

        if let Some(rows) = buttons {
            payload["reply_markup"] = json!({ "inline_keyboard": rows });
        }

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| PezoError::Tool(format!("Telegram sendMessage failed: {e}")))?;

        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| PezoError::Tool(format!("invalid Telegram response JSON: {e}")))?;

        if !status.is_success() || body["ok"].as_bool() != Some(true) {
            let desc = body["description"]
                .as_str()
                .unwrap_or("unknown Telegram API error");
            return Err(PezoError::Tool(format!(
                "Telegram API error [{status}]: {desc}"
            )));
        }

        let message_id = body["result"]["message_id"].as_i64().unwrap_or(0);
        Ok(TelegramSendResult {
            message_id,
            chat_id,
        })
    }

    /// Sends a concise task completion/status report with an interactive Next-Task Proposal button.
    pub async fn notify_task_result(&self, result: &TaskRunResult) -> Result<TelegramSendResult> {
        let text = format_task_report(&result.task, result.steps_executed);
        let buttons = result
            .task
            .next_task_proposal
            .as_deref()
            .filter(|p| !p.trim().is_empty() && result.task.status == "completed")
            .map(|_| {
                vec![vec![
                    InlineButton {
                        text: "✅ Approve Next Task".to_string(),
                        callback_data: format!("next_ok:{}", result.task.id),
                    },
                    InlineButton {
                        text: "⏭️ Skip".to_string(),
                        callback_data: format!("next_skip:{}", result.task.id),
                    },
                ]]
            });
        self.send_message(&text, buttons).await
    }

    /// Sends a Safety Gate approval prompt with inline Approve/Reject buttons.
    pub async fn notify_approval_required(
        &self,
        approval: &ApprovalRecord,
    ) -> Result<TelegramSendResult> {
        let text = format!(
            "🛡️ Pezo Safety Gate — Approval Required\n\nTool: {}\nRisk: {}\nReason: {}\nArgs: {}\nID: {}",
            approval.tool_name,
            approval.risk_level,
            approval.reason,
            truncate_telegram(&approval.args_json, 500),
            approval.id
        );
        let buttons = vec![vec![
            InlineButton {
                text: "✅ Approve & Resume".to_string(),
                callback_data: format!("app_ok:{}", approval.id),
            },
            InlineButton {
                text: "❌ Reject".to_string(),
                callback_data: format!("app_no:{}", approval.id),
            },
        ]];
        self.send_message(&text, Some(buttons)).await
    }

    async fn answer_callback_query(&self, callback_id: &str, text: &str) {
        if let Ok(url) = self.endpoint("answerCallbackQuery") {
            let _ = self
                .http
                .post(&url)
                .json(&json!({
                    "callback_query_id": callback_id,
                    "text": truncate_telegram(text, 180),
                }))
                .send()
                .await;
        }
    }

    /// Polls Telegram `getUpdates` once, enforcing strict `TELEGRAM_CHAT_ID` authorization,
    /// and executes approval decisions, next-task proposals, or `/status` & `/run` commands.
    pub async fn poll_updates(
        &self,
        engine: &AgentEngine,
        offset: Option<i64>,
        long_poll_secs: u64,
    ) -> Result<TelegramPollSummary> {
        let allowed_chat = self.target_chat_id()?.to_string();
        let url = self.endpoint("getUpdates")?;

        let mut payload = json!({
            "timeout": long_poll_secs.min(30),
            "allowed_updates": ["message", "callback_query"]
        });
        if let Some(off) = offset {
            payload["offset"] = json!(off);
        }

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| PezoError::Tool(format!("Telegram getUpdates failed: {e}")))?;

        let body: Value = resp
            .json()
            .await
            .map_err(|e| PezoError::Tool(format!("invalid Telegram getUpdates JSON: {e}")))?;

        if body["ok"].as_bool() != Some(true) {
            let desc = body["description"].as_str().unwrap_or("getUpdates failed");
            return Err(PezoError::Tool(format!("Telegram error: {desc}")));
        }

        let updates = body["result"].as_array().cloned().unwrap_or_default();
        let mut next_offset = offset;
        let mut actions = Vec::new();

        for upd in &updates {
            if let Some(uid) = upd["update_id"].as_i64() {
                next_offset = Some(uid + 1);
            }

            // 1. Handle inline button callbacks (approvals + next-task proposals)
            if let Some(cb) = upd.get("callback_query") {
                let chat_id = extract_chat_id(&cb["message"]["chat"]["id"]);
                if chat_id.as_deref() != Some(allowed_chat.as_str()) {
                    warn!(?chat_id, "Ignored Telegram callback from unauthorized chat");
                    continue;
                }
                let cb_id = cb["id"].as_str().unwrap_or("");
                let data = cb["data"].as_str().unwrap_or("");

                if let Some(app_id) = data.strip_prefix("app_ok:") {
                    match engine.brain().resolve_approval(app_id, true) {
                        Ok(rec) => {
                            self.answer_callback_query(cb_id, "Approved! Resuming task...")
                                .await;
                            if let Some(ref tid) = rec.task_id {
                                match engine
                                    .resume_task(tid, &ApprovalPolicy::PersistAndPause)
                                    .await
                                {
                                    Ok(res) => {
                                        let _ = self.notify_task_result(&res).await;
                                        actions.push(format!("approved_and_resumed:{tid}"));
                                    }
                                    Err(err) => {
                                        let _ = self
                                            .send_message(
                                                &format!("⚠️ Approved, but resume failed: {err}"),
                                                None,
                                            )
                                            .await;
                                        actions.push(format!("approved_resume_failed:{tid}"));
                                    }
                                }
                            } else {
                                actions.push(format!("approved:{app_id}"));
                            }
                        }
                        Err(err) => {
                            self.answer_callback_query(cb_id, &format!("Error: {err}"))
                                .await;
                        }
                    }
                } else if let Some(app_id) = data.strip_prefix("app_no:") {
                    match engine.brain().resolve_approval(app_id, false) {
                        Ok(_) => {
                            self.answer_callback_query(cb_id, "Action rejected.").await;
                            let _ = self
                                .send_message(&format!("❌ Rejected approval {app_id}."), None)
                                .await;
                            actions.push(format!("rejected:{app_id}"));
                        }
                        Err(err) => {
                            self.answer_callback_query(cb_id, &format!("Error: {err}"))
                                .await;
                        }
                    }
                } else if let Some(task_id) = data.strip_prefix("next_ok:") {
                    if let Ok(Some(task)) = engine.brain().get_task(task_id) {
                        if let Some(proposal) = task.next_task_proposal {
                            self.answer_callback_query(cb_id, "Starting next task...")
                                .await;
                            match engine
                                .run_goal(&proposal, &ApprovalPolicy::PersistAndPause)
                                .await
                            {
                                Ok(res) => {
                                    let _ = self.notify_task_result(&res).await;
                                    actions.push(format!("started_next_task:{}", res.task.id));
                                }
                                Err(err) => {
                                    let _ = self
                                        .send_message(
                                            &format!("⚠️ Next task failed: {err}"),
                                            None,
                                        )
                                        .await;
                                    actions.push(format!("next_task_failed:{task_id}"));
                                }
                            }
                        }
                    }
                } else if let Some(task_id) = data.strip_prefix("next_skip:") {
                    self.answer_callback_query(cb_id, "Next task skipped.")
                        .await;
                    actions.push(format!("skipped_next_task:{task_id}"));
                }
                continue;
            }

            // 2. Handle direct text commands from the authorized user
            if let Some(msg) = upd.get("message") {
                let chat_id = extract_chat_id(&msg["chat"]["id"]);
                if chat_id.as_deref() != Some(allowed_chat.as_str()) {
                    warn!(?chat_id, "Ignored Telegram message from unauthorized chat");
                    continue;
                }
                let text = msg["text"].as_str().unwrap_or("").trim();
                if text == "/status" {
                    let stats = engine.brain().stats()?;
                    let report = format!(
                        "🤖 Pezo v{} Status\nNodes: {} | Synapses: {}\nTasks: {} | Checkpoints: {}\nPending Approvals: {}",
                        env!("CARGO_PKG_VERSION"),
                        stats.nodes,
                        stats.synapses,
                        stats.tasks,
                        stats.checkpoints,
                        stats.pending_approvals
                    );
                    let _ = self.send_message(&report, None).await;
                    actions.push("cmd:status".to_string());
                } else if text == "/approvals" {
                    let pending = engine.brain().list_pending_approvals()?;
                    if pending.is_empty() {
                        let _ = self
                            .send_message("✅ No pending Safety Gate approvals.", None)
                            .await;
                    } else {
                        for app in pending.iter().take(5) {
                            let _ = self.notify_approval_required(app).await;
                        }
                    }
                    actions.push("cmd:approvals".to_string());
                } else if let Some(goal) = text.strip_prefix("/run ") {
                    let trimmed = goal.trim();
                    if !trimmed.is_empty() {
                        info!(goal = trimmed, "Launching task from Telegram /run command");
                        match engine
                            .run_goal(trimmed, &ApprovalPolicy::PersistAndPause)
                            .await
                        {
                            Ok(res) => {
                                let _ = self.notify_task_result(&res).await;
                                actions.push(format!("cmd:run:{}", res.task.id));
                            }
                            Err(err) => {
                                let _ = self
                                    .send_message(&format!("⚠️ Task failed: {err}"), None)
                                    .await;
                                actions.push("cmd:run_failed".to_string());
                            }
                        }
                    }
                }
            }
        }

        Ok(TelegramPollSummary {
            updates_processed: updates.len(),
            next_offset,
            actions,
        })
    }
}

pub fn format_task_report(task: &TaskRecord, steps_executed: usize) -> String {
    let icon = match task.status.as_str() {
        "completed" => "✅",
        "awaiting_approval" => "🛡️",
        "failed" => "❌",
        _ => "🤖",
    };

    let mut lines = vec![
        format!("{icon} Pezo Task Report ({})", task.status),
        format!("Goal: {}", task.goal),
        format!("Steps executed: {steps_executed}"),
    ];
    if let Some(ref summary) = task.result_summary {
        lines.push(format!("Summary: {summary}"));
    }
    if let Some(ref proposal) = task.next_task_proposal {
        if !proposal.trim().is_empty() {
            lines.push(format!("\n💡 Next Task Proposal:\n{proposal}"));
        }
    }
    lines.join("\n")
}

fn extract_chat_id(val: &Value) -> Option<String> {
    if let Some(n) = val.as_i64() {
        Some(n.to_string())
    } else {
        val.as_str().map(str::to_string)
    }
}

fn truncate_telegram(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars).collect();
    format!("{prefix}...")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::Brain;
    use crate::llm::{LlmClient, LlmRequest, LlmResponse, ProviderKind, ProviderStatus};
    use crate::safety::SafetyGate;
    use crate::state::StateStore;
    use crate::tools::ToolExecutor;
    use async_trait::async_trait;
    use axum::{routing::post, Json, Router};
    use std::sync::{Arc, Mutex};
    use tempfile::tempdir;

    struct SimpleMockLlm;

    #[async_trait]
    impl LlmClient for SimpleMockLlm {
        async fn complete(&self, _request: LlmRequest) -> Result<LlmResponse> {
            Ok(LlmResponse {
                content: r#"{
                    "summary": "Delete temp file",
                    "steps": [{
                        "name": "Remove temp.txt",
                        "description": "Delete temp file",
                        "action": { "tool": "delete_file", "path": "temp.txt" }
                    }],
                    "next_task_proposal": "Check workspace status"
                }"#
                .into(),
                thinking: None,
                provider: ProviderKind::Mock,
                model: "mock".into(),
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
        ) -> crate::llm::ProviderTestResult {
            crate::llm::ProviderTestResult {
                ok: true,
                provider: provider.to_string(),
                latency_ms: 1,
                message: "ok".into(),
            }
        }
    }

    #[tokio::test]
    async fn sends_notifications_and_approves_paused_task_via_telegram_callback() {
        let dir = tempdir().unwrap();
        let temp_file = dir.path().join("temp.txt");
        std::fs::write(&temp_file, "to delete").unwrap();

        let brain = Brain::open(dir.path().join("pezo_brain.db")).unwrap();
        let engine = AgentEngine::new(
            brain.clone(),
            StateStore::new(dir.path().join("state.json")),
            Arc::new(SimpleMockLlm),
            ToolExecutor::new(dir.path().to_path_buf()),
            SafetyGate::default(),
        );

        // Pause task on destructive delete_file
        let paused = engine
            .run_goal("Remove temp.txt", &ApprovalPolicy::PersistAndPause)
            .await
            .unwrap();
        assert_eq!(paused.task.status, "awaiting_approval");
        let app_id = paused.pending_approval_id.clone().unwrap();
        let approval = brain.get_approval(&app_id).unwrap().unwrap();

        let sent_messages: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let sent_clone = sent_messages.clone();
        let app_id_for_mock = app_id.clone();

        let mock_tg = Router::new()
            .route(
                "/botTEST_TOKEN/sendMessage",
                post(move |Json(body): Json<Value>| {
                    let store = sent_clone.clone();
                    async move {
                        store.lock().unwrap().push(body);
                        Json(json!({ "ok": true, "result": { "message_id": 42 } }))
                    }
                }),
            )
            .route(
                "/botTEST_TOKEN/answerCallbackQuery",
                post(|| async { Json(json!({ "ok": true, "result": true })) }),
            )
            .route(
                "/botTEST_TOKEN/getUpdates",
                post(move || {
                    let aid = app_id_for_mock.clone();
                    async move {
                        Json(json!({
                            "ok": true,
                            "result": [
                                {
                                    "update_id": 100,
                                    "callback_query": {
                                        "id": "cb-unauth",
                                        "data": format!("app_no:{aid}"),
                                        "message": { "chat": { "id": 999999 } }
                                    }
                                },
                                {
                                    "update_id": 101,
                                    "callback_query": {
                                        "id": "cb-auth",
                                        "data": format!("app_ok:{aid}"),
                                        "message": { "chat": { "id": 12345 } }
                                    }
                                }
                            ]
                        }))
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock_tg).await.unwrap();
        });

        let tg = TelegramBot::from_config(&TelegramConfig {
            bot_token: Some("TEST_TOKEN".into()),
            chat_id: Some("12345".into()),
            api_base_url: format!("http://{addr}"),
            timeout_secs: 10,
        })
        .unwrap();

        // 1. Send approval prompt with inline buttons
        tg.notify_approval_required(&approval).await.unwrap();
        assert_eq!(sent_messages.lock().unwrap().len(), 1);

        // 2. Poll updates: unauthorized chat (999999) ignored, authorized chat (12345) approves & resumes!
        let summary = tg.poll_updates(&engine, None, 0).await.unwrap();
        assert_eq!(summary.next_offset, Some(102));
        assert!(summary
            .actions
            .iter()
            .any(|a| a.starts_with("approved_and_resumed:")));
        assert!(!temp_file.exists(), "temp.txt should be deleted after Telegram approval");

        // 3. Final task report sent with Next Task Proposal inline button
        let msgs = sent_messages.lock().unwrap();
        assert_eq!(msgs.len(), 2);
        let final_msg = &msgs[1];
        assert!(final_msg["text"]
            .as_str()
            .unwrap()
            .contains("Check workspace status"));
        assert!(final_msg["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
            .as_str()
            .unwrap()
            .starts_with("next_ok:"));
    }
}
