use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{PezoError, Result};

/// A knowledge node stored in `pezo_brain.db`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryNode {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub importance: f64,
    pub access_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewNode {
    pub kind: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_importance")]
    pub importance: f64,
}

fn default_importance() -> f64 {
    1.0
}

/// A weighted directional edge connecting two memory nodes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Synapse {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation: String,
    pub weight: f64,
    pub updated_at: String,
}

/// A node recalled via Spreading Activation with its computed score.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivatedNode {
    pub node: MemoryNode,
    pub activation: f64,
    pub matched_directly: bool,
    pub hops: usize,
}

/// Task record persisted in SQLite for checkpoint & resume across devices.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub goal: String,
    pub status: String,
    pub current_step: i64,
    pub plan_json: Option<String>,
    pub result_summary: Option<String>,
    pub next_task_proposal: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Per-step execution checkpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointRecord {
    pub id: String,
    pub task_id: String,
    pub step_index: i64,
    pub step_name: String,
    pub status: String,
    pub payload_json: String,
    pub output_json: Option<String>,
    pub error_message: Option<String>,
    pub retry_count: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct CheckpointInput {
    pub task_id: String,
    pub step_index: i64,
    pub step_name: String,
    pub status: String,
    pub payload_json: String,
    pub output_json: Option<String>,
    pub error_message: Option<String>,
    pub retry_count: u32,
}

/// Persisted human-in-the-loop approval record for the Safety Gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    pub task_id: Option<String>,
    pub step_index: Option<i64>,
    pub tool_name: String,
    pub args_json: String,
    pub risk_level: String,
    pub reason: String,
    pub status: String,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

/// Summary statistics for `pezo_brain.db`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainStats {
    pub nodes: i64,
    pub synapses: i64,
    pub tasks: i64,
    pub checkpoints: i64,
    pub pending_approvals: i64,
}

/// Thread-safe handle to `pezo_brain.db`.
#[derive(Clone)]
pub struct Brain {
    conn: Arc<Mutex<Connection>>,
}

impl Brain {
    /// Opens or initializes `pezo_brain.db` at the specified path.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        Self::init_connection(conn)
    }

    /// Opens an in-memory SQLite brain (useful for unit and integration tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(conn)
    }

    fn init_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS nodes (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                tags_json TEXT NOT NULL DEFAULT '[]',
                importance REAL NOT NULL DEFAULT 1.0,
                access_count INTEGER NOT NULL DEFAULT 0,
                embedding BLOB,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_nodes_kind ON nodes(kind);
            CREATE INDEX IF NOT EXISTS idx_nodes_updated ON nodes(updated_at DESC);

            CREATE TABLE IF NOT EXISTS synapses (
                id TEXT PRIMARY KEY,
                source_id TEXT NOT NULL,
                target_id TEXT NOT NULL,
                relation TEXT NOT NULL,
                weight REAL NOT NULL DEFAULT 0.5,
                updated_at TEXT NOT NULL,
                UNIQUE(source_id, target_id, relation),
                FOREIGN KEY(source_id) REFERENCES nodes(id) ON DELETE CASCADE,
                FOREIGN KEY(target_id) REFERENCES nodes(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_synapses_source ON synapses(source_id);
            CREATE INDEX IF NOT EXISTS idx_synapses_target ON synapses(target_id);

            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                goal TEXT NOT NULL,
                status TEXT NOT NULL,
                current_step INTEGER NOT NULL DEFAULT 0,
                plan_json TEXT,
                result_summary TEXT,
                next_task_proposal TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);

            CREATE TABLE IF NOT EXISTS checkpoints (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                step_index INTEGER NOT NULL,
                step_name TEXT NOT NULL,
                status TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                output_json TEXT,
                error_message TEXT,
                retry_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_checkpoints_task_step
                ON checkpoints(task_id, step_index, updated_at DESC);

            CREATE TABLE IF NOT EXISTS approvals (
                id TEXT PRIMARY KEY,
                task_id TEXT,
                step_index INTEGER,
                tool_name TEXT NOT NULL,
                args_json TEXT NOT NULL,
                risk_level TEXT NOT NULL,
                reason TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_approvals_status ON approvals(status);

            CREATE TABLE IF NOT EXISTS chat_sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                mode TEXT NOT NULL DEFAULT 'chat',
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_chat_sessions_updated ON chat_sessions(archived, pinned DESC, updated_at DESC);

            CREATE TABLE IF NOT EXISTS chat_messages (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                thinking TEXT,
                model_meta TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                tools_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                FOREIGN KEY(session_id) REFERENCES chat_sessions(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_chat_messages_session ON chat_messages(session_id, created_at ASC);

            CREATE TABLE IF NOT EXISTS skills (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                instructions TEXT NOT NULL,
                category TEXT NOT NULL DEFAULT 'general',
                enabled INTEGER NOT NULL DEFAULT 1,
                builtin INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS self_learning_rules (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                rule_text TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'auto',
                confidence REAL NOT NULL DEFAULT 0.85,
                enabled INTEGER NOT NULL DEFAULT 1,
                node_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;

        let brain = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        brain.seed_builtin_skills()?;
        Ok(brain)
    }

    // -------------------------------------------------------------------------
    // Memory Nodes & Synapses
    // -------------------------------------------------------------------------

    pub fn add_node(&self, input: NewNode) -> Result<MemoryNode> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let tags_json = serde_json::to_string(&input.tags)?;
        let importance = input.importance.clamp(0.1, 10.0);

        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO nodes (id, kind, title, content, tags_json, importance, access_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)",
            params![id, input.kind, input.title, input.content, tags_json, importance, now, now],
        )?;

        Ok(MemoryNode {
            id,
            kind: input.kind,
            title: input.title,
            content: input.content,
            tags: input.tags,
            importance,
            access_count: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_node(&self, id: &str) -> Result<Option<MemoryNode>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, kind, title, content, tags_json, importance, access_count, created_at, updated_at
             FROM nodes WHERE id = ?1",
        )?;
        let node = stmt.query_row(params![id], row_to_node).optional()?;
        Ok(node)
    }

    pub fn list_nodes(&self, kind: Option<&str>, limit: usize) -> Result<Vec<MemoryNode>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut out = Vec::new();
        if let Some(k) = kind {
            let mut stmt = conn.prepare(
                "SELECT id, kind, title, content, tags_json, importance, access_count, created_at, updated_at
                 FROM nodes WHERE kind = ?1 ORDER BY updated_at DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![k, limit as i64], row_to_node)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, kind, title, content, tags_json, importance, access_count, created_at, updated_at
                 FROM nodes ORDER BY updated_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit as i64], row_to_node)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn upsert_synapse(
        &self,
        source_id: &str,
        target_id: &str,
        relation: &str,
        weight: f64,
    ) -> Result<Synapse> {
        let clamped = weight.clamp(0.05, 1.0);
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");

        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM synapses WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
                params![source_id, target_id, relation],
                |row| row.get(0),
            )
            .optional()?;

        let id = match existing_id {
            Some(eid) => {
                conn.execute(
                    "UPDATE synapses SET weight = ?1, updated_at = ?2 WHERE id = ?3",
                    params![clamped, now, eid],
                )?;
                eid
            }
            None => {
                let new_id = Uuid::new_v4().to_string();
                conn.execute(
                    "INSERT INTO synapses (id, source_id, target_id, relation, weight, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![new_id, source_id, target_id, relation, clamped, now],
                )?;
                new_id
            }
        };

        Ok(Synapse {
            id,
            source_id: source_id.to_string(),
            target_id: target_id.to_string(),
            relation: relation.to_string(),
            weight: clamped,
            updated_at: now,
        })
    }

    pub fn adjust_synapse_weight(&self, synapse_id: &str, delta: f64) -> Result<Synapse> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let existing: Option<Synapse> = conn
            .query_row(
                "SELECT id, source_id, target_id, relation, weight, updated_at FROM synapses WHERE id = ?1",
                params![synapse_id],
                row_to_synapse,
            )
            .optional()?;

        let mut syn = existing.ok_or_else(|| {
            PezoError::NotFound(format!("synapse '{synapse_id}' not found"))
        })?;

        syn.weight = (syn.weight + delta).clamp(0.05, 1.0);
        syn.updated_at = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE synapses SET weight = ?1, updated_at = ?2 WHERE id = ?3",
            params![syn.weight, syn.updated_at, syn.id],
        )?;
        Ok(syn)
    }

    /// Strengthens or weakens synapses connected to a set of recalled nodes based on outcome.
    pub fn reinforce_nodes(&self, node_ids: &[String], delta: f64) -> Result<usize> {
        if node_ids.is_empty() {
            return Ok(0);
        }
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let now = Utc::now().to_rfc3339();
        let mut updated = 0usize;
        for nid in node_ids {
            let changed = conn.execute(
                "UPDATE synapses
                 SET weight = MIN(1.0, MAX(0.05, weight + ?1)), updated_at = ?2
                 WHERE source_id = ?3 OR target_id = ?3",
                params![delta, now, nid],
            )?;
            updated += changed;
        }
        Ok(updated)
    }

    /// Queries `pezo_brain.db` using Spreading Activation over the node/synapse graph.
    pub fn recall_spreading_activation(
        &self,
        query: &str,
        limit: usize,
        hops: usize,
    ) -> Result<Vec<ActivatedNode>> {
        let tokens = tokenize(query);
        let conn = self.conn.lock().expect("brain mutex poisoned");

        let mut node_stmt = conn.prepare(
            "SELECT id, kind, title, content, tags_json, importance, access_count, created_at, updated_at
             FROM nodes",
        )?;
        let nodes: Vec<MemoryNode> = node_stmt
            .query_map([], row_to_node)?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        if nodes.is_empty() {
            return Ok(Vec::new());
        }

        let mut node_map: HashMap<String, MemoryNode> = HashMap::with_capacity(nodes.len());
        let mut activation: HashMap<String, f64> = HashMap::new();
        let mut direct_hits: HashSet<String> = HashSet::new();
        let mut hop_distance: HashMap<String, usize> = HashMap::new();

        for node in nodes {
            let score = if tokens.is_empty() {
                0.2 * node.importance
            } else {
                lexical_score(&node, &tokens)
            };
            if score > 0.0 {
                activation.insert(node.id.clone(), score);
                direct_hits.insert(node.id.clone());
                hop_distance.insert(node.id.clone(), 0);
            }
            node_map.insert(node.id.clone(), node);
        }

        if activation.is_empty() {
            return Ok(Vec::new());
        }

        // Load adjacency list from weighted synapses.
        let mut syn_stmt = conn.prepare(
            "SELECT id, source_id, target_id, relation, weight, updated_at FROM synapses",
        )?;
        let synapses: Vec<Synapse> = syn_stmt
            .query_map([], row_to_synapse)?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut adj: HashMap<String, Vec<(String, f64)>> = HashMap::new();
        for syn in synapses {
            adj.entry(syn.source_id.clone())
                .or_default()
                .push((syn.target_id.clone(), syn.weight));
            // Allow weaker reverse propagation so related concepts still activate.
            adj.entry(syn.target_id)
                .or_default()
                .push((syn.source_id, syn.weight * 0.75));
        }

        // Spread activation across weighted synapses.
        const DECAY: f64 = 0.55;
        let mut frontier = activation.clone();
        for step in 1..=hops {
            let mut next_frontier: HashMap<String, f64> = HashMap::new();
            for (src_id, src_energy) in &frontier {
                if let Some(neighbors) = adj.get(src_id) {
                    for (dst_id, weight) in neighbors {
                        let transferred = src_energy * DECAY * weight;
                        if transferred > 0.01 {
                            *next_frontier.entry(dst_id.clone()).or_insert(0.0) += transferred;
                            *activation.entry(dst_id.clone()).or_insert(0.0) += transferred;
                            hop_distance.entry(dst_id.clone()).or_insert(step);
                        }
                    }
                }
            }
            if next_frontier.is_empty() {
                break;
            }
            frontier = next_frontier;
        }

        let mut ranked: Vec<ActivatedNode> = activation
            .into_iter()
            .filter_map(|(id, raw_score)| {
                let node = node_map.remove(&id)?;
                let final_score = raw_score * (1.0 + 0.1 * node.importance);
                Some(ActivatedNode {
                    matched_directly: direct_hits.contains(&id),
                    hops: *hop_distance.get(&id).unwrap_or(&0),
                    node,
                    activation: (final_score * 1000.0).round() / 1000.0,
                })
            })
            .collect();

        ranked.sort_by(|a, b| {
            b.activation
                .partial_cmp(&a.activation)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(limit);

        // Bump access counts for recalled nodes.
        let now = Utc::now().to_rfc3339();
        for item in &mut ranked {
            conn.execute(
                "UPDATE nodes SET access_count = access_count + 1, updated_at = ?1 WHERE id = ?2",
                params![now, item.node.id],
            )?;
            item.node.access_count += 1;
        }

        Ok(ranked)
    }

    // -------------------------------------------------------------------------
    // Tasks & Checkpoints
    // -------------------------------------------------------------------------

    pub fn create_task(&self, goal: &str) -> Result<TaskRecord> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO tasks (id, goal, status, current_step, created_at, updated_at)
             VALUES (?1, ?2, 'queued', 0, ?3, ?4)",
            params![id, goal, now, now],
        )?;

        Ok(TaskRecord {
            id,
            goal: goal.to_string(),
            status: "queued".to_string(),
            current_step: 0,
            plan_json: None,
            result_summary: None,
            next_task_proposal: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_task(&self, id: &str) -> Result<Option<TaskRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, goal, status, current_step, plan_json, result_summary, next_task_proposal, created_at, updated_at
             FROM tasks WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_task).optional()?)
    }

    pub fn list_tasks(&self, limit: usize) -> Result<Vec<TaskRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, goal, status, current_step, plan_json, result_summary, next_task_proposal, created_at, updated_at
             FROM tasks ORDER BY updated_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], row_to_task)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_task(
        &self,
        id: &str,
        status: &str,
        current_step: i64,
        plan_json: Option<&str>,
        result_summary: Option<&str>,
        next_task_proposal: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "UPDATE tasks
             SET status = ?1,
                 current_step = ?2,
                 plan_json = COALESCE(?3, plan_json),
                 result_summary = COALESCE(?4, result_summary),
                 next_task_proposal = COALESCE(?5, next_task_proposal),
                 updated_at = ?6
             WHERE id = ?7",
            params![
                status,
                current_step,
                plan_json,
                result_summary,
                next_task_proposal,
                now,
                id
            ],
        )?;
        Ok(())
    }

    pub fn save_checkpoint(&self, input: CheckpointInput) -> Result<CheckpointRecord> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO checkpoints
             (id, task_id, step_index, step_name, status, payload_json, output_json, error_message, retry_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                input.task_id,
                input.step_index,
                input.step_name,
                input.status,
                input.payload_json,
                input.output_json,
                input.error_message,
                input.retry_count,
                now,
                now
            ],
        )?;

        Ok(CheckpointRecord {
            id,
            task_id: input.task_id,
            step_index: input.step_index,
            step_name: input.step_name,
            status: input.status,
            payload_json: input.payload_json,
            output_json: input.output_json,
            error_message: input.error_message,
            retry_count: input.retry_count,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn list_checkpoints(&self, task_id: &str) -> Result<Vec<CheckpointRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, step_name, status, payload_json, output_json, error_message, retry_count, created_at, updated_at
             FROM checkpoints WHERE task_id = ?1 ORDER BY step_index ASC, created_at ASC",
        )?;
        let rows = stmt.query_map(params![task_id], row_to_checkpoint)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn last_checkpoint(&self, task_id: &str) -> Result<Option<CheckpointRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, step_name, status, payload_json, output_json, error_message, retry_count, created_at, updated_at
             FROM checkpoints WHERE task_id = ?1 ORDER BY updated_at DESC, rowid DESC LIMIT 1",
        )?;
        Ok(stmt.query_row(params![task_id], row_to_checkpoint).optional()?)
    }

    // -------------------------------------------------------------------------
    // Safety Gate Approvals
    // -------------------------------------------------------------------------

    pub fn create_approval(
        &self,
        task_id: Option<&str>,
        step_index: Option<i64>,
        tool_name: &str,
        args_json: &str,
        risk_level: &str,
        reason: &str,
    ) -> Result<ApprovalRecord> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO approvals (id, task_id, step_index, tool_name, args_json, risk_level, reason, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8)",
            params![id, task_id, step_index, tool_name, args_json, risk_level, reason, now],
        )?;

        Ok(ApprovalRecord {
            id,
            task_id: task_id.map(str::to_string),
            step_index,
            tool_name: tool_name.to_string(),
            args_json: args_json.to_string(),
            risk_level: risk_level.to_string(),
            reason: reason.to_string(),
            status: "pending".to_string(),
            created_at: now,
            resolved_at: None,
        })
    }

    pub fn get_approval(&self, id: &str) -> Result<Option<ApprovalRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, tool_name, args_json, risk_level, reason, status, created_at, resolved_at
             FROM approvals WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_approval).optional()?)
    }

    pub fn list_pending_approvals(&self) -> Result<Vec<ApprovalRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, tool_name, args_json, risk_level, reason, status, created_at, resolved_at
             FROM approvals WHERE status = 'pending' ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_approval)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn find_approved_for_step(
        &self,
        task_id: &str,
        step_index: i64,
        tool_name: &str,
    ) -> Result<Option<ApprovalRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, tool_name, args_json, risk_level, reason, status, created_at, resolved_at
             FROM approvals
             WHERE task_id = ?1 AND step_index = ?2 AND tool_name = ?3 AND status = 'approved'
             ORDER BY resolved_at DESC LIMIT 1",
        )?;
        Ok(stmt
            .query_row(params![task_id, step_index, tool_name], row_to_approval)
            .optional()?)
    }

    pub fn resolve_approval(&self, id: &str, approved: bool) -> Result<ApprovalRecord> {
        let status = if approved { "approved" } else { "rejected" };
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let changed = conn.execute(
            "UPDATE approvals SET status = ?1, resolved_at = ?2 WHERE id = ?3",
            params![status, now, id],
        )?;
        if changed == 0 {
            return Err(PezoError::NotFound(format!("approval '{id}' not found")));
        }
        let mut stmt = conn.prepare(
            "SELECT id, task_id, step_index, tool_name, args_json, risk_level, reason, status, created_at, resolved_at
             FROM approvals WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_approval)?)
    }

    pub fn stats(&self) -> Result<BrainStats> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let nodes: i64 = conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))?;
        let synapses: i64 = conn.query_row("SELECT COUNT(*) FROM synapses", [], |r| r.get(0))?;
        let tasks: i64 = conn.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))?;
        let checkpoints: i64 =
            conn.query_row("SELECT COUNT(*) FROM checkpoints", [], |r| r.get(0))?;
        let pending_approvals: i64 = conn.query_row(
            "SELECT COUNT(*) FROM approvals WHERE status = 'pending'",
            [],
            |r| r.get(0),
        )?;
        Ok(BrainStats {
            nodes,
            synapses,
            tasks,
            checkpoints,
            pending_approvals,
        })
    }

    /// Flushes WAL frames into the main `pezo_brain.db` file before creating portable sync backups.
    pub fn checkpoint_wal(&self) -> Result<()> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    }
}

fn row_to_node(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryNode> {
    let tags_str: String = row.get(4)?;
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    Ok(MemoryNode {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        tags,
        importance: row.get(5)?,
        access_count: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn row_to_synapse(row: &rusqlite::Row<'_>) -> rusqlite::Result<Synapse> {
    Ok(Synapse {
        id: row.get(0)?,
        source_id: row.get(1)?,
        target_id: row.get(2)?,
        relation: row.get(3)?,
        weight: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn row_to_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    Ok(TaskRecord {
        id: row.get(0)?,
        goal: row.get(1)?,
        status: row.get(2)?,
        current_step: row.get(3)?,
        plan_json: row.get(4)?,
        result_summary: row.get(5)?,
        next_task_proposal: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn row_to_checkpoint(row: &rusqlite::Row<'_>) -> rusqlite::Result<CheckpointRecord> {
    Ok(CheckpointRecord {
        id: row.get(0)?,
        task_id: row.get(1)?,
        step_index: row.get(2)?,
        step_name: row.get(3)?,
        status: row.get(4)?,
        payload_json: row.get(5)?,
        output_json: row.get(6)?,
        error_message: row.get(7)?,
        retry_count: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn row_to_approval(row: &rusqlite::Row<'_>) -> rusqlite::Result<ApprovalRecord> {
    Ok(ApprovalRecord {
        id: row.get(0)?,
        task_id: row.get(1)?,
        step_index: row.get(2)?,
        tool_name: row.get(3)?,
        args_json: row.get(4)?,
        risk_level: row.get(5)?,
        reason: row.get(6)?,
        status: row.get(7)?,
        created_at: row.get(8)?,
        resolved_at: row.get(9)?,
    })
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|s| s.to_lowercase())
        .filter(|s| s.chars().count() >= 2)
        .collect()
}

fn lexical_score(node: &MemoryNode, tokens: &[String]) -> f64 {
    let title_l = node.title.to_lowercase();
    let content_l = node.content.to_lowercase();
    let tags_l: Vec<String> = node.tags.iter().map(|t| t.to_lowercase()).collect();

    let mut score = 0.0;
    for tok in tokens {
        if title_l.contains(tok) {
            score += 3.0;
        }
        if tags_l.iter().any(|t| t.contains(tok)) {
            score += 2.5;
        }
        if content_l.contains(tok) {
            score += 1.0;
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreading_activation_propagates_across_weighted_synapses() {
        let brain = Brain::open_in_memory().unwrap();
        let n1 = brain
            .add_node(NewNode {
                kind: "error".into(),
                title: "SQLite lock error".into(),
                content: "Database was locked during concurrent write".into(),
                tags: vec!["sqlite".into(), "db".into()],
                importance: 1.5,
            })
            .unwrap();
        let n2 = brain
            .add_node(NewNode {
                kind: "lesson".into(),
                title: "Enable WAL mode".into(),
                content: "PRAGMA journal_mode=WAL prevents reader/writer contention".into(),
                tags: vec!["concurrency".into()],
                importance: 2.0,
            })
            .unwrap();
        let n3 = brain
            .add_node(NewNode {
                kind: "rule".into(),
                title: "Unrelated cooking tip".into(),
                content: "Boil pasta for 9 minutes".into(),
                tags: vec!["food".into()],
                importance: 1.0,
            })
            .unwrap();

        brain
            .upsert_synapse(&n1.id, &n2.id, "fixes", 0.9)
            .unwrap();

        let recalled = brain.recall_spreading_activation("sqlite lock", 5, 2).unwrap();
        let ids: Vec<&str> = recalled.iter().map(|r| r.node.id.as_str()).collect();
        assert!(ids.contains(&n1.id.as_str()));
        assert!(ids.contains(&n2.id.as_str()));
        assert!(!ids.contains(&n3.id.as_str()));
        assert!(recalled.iter().find(|r| r.node.id == n2.id).unwrap().hops == 1);
    }

    #[test]
    fn checkpoints_and_approvals_round_trip() {
        let brain = Brain::open_in_memory().unwrap();
        let task = brain.create_task("Clean temporary build artifacts").unwrap();
        let cp = brain
            .save_checkpoint(CheckpointInput {
                task_id: task.id.clone(),
                step_index: 0,
                step_name: "delete stale cache".into(),
                status: "awaiting_approval".into(),
                payload_json: r#"{"tool":"delete_file"}"#.into(),
                output_json: None,
                error_message: None,
                retry_count: 0,
            })
            .unwrap();
        assert_eq!(brain.last_checkpoint(&task.id).unwrap().unwrap().id, cp.id);

        let app = brain
            .create_approval(
                Some(&task.id),
                Some(0),
                "delete_file",
                r#"{"path":"cache.tmp"}"#,
                "destructive",
                "Deleting files requires explicit user approval",
            )
            .unwrap();
        assert_eq!(brain.list_pending_approvals().unwrap().len(), 1);

        let resolved = brain.resolve_approval(&app.id, true).unwrap();
        assert_eq!(resolved.status, "approved");
        assert!(brain
            .find_approved_for_step(&task.id, 0, "delete_file")
            .unwrap()
            .is_some());
    }

    #[test]
    fn sessions_archive_skills_and_self_learning_round_trip() {
        let brain = Brain::open_in_memory().unwrap();
        let skills = brain.list_skills().unwrap();
        assert!(skills.len() >= 6);

        let s = brain.create_session("مراجعة تقرير PDF", "study").unwrap();
        brain
            .append_chat_message(&s.id, "user", "دايماً خلي ردودك مختصرة وبالعربي المصري", None, None, &[], &[])
            .unwrap();
        let learned = brain
            .extract_and_learn_from_turn("دايماً خلي ردودك مختصرة وبالعربي المصري")
            .unwrap();
        assert!(learned.is_some());
        assert!(!brain.list_learning_rules(true).unwrap().is_empty());

        let archived = brain.update_session(&s.id, None, None, None, Some(true)).unwrap();
        assert!(archived.archived);
        assert_eq!(brain.list_sessions(true, None, 20).unwrap().len(), 1);
        assert_eq!(brain.list_sessions(false, None, 20).unwrap().len(), 0);

        let graph = brain.export_neural_graph(30).unwrap();
        assert!(!graph.nodes.is_empty());
    }
}

// =============================================================================
// v0.5 Chat History & Archive, Neural Graph CRUD, Skills & Self-Learning
// =============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub mode: String,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredChatMessage {
    pub id: String,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub thinking: Option<String>,
    pub model_meta: Option<String>,
    pub attachments: Vec<String>,
    pub tools_used: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub category: String,
    pub enabled: bool,
    pub builtin: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfLearningRule {
    pub id: String,
    pub title: String,
    pub rule_text: String,
    pub source: String,
    pub confidence: f64,
    pub enabled: bool,
    pub node_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeuralGraphSnapshot {
    pub nodes: Vec<MemoryNode>,
    pub synapses: Vec<Synapse>,
    pub stats: BrainStats,
}

impl Brain {
    pub fn update_node(
        &self,
        id: &str,
        title: Option<&str>,
        content: Option<&str>,
        importance: Option<f64>,
    ) -> Result<MemoryNode> {
        let mut node = self
            .get_node(id)?
            .ok_or_else(|| PezoError::NotFound(format!("memory node '{id}' not found")))?;
        if let Some(t) = title {
            if !t.trim().is_empty() {
                node.title = t.trim().to_string();
            }
        }
        if let Some(c) = content {
            node.content = c.trim().to_string();
        }
        if let Some(imp) = importance {
            node.importance = imp.clamp(0.1, 10.0);
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "UPDATE nodes SET title = ?1, content = ?2, importance = ?3, updated_at = ?4 WHERE id = ?5",
            params![node.title, node.content, node.importance, now, id],
        )?;
        node.updated_at = now;
        Ok(node)
    }

    pub fn delete_node(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute("DELETE FROM nodes WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn export_neural_graph(&self, limit: usize) -> Result<NeuralGraphSnapshot> {
        let nodes = self.list_nodes(None, limit.clamp(1, 100))?;
        let stats = self.stats()?;
        let node_ids: HashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, source_id, target_id, relation, weight, updated_at
             FROM synapses ORDER BY weight DESC LIMIT 200",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Synapse {
                id: r.get(0)?,
                source_id: r.get(1)?,
                target_id: r.get(2)?,
                relation: r.get(3)?,
                weight: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        let mut synapses = Vec::new();
        for row in rows {
            let syn = row?;
            if node_ids.contains(&syn.source_id) && node_ids.contains(&syn.target_id) {
                synapses.push(syn);
            }
        }
        Ok(NeuralGraphSnapshot {
            nodes,
            synapses,
            stats,
        })
    }

    // -------------------------------------------------------------------------
    // Chat Sessions & Archive
    // -------------------------------------------------------------------------

    pub fn create_session(&self, title: &str, mode: &str) -> Result<ChatSession> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let clean_title = title.trim();
        let final_title = if clean_title.is_empty() {
            "New Conversation"
        } else {
            clean_title
        };
        let clean_mode = if mode.trim().is_empty() { "chat" } else { mode.trim() };

        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO chat_sessions (id, title, mode, pinned, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, 0, ?4, ?5)",
            params![id, final_title, clean_mode, now, now],
        )?;
        Ok(ChatSession {
            id,
            title: final_title.to_string(),
            mode: clean_mode.to_string(),
            pinned: false,
            archived: false,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Reuses an existing chat session by `id`, or creates one with that exact `id` if missing.
    /// Automatically updates placeholder titles ("New Chat" / "New Conversation") on first real message.
    pub fn ensure_session_with_id(
        &self,
        id: &str,
        suggested_title: &str,
        mode: &str,
    ) -> Result<ChatSession> {
        let clean_id = id.trim();
        if clean_id.is_empty() {
            return self.create_session(suggested_title, mode);
        }
        if let Some(existing) = self.get_session(clean_id)? {
            let is_placeholder = existing.title.eq_ignore_ascii_case("New Chat")
                || existing.title.eq_ignore_ascii_case("New Conversation")
                || existing.title.trim().is_empty();
            let clean_suggested = suggested_title.trim();
            if is_placeholder && !clean_suggested.is_empty() {
                return self.update_session(clean_id, Some(clean_suggested), None, None, None);
            }
            return Ok(existing);
        }

        let now = Utc::now().to_rfc3339();
        let clean_title = suggested_title.trim();
        let final_title = if clean_title.is_empty() {
            "New Conversation"
        } else {
            clean_title
        };
        let clean_mode = if mode.trim().is_empty() { "chat" } else { mode.trim() };
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO chat_sessions (id, title, mode, pinned, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, 0, ?4, ?5)",
            params![clean_id, final_title, clean_mode, now, now],
        )?;
        Ok(ChatSession {
            id: clean_id.to_string(),
            title: final_title.to_string(),
            mode: clean_mode.to_string(),
            pinned: false,
            archived: false,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_session(&self, id: &str) -> Result<Option<ChatSession>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, title, mode, pinned, archived, created_at, updated_at
             FROM chat_sessions WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_session).optional()?)
    }

    pub fn list_sessions(
        &self,
        archived: bool,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatSession>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let arch_int = if archived { 1 } else { 0 };
        let mut out = Vec::new();
        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let pat = format!("%{}%", q.to_lowercase());
            let mut stmt = conn.prepare(
                "SELECT id, title, mode, pinned, archived, created_at, updated_at
                 FROM chat_sessions
                 WHERE archived = ?1 AND LOWER(title) LIKE ?2
                 ORDER BY pinned DESC, updated_at DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![arch_int, pat, limit as i64], row_to_session)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, title, mode, pinned, archived, created_at, updated_at
                 FROM chat_sessions
                 WHERE archived = ?1
                 ORDER BY pinned DESC, updated_at DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![arch_int, limit as i64], row_to_session)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn update_session(
        &self,
        id: &str,
        title: Option<&str>,
        mode: Option<&str>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> Result<ChatSession> {
        let mut session = self
            .get_session(id)?
            .ok_or_else(|| PezoError::NotFound(format!("session '{id}' not found")))?;
        if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
            session.title = t.to_string();
        }
        if let Some(m) = mode.map(str::trim).filter(|s| !s.is_empty()) {
            session.mode = m.to_string();
        }
        if let Some(p) = pinned {
            session.pinned = p;
        }
        if let Some(a) = archived {
            session.archived = a;
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "UPDATE chat_sessions SET title = ?1, mode = ?2, pinned = ?3, archived = ?4, updated_at = ?5 WHERE id = ?6",
            params![
                session.title,
                session.mode,
                if session.pinned { 1 } else { 0 },
                if session.archived { 1 } else { 0 },
                now,
                id
            ],
        )?;
        session.updated_at = now;
        Ok(session)
    }

    pub fn delete_session(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute("DELETE FROM chat_sessions WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn append_chat_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        thinking: Option<&str>,
        model_meta: Option<&str>,
        attachments: &[String],
        tools_used: &[String],
    ) -> Result<StoredChatMessage> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let att_json = serde_json::to_string(attachments)?;
        let tools_json = serde_json::to_string(tools_used)?;

        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO chat_messages (id, session_id, role, content, thinking, model_meta, attachments_json, tools_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, session_id, role, content, thinking, model_meta, att_json, tools_json, now],
        )?;
        let _ = conn.execute(
            "UPDATE chat_sessions SET updated_at = ?1 WHERE id = ?2",
            params![now, session_id],
        );
        Ok(StoredChatMessage {
            id,
            session_id: session_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            thinking: thinking.map(str::to_string),
            model_meta: model_meta.map(str::to_string),
            attachments: attachments.to_vec(),
            tools_used: tools_used.to_vec(),
            created_at: now,
        })
    }

    pub fn list_chat_messages(&self, session_id: &str, limit: usize) -> Result<Vec<StoredChatMessage>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, session_id, role, content, thinking, model_meta, attachments_json, tools_json, created_at
             FROM chat_messages WHERE session_id = ?1 ORDER BY created_at ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit as i64], |r| {
            let att_str: String = r.get(6)?;
            let tools_str: String = r.get(7)?;
            Ok(StoredChatMessage {
                id: r.get(0)?,
                session_id: r.get(1)?,
                role: r.get(2)?,
                content: r.get(3)?,
                thinking: r.get(4)?,
                model_meta: r.get(5)?,
                attachments: serde_json::from_str(&att_str).unwrap_or_default(),
                tools_used: serde_json::from_str(&tools_str).unwrap_or_default(),
                created_at: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Skills Library
    // -------------------------------------------------------------------------

    fn seed_builtin_skills(&self) -> Result<()> {
        let defaults = [
            (
                "pdf-doc-analyst",
                "Arabic & EN PDF Analyst",
                "Reads attached PDFs, DOCX, CSV, and Markdown files; extracts key tables, action items, and bilingual summaries.",
                "When the user attaches documents or PDFs, structure findings clearly with headings, bullet points, exact numbers, and concise executive summaries in the user's language.",
                "documents",
            ),
            (
                "vision-inspector",
                "Vision & Screenshot Inspector",
                "Analyzes photos, UI layouts, diagrams, invoices, and handwritten Arabic/English OCR cleanly.",
                "When images are attached, inspect visual details carefully, transcribe relevant Arabic/English text accurately, and identify layout or data insights.",
                "vision",
            ),
            (
                "deep-web-researcher",
                "Deep Web & Obscura Researcher",
                "Fetches web pages cleanly as Markdown, synthesizes multiple facts, and cites sources transparently.",
                "When URLs or web context are provided, extract factual highlights, avoid speculation, and cite the source URL cleanly.",
                "web",
            ),
            (
                "senior-code-architect",
                "Senior Code Architect",
                "Reviews Rust, Kotlin, Python, and TypeScript code for bugs, security risks, and clean architecture.",
                "Provide surgical, idiomatic, production-ready code with clear edge-case handling and zero hardcoded secrets.",
                "coding",
            ),
            (
                "study-tutor",
                "Study Tutor & Flashcards",
                "Breaks down complex university/technical topics into intuitive steps, quizzes, and Arabic+English explanations.",
                "In Study mode, teach step-by-step, verify understanding with 1-2 quick check questions, and highlight key terms.",
                "study",
            ),
            (
                "self-learning-engine",
                "Self-Learning Memory Engine",
                "Automatically captures your tone preferences, corrections, and recurring workflows into Neural Memory.",
                "Apply all active self-learned user rules strictly and consistently across responses.",
                "memory",
            ),
        ];
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        for (id, name, desc, instr, cat) in defaults {
            conn.execute(
                "INSERT OR IGNORE INTO skills (id, name, description, instructions, category, enabled, builtin, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, 1, ?6)",
                params![id, name, desc, instr, cat, now],
            )?;
        }
        Ok(())
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, description, instructions, category, enabled, builtin, updated_at
             FROM skills ORDER BY builtin DESC, enabled DESC, name ASC",
        )?;
        let rows = stmt.query_map([], row_to_skill)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn upsert_skill(
        &self,
        id: Option<&str>,
        name: &str,
        description: &str,
        instructions: &str,
        category: &str,
        enabled: bool,
    ) -> Result<SkillRecord> {
        let now = Utc::now().to_rfc3339();
        let sid = id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO skills (id, name, description, instructions, category, enabled, builtin, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                instructions = excluded.instructions,
                category = excluded.category,
                enabled = excluded.enabled,
                updated_at = excluded.updated_at",
            params![sid, name.trim(), description.trim(), instructions.trim(), category.trim(), if enabled { 1 } else { 0 }, now],
        )?;
        Ok(SkillRecord {
            id: sid,
            name: name.trim().to_string(),
            description: description.trim().to_string(),
            instructions: instructions.trim().to_string(),
            category: category.trim().to_string(),
            enabled,
            builtin: false,
            updated_at: now,
        })
    }

    pub fn set_skill_enabled(&self, id: &str, enabled: bool) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute(
            "UPDATE skills SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
            params![if enabled { 1 } else { 0 }, now, id],
        )?;
        Ok(n > 0)
    }

    pub fn delete_skill(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute("DELETE FROM skills WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    // -------------------------------------------------------------------------
    // Real Self-Learning Engine
    // -------------------------------------------------------------------------

    pub fn list_learning_rules(&self, enabled_only: bool) -> Result<Vec<SelfLearningRule>> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let sql = if enabled_only {
            "SELECT id, title, rule_text, source, confidence, enabled, node_id, created_at, updated_at
             FROM self_learning_rules WHERE enabled = 1 ORDER BY confidence DESC, updated_at DESC"
        } else {
            "SELECT id, title, rule_text, source, confidence, enabled, node_id, created_at, updated_at
             FROM self_learning_rules ORDER BY enabled DESC, confidence DESC, updated_at DESC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], row_to_learning_rule)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn add_learning_rule(
        &self,
        title: &str,
        rule_text: &str,
        source: &str,
        confidence: f64,
    ) -> Result<SelfLearningRule> {
        let node = self.add_node(NewNode {
            kind: "self_learned".into(),
            title: title.trim().to_string(),
            content: rule_text.trim().to_string(),
            tags: vec!["self_learning".into(), source.to_string()],
            importance: (confidence * 2.0).clamp(0.5, 5.0),
        })?;

        // Connect this new self-learned node to existing self_learned/preference nodes via weighted synapse
        if let Ok(existing) = self.list_nodes(Some("self_learned"), 4) {
            for prev in existing {
                if prev.id != node.id {
                    let _ = self.upsert_synapse(&node.id, &prev.id, "reinforces", 0.85);
                    break;
                }
            }
        }

        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let conf = confidence.clamp(0.1, 1.0);
        let conn = self.conn.lock().expect("brain mutex poisoned");
        conn.execute(
            "INSERT INTO self_learning_rules (id, title, rule_text, source, confidence, enabled, node_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8)",
            params![id, title.trim(), rule_text.trim(), source.trim(), conf, node.id, now, now],
        )?;
        Ok(SelfLearningRule {
            id,
            title: title.trim().to_string(),
            rule_text: rule_text.trim().to_string(),
            source: source.trim().to_string(),
            confidence: conf,
            enabled: true,
            node_id: Some(node.id),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn set_learning_rule_enabled(&self, id: &str, enabled: bool) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute(
            "UPDATE self_learning_rules SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
            params![if enabled { 1 } else { 0 }, now, id],
        )?;
        Ok(n > 0)
    }

    pub fn delete_learning_rule(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("brain mutex poisoned");
        let n = conn.execute("DELETE FROM self_learning_rules WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    /// Lightweight real-time Self-Learning extractor: detects explicit user preferences,
    /// style directives, or corrections in Arabic/English and saves them as reviewable rules
    /// linked into the Neural Memory graph.
    pub fn extract_and_learn_from_turn(&self, user_message: &str) -> Result<Option<SelfLearningRule>> {
        let trimmed = user_message.trim();
        if trimmed.chars().count() < 12 || trimmed.chars().count() > 400 {
            return Ok(None);
        }
        let lower = trimmed.to_lowercase();
        let triggers = [
            "دايماً", "دايما", "دائماً", "دائما", "خلي ردودك", "خليك ", "اتعود", "اتكلم ",
            "تذكر إن", "افتكر إن", "احفظ إن", "احفظ ان", "بلاش ", "اسمي ", "انا شغال ",
            "always ", "remember that ", "from now on", "prefer ", "never ", "don't ", "do not ",
            "my name is ", "i work as ",
        ];
        if !triggers.iter().any(|t| lower.contains(t)) {
            return Ok(None);
        }
        // Avoid duplicating identical rules
        let existing = self.list_learning_rules(false)?;
        if existing.iter().any(|r| r.rule_text.eq_ignore_ascii_case(trimmed)) {
            return Ok(None);
        }
        let short_title: String = trimmed.chars().take(48).collect();
        let rule = self.add_learning_rule(
            &format!("Learned: {short_title}"),
            trimmed,
            "auto_chat",
            0.92,
        )?;
        Ok(Some(rule))
    }

    /// Stage 8 (Self-Learning from Errors): records a concrete error & its resolution as both
    /// a Neural Graph node and an active Self-Learning rule so Pezo evolves over time.
    pub fn record_error_lesson(
        &self,
        goal: &str,
        step_name: &str,
        error_msg: &str,
        fix_note: Option<&str>,
    ) -> Result<SelfLearningRule> {
        let step_short: String = step_name.chars().take(32).collect();
        let goal_short: String = goal.chars().take(60).collect();
        let err_short: String = error_msg.chars().take(140).collect();
        let title = format!("Error Lesson: {step_short}");
        let rule_text = match fix_note {
            Some(fix) if !fix.trim().is_empty() => {
                let fix_short: String = fix.trim().chars().take(160).collect();
                format!("Task '{goal_short}' ({step_short}) hit '{err_short}' -> fixed via: {fix_short}")
            }
            _ => format!("Task '{goal_short}' ({step_short}) failed with '{err_short}' — avoid repeating."),
        };
        self.add_learning_rule(&title, &rule_text, "error_lesson", 0.90)
    }
}

fn row_to_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChatSession> {
    let pinned: i64 = r.get(3)?;
    let archived: i64 = r.get(4)?;
    Ok(ChatSession {
        id: r.get(0)?,
        title: r.get(1)?,
        mode: r.get(2)?,
        pinned: pinned != 0,
        archived: archived != 0,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

fn row_to_skill(r: &rusqlite::Row<'_>) -> rusqlite::Result<SkillRecord> {
    let enabled: i64 = r.get(5)?;
    let builtin: i64 = r.get(6)?;
    Ok(SkillRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        instructions: r.get(3)?,
        category: r.get(4)?,
        enabled: enabled != 0,
        builtin: builtin != 0,
        updated_at: r.get(7)?,
    })
}

fn row_to_learning_rule(r: &rusqlite::Row<'_>) -> rusqlite::Result<SelfLearningRule> {
    let enabled: i64 = r.get(5)?;
    Ok(SelfLearningRule {
        id: r.get(0)?,
        title: r.get(1)?,
        rule_text: r.get(2)?,
        source: r.get(3)?,
        confidence: r.get(4)?,
        enabled: enabled != 0,
        node_id: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}
