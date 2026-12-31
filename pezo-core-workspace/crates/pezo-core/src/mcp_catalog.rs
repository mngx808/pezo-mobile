use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::error::{PezoError, Result};

/// Embedded curated 100-MCP catalog JSON shipped in this repo (`registry/mcp_catalog.json`)
/// so even offline first boots immediately show 100 clean, categorized, icon-badged MCPs.
const BUNDLED_CURATED_CATALOG: &str = include_str!("../../../registry/mcp_catalog.json");

/// Transport protocol used to communicate with an MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
    Sse,
}

impl McpTransport {
    pub fn as_str(&self) -> &'static str {
        match self {
            McpTransport::Stdio => "stdio",
            McpTransport::StreamableHttp => "streamable_http",
            McpTransport::Sse => "sse",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "streamable_http" | "streamable-http" | "http" => McpTransport::StreamableHttp,
            "sse" => McpTransport::Sse,
            _ => McpTransport::Stdio,
        }
    }
}

/// Environment variable requirement declared by an MCP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpEnvSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub is_secret: bool,
}

/// A single MCP server entry stored in the local searchable SQLite catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCatalogEntry {
    pub id: String,
    pub title: String,
    pub description: String,
    pub source: String,
    pub transport: McpTransport,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub remote_url: Option<String>,
    pub required_env: Vec<McpEnvSpec>,
    pub category: String,
    pub icon: String,
    pub accent_color: String,
    pub auth_badge: String,
    pub logo_url: Option<String>,
    pub version: Option<String>,
    pub website_url: Option<String>,
    pub repo_url: Option<String>,
    pub enabled: bool,
    pub pinned: bool,
    /// Only the names of configured scoped env vars are returned over HTTP to prevent secret leaks.
    pub configured_env_keys: Vec<String>,
    pub allow_network: bool,
    pub updated_at: String,
}

/// Internal record including scoped env values (used only when launching this specific MCP's sandbox).
#[derive(Debug, Clone)]
pub struct McpLaunchSpec {
    pub entry: McpCatalogEntry,
    pub scoped_env: HashMap<String, String>,
}

/// Search parameters for the MCP Store API/CLI.
#[derive(Debug, Clone, Default)]
pub struct CatalogSearchQuery {
    pub q: Option<String>,
    pub category: Option<String>,
    pub enabled_only: bool,
    pub pinned_or_enabled_only: bool,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSearchResult {
    pub total_catalog: i64,
    pub enabled_count: i64,
    pub matched: i64,
    pub categories: Vec<String>,
    pub items: Vec<McpCatalogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistrySyncReport {
    pub registry_url: String,
    pub pages_fetched: usize,
    pub servers_upserted: usize,
    pub total_catalog: i64,
}

/// Searchable SQLite-backed catalog of curated high-value MCP servers, seeded from
/// `registry/mcp_catalog.json` and refreshable live from GitHub or any custom registry URL.
#[derive(Clone)]
pub struct McpCatalog {
    conn: Arc<Mutex<Connection>>,
    registry_url: String,
    http: reqwest::Client,
}

impl McpCatalog {
    /// Opens the `mcp_catalog` tables inside `pezo_brain.db` and seeds the 100 curated MCPs.
    pub fn open<P: AsRef<Path>>(db_path: P, registry_url: String) -> Result<Self> {
        if let Some(parent) = db_path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(db_path)?;
        Self::init(conn, registry_url)
    }

    /// Opens an in-memory catalog (useful for tests).
    pub fn open_in_memory(registry_url: String) -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn, registry_url)
    }

    fn init(conn: Connection, registry_url: String) -> Result<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS mcp_catalog (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                description TEXT NOT NULL,
                source TEXT NOT NULL,
                transport TEXT NOT NULL,
                command TEXT,
                args_json TEXT NOT NULL DEFAULT '[]',
                remote_url TEXT,
                required_env_json TEXT NOT NULL DEFAULT '[]',
                category TEXT NOT NULL DEFAULT 'general',
                icon TEXT NOT NULL DEFAULT 'code',
                accent_color TEXT NOT NULL DEFAULT '#3B82F6',
                auth_badge TEXT NOT NULL DEFAULT 'No Auth',
                logo_url TEXT,
                version TEXT,
                website_url TEXT,
                repo_url TEXT,
                enabled INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                user_env_json TEXT NOT NULL DEFAULT '{}',
                allow_network INTEGER NOT NULL DEFAULT 1,
                popularity INTEGER NOT NULL DEFAULT 1000,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_mcp_catalog_enabled ON mcp_catalog(enabled);
            CREATE INDEX IF NOT EXISTS idx_mcp_catalog_category ON mcp_catalog(category);
            CREATE INDEX IF NOT EXISTS idx_mcp_catalog_title ON mcp_catalog(title);
            ",
        )?;

        // Idempotent schema migrations for databases upgraded from v0.2/v0.3/v0.4/v0.5.
        for alter in [
            "ALTER TABLE mcp_catalog ADD COLUMN icon TEXT NOT NULL DEFAULT 'code'",
            "ALTER TABLE mcp_catalog ADD COLUMN accent_color TEXT NOT NULL DEFAULT '#3B82F6'",
            "ALTER TABLE mcp_catalog ADD COLUMN auth_badge TEXT NOT NULL DEFAULT 'No Auth'",
            "ALTER TABLE mcp_catalog ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE mcp_catalog ADD COLUMN logo_url TEXT",
            "ALTER TABLE mcp_catalog ADD COLUMN popularity INTEGER NOT NULL DEFAULT 1000",
        ] {
            let _ = conn.execute(alter, []);
        }
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_mcp_catalog_popularity ON mcp_catalog(popularity)",
            [],
        );

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("pezo-core/", env!("CARGO_PKG_VERSION")))
            .build()?;

        let catalog = Self {
            conn: Arc::new(Mutex::new(conn)),
            registry_url,
            http,
        };
        catalog.seed_bundled_curated()?;
        Ok(catalog)
    }

    pub fn registry_url(&self) -> &str {
        &self.registry_url
    }

    /// Seeds the 100 curated MCP entries from the embedded `registry/mcp_catalog.json`
    /// without overwriting user-configured `enabled`, `pinned`, or scoped `user_env_json`.
    fn seed_bundled_curated(&self) -> Result<()> {
        let parsed: CuratedRegistryFile = serde_json::from_str(BUNDLED_CURATED_CATALOG)?;
        let items: Vec<RegistryNormalized> = parsed
            .servers
            .into_iter()
            .map(RegistryNormalized::from_curated)
            .collect();
        self.upsert_batch(items, "curated")?;
        Ok(())
    }

    /// Refreshes the local catalog from the configured public GitHub registry URL
    /// (`registry/mcp_catalog.json` by default) or an optional upstream MCP Registry URL.
    pub async fn sync_from_registry(&self, max_entries: usize) -> Result<RegistrySyncReport> {
        self.sync_from_url(&self.registry_url.clone(), max_entries)
            .await
    }

    pub async fn sync_from_url(
        &self,
        url_base: &str,
        max_entries: usize,
    ) -> Result<RegistrySyncReport> {
        let trimmed = url_base.trim();
        let resp = self
            .http
            .get(trimmed)
            .send()
            .await
            .map_err(|e| PezoError::Mcp(format!("registry fetch failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let preview: String = resp
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            return Err(PezoError::Mcp(format!(
                "MCP registry returned HTTP {status}: {preview}"
            )));
        }

        let body_text = resp
            .text()
            .await
            .map_err(|e| PezoError::Mcp(format!("failed reading registry response: {e}")))?;

        // 1. Try Pezo Curated Registry JSON (`registry/mcp_catalog.json`) first.
        if let Ok(curated) = serde_json::from_str::<CuratedRegistryFile>(&body_text) {
            if !curated.servers.is_empty() {
                let normalized: Vec<RegistryNormalized> = curated
                    .servers
                    .into_iter()
                    .take(max_entries.clamp(10, 2000))
                    .map(RegistryNormalized::from_curated)
                    .collect();
                let upserted = self.upsert_batch(normalized, "curated")?;
                let total = self.total_count()?;
                info!(
                    url = trimmed,
                    upserted,
                    total_catalog = total,
                    "Synced curated MCP catalog"
                );
                return Ok(RegistrySyncReport {
                    registry_url: trimmed.to_string(),
                    pages_fetched: 1,
                    servers_upserted: upserted,
                    total_catalog: total,
                });
            }
        }

        // 2. Fall back to paginated official MCP Registry format (`{ servers: [{ server: {...} }], metadata: { nextCursor } }`).
        let target = max_entries.clamp(10, 2000);
        let mut collected: HashMap<String, RegistryNormalized> = HashMap::new();
        let mut seen_cursors: HashSet<String> = HashSet::new();
        let mut pages_fetched = 0usize;

        let first_page: OfficialRegistryPage = serde_json::from_str(&body_text)
            .map_err(|e| PezoError::Mcp(format!("invalid MCP registry JSON: {e}")))?;
        pages_fetched += 1;
        let mut next_cursor = first_page
            .metadata
            .and_then(|m| m.next_cursor)
            .filter(|c| !c.trim().is_empty());

        for item in first_page.servers {
            if let Some(norm) = normalize_official_item(item) {
                collected.entry(norm.id.clone()).or_insert(norm);
            }
            if collected.len() >= target {
                break;
            }
        }

        while collected.len() < target {
            let Some(c) = next_cursor.take() else { break };
            if !seen_cursors.insert(c.clone()) {
                break;
            }
            let sep = if trimmed.contains('?') { '&' } else { '?' };
            let next_url = format!(
                "{trimmed}{sep}limit=100&version=latest&cursor={}",
                percent_encode_query_val(&c)
            );
            let r = self
                .http
                .get(&next_url)
                .send()
                .await
                .map_err(|e| PezoError::Mcp(format!("registry pagination failed: {e}")))?;
            if !r.status().is_success() {
                break;
            }
            let page: OfficialRegistryPage = r
                .json()
                .await
                .map_err(|e| PezoError::Mcp(format!("invalid registry page JSON: {e}")))?;
            pages_fetched += 1;
            let batch_len = page.servers.len();
            for item in page.servers {
                if let Some(norm) = normalize_official_item(item) {
                    collected.entry(norm.id.clone()).or_insert(norm);
                }
                if collected.len() >= target {
                    break;
                }
            }
            if batch_len > 0 {
                next_cursor = page
                    .metadata
                    .and_then(|m| m.next_cursor)
                    .filter(|c| !c.trim().is_empty());
            }
        }

        let upserted = self.upsert_batch(collected.into_values().collect(), "official_registry")?;
        let total = self.total_count()?;
        Ok(RegistrySyncReport {
            registry_url: trimmed.to_string(),
            pages_fetched,
            servers_upserted: upserted,
            total_catalog: total,
        })
    }

    fn upsert_batch(&self, items: Vec<RegistryNormalized>, source: &str) -> Result<usize> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().expect("mcp catalog mutex poisoned");
        let tx = conn.transaction()?;
        let mut count = 0usize;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO mcp_catalog
                 (id, title, description, source, transport, command, args_json, remote_url, required_env_json, category, icon, accent_color, auth_badge, logo_url, version, website_url, repo_url, enabled, pinned, user_env_json, allow_network, popularity, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 0, 0, '{}', ?18, ?19, ?20)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    description = excluded.description,
                    source = CASE WHEN mcp_catalog.source = 'custom' THEN 'custom' ELSE excluded.source END,
                    transport = excluded.transport,
                    command = COALESCE(excluded.command, mcp_catalog.command),
                    args_json = CASE WHEN excluded.args_json != '[]' THEN excluded.args_json ELSE mcp_catalog.args_json END,
                    remote_url = COALESCE(excluded.remote_url, mcp_catalog.remote_url),
                    required_env_json = excluded.required_env_json,
                    category = excluded.category,
                    icon = excluded.icon,
                    accent_color = excluded.accent_color,
                    auth_badge = excluded.auth_badge,
                    logo_url = COALESCE(excluded.logo_url, mcp_catalog.logo_url),
                    version = excluded.version,
                    website_url = COALESCE(excluded.website_url, mcp_catalog.website_url),
                    repo_url = COALESCE(excluded.repo_url, mcp_catalog.repo_url),
                    allow_network = excluded.allow_network,
                    popularity = excluded.popularity,
                    updated_at = excluded.updated_at",
            )?;

            for (idx, item) in items.into_iter().enumerate() {
                let args_json = serde_json::to_string(&item.args)?;
                let env_json = serde_json::to_string(&item.required_env)?;
                let popularity = famous_popularity_rank(&item.id, &item.title, idx);
                stmt.execute(params![
                    item.id,
                    item.title,
                    item.description,
                    source,
                    item.transport.as_str(),
                    item.command,
                    args_json,
                    item.remote_url,
                    env_json,
                    item.category,
                    item.icon,
                    item.accent_color,
                    item.auth_badge,
                    item.logo_url,
                    item.version,
                    item.website_url,
                    item.repo_url,
                    if item.allow_network { 1 } else { 0 },
                    popularity,
                    now
                ])?;
                count += 1;
            }
        }

        tx.commit()?;
        Ok(count)
    }

    /// Registers or updates a custom MCP server entry (useful for local custom tools or tests).
    pub fn register_custom(&self, spec: CustomMcpSpec) -> Result<McpCatalogEntry> {
        let now = Utc::now().to_rfc3339();
        let args_json = serde_json::to_string(&spec.args)?;
        let env_spec_json = serde_json::to_string(&spec.required_env)?;
        let user_env_json = serde_json::to_string(&spec.env)?;
        let auth_badge = if spec.required_env.is_empty() {
            "No Auth"
        } else {
            "Needs Token"
        };

        {
            let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
            conn.execute(
                "INSERT INTO mcp_catalog
                 (id, title, description, source, transport, command, args_json, remote_url, required_env_json, category, icon, accent_color, auth_badge, version, website_url, repo_url, enabled, pinned, user_env_json, allow_network, popularity, updated_at)
                 VALUES (?1, ?2, ?3, 'custom', ?4, ?5, ?6, ?7, ?8, ?9, 'code', '#7C6AFF', ?10, 'custom', NULL, NULL, 0, 1, ?11, ?12, 15, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    description = excluded.description,
                    transport = excluded.transport,
                    command = excluded.command,
                    args_json = excluded.args_json,
                    remote_url = excluded.remote_url,
                    required_env_json = excluded.required_env_json,
                    category = excluded.category,
                    user_env_json = excluded.user_env_json,
                    allow_network = excluded.allow_network,
                    updated_at = excluded.updated_at",
                params![
                    spec.id,
                    spec.title,
                    spec.description,
                    spec.transport.as_str(),
                    spec.command,
                    args_json,
                    spec.remote_url,
                    env_spec_json,
                    spec.category,
                    auth_badge,
                    user_env_json,
                    if spec.allow_network { 1 } else { 0 },
                    now
                ],
            )?;
        }

        self.get(&spec.id)?
            .ok_or_else(|| PezoError::NotFound(format!("MCP '{}' missing after insert", spec.id)))
    }

    pub fn search(&self, query: &CatalogSearchQuery) -> Result<CatalogSearchResult> {
        let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
        let total_catalog: i64 =
            conn.query_row("SELECT COUNT(*) FROM mcp_catalog", [], |r| r.get(0))?;
        let enabled_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM mcp_catalog WHERE enabled = 1",
            [],
            |r| r.get(0),
        )?;

        let mut cat_stmt =
            conn.prepare("SELECT DISTINCT category FROM mcp_catalog ORDER BY category ASC")?;
        let categories: Vec<String> = cat_stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut clauses: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(ref q) = query.q {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{}%", trimmed.to_lowercase());
                clauses.push(
                    "(LOWER(id) LIKE ? OR LOWER(title) LIKE ? OR LOWER(description) LIKE ? OR LOWER(category) LIKE ?)"
                        .to_string(),
                );
                for _ in 0..4 {
                    values.push(rusqlite::types::Value::Text(pattern.clone()));
                }
            }
        }

        if let Some(ref cat) = query.category {
            let trimmed = cat.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("all") {
                clauses.push("LOWER(category) = ?".to_string());
                values.push(rusqlite::types::Value::Text(trimmed.to_lowercase()));
            }
        }

        if query.enabled_only {
            clauses.push("enabled = 1".to_string());
        } else if query.pinned_or_enabled_only {
            clauses.push("(enabled = 1 OR pinned = 1)".to_string());
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };

        let count_sql = format!("SELECT COUNT(*) FROM mcp_catalog {where_sql}");
        let matched: i64 = conn.query_row(
            &count_sql,
            rusqlite::params_from_iter(values.iter()),
            |r| r.get(0),
        )?;

        let limit = if query.limit == 0 {
            100
        } else {
            query.limit.clamp(1, 200)
        };
        let list_sql = format!(
            "SELECT id, title, description, source, transport, command, args_json, remote_url,
                    required_env_json, category, icon, accent_color, auth_badge, version,
                    website_url, repo_url, enabled, pinned, user_env_json, allow_network, updated_at, logo_url
             FROM mcp_catalog
             {where_sql}
             ORDER BY enabled DESC, pinned DESC, popularity ASC, title ASC
             LIMIT ? OFFSET ?"
        );

        let mut list_vals = values;
        list_vals.push(rusqlite::types::Value::Integer(limit as i64));
        list_vals.push(rusqlite::types::Value::Integer(query.offset as i64));

        let mut stmt = conn.prepare(&list_sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(list_vals.iter()), row_to_launch_spec)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?.entry);
        }

        Ok(CatalogSearchResult {
            total_catalog,
            enabled_count,
            matched,
            categories,
            items,
        })
    }

    pub fn get(&self, id: &str) -> Result<Option<McpCatalogEntry>> {
        Ok(self.get_launch_spec(id)?.map(|s| s.entry))
    }

    pub fn get_launch_spec(&self, id: &str) -> Result<Option<McpLaunchSpec>> {
        let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, title, description, source, transport, command, args_json, remote_url,
                    required_env_json, category, icon, accent_color, auth_badge, version,
                    website_url, repo_url, enabled, pinned, user_env_json, allow_network, updated_at, logo_url
             FROM mcp_catalog WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_launch_spec).optional()?)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<McpCatalogEntry> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
            let changed = conn.execute(
                "UPDATE mcp_catalog SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                params![if enabled { 1 } else { 0 }, now, id],
            )?;
            if changed == 0 {
                return Err(PezoError::NotFound(format!(
                    "MCP server '{id}' not found in catalog"
                )));
            }
        }
        self.get(id)?
            .ok_or_else(|| PezoError::NotFound(format!("MCP server '{id}' not found")))
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<McpCatalogEntry> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
            let changed = conn.execute(
                "UPDATE mcp_catalog SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                params![if pinned { 1 } else { 0 }, now, id],
            )?;
            if changed == 0 {
                return Err(PezoError::NotFound(format!(
                    "MCP server '{id}' not found in catalog"
                )));
            }
        }
        self.get(id)?
            .ok_or_else(|| PezoError::NotFound(format!("MCP server '{id}' not found")))
    }

    pub fn update_config(
        &self,
        id: &str,
        env_updates: Option<HashMap<String, String>>,
        args_override: Option<Vec<String>>,
        allow_network: Option<bool>,
    ) -> Result<McpCatalogEntry> {
        let mut spec = self
            .get_launch_spec(id)?
            .ok_or_else(|| PezoError::NotFound(format!("MCP server '{id}' not found")))?;

        if let Some(updates) = env_updates {
            for (k, v) in updates {
                if v.trim().is_empty() {
                    spec.scoped_env.remove(&k);
                } else {
                    spec.scoped_env.insert(k, v);
                }
            }
        }
        let args = args_override.unwrap_or(spec.entry.args);
        let allow_net = allow_network.unwrap_or(spec.entry.allow_network);
        let now = Utc::now().to_rfc3339();

        {
            let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
            conn.execute(
                "UPDATE mcp_catalog
                 SET user_env_json = ?1, args_json = ?2, allow_network = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![
                    serde_json::to_string(&spec.scoped_env)?,
                    serde_json::to_string(&args)?,
                    if allow_net { 1 } else { 0 },
                    now,
                    id
                ],
            )?;
        }

        self.get(id)?
            .ok_or_else(|| PezoError::NotFound(format!("MCP server '{id}' not found")))
    }

    pub fn total_count(&self) -> Result<i64> {
        let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
        Ok(conn.query_row("SELECT COUNT(*) FROM mcp_catalog", [], |r| r.get(0))?)
    }

    pub fn enabled_count(&self) -> Result<i64> {
        let conn = self.conn.lock().expect("mcp catalog mutex poisoned");
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM mcp_catalog WHERE enabled = 1",
            [],
            |r| r.get(0),
        )?)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomMcpSpec {
    pub id: String,
    pub title: String,
    pub description: String,
    pub transport: McpTransport,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub remote_url: Option<String>,
    #[serde(default)]
    pub required_env: Vec<McpEnvSpec>,
    #[serde(default = "default_custom_category")]
    pub category: String,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub allow_network: bool,
}

fn default_custom_category() -> String {
    "custom".to_string()
}

fn default_true() -> bool {
    true
}

// -----------------------------------------------------------------------------
// Curated Registry JSON (`registry/mcp_catalog.json`)
// -----------------------------------------------------------------------------

#[derive(Deserialize)]
struct CuratedRegistryFile {
    #[serde(default)]
    servers: Vec<CuratedServerItem>,
}

#[derive(Deserialize)]
struct CuratedServerItem {
    id: String,
    title: String,
    description: String,
    category: String,
    transport: String,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    remote_url: Option<String>,
    #[serde(default = "default_icon")]
    icon: String,
    #[serde(default = "default_color")]
    accent_color: String,
    #[serde(default = "default_auth")]
    auth_badge: String,
    #[serde(default)]
    logo_url: Option<String>,
    #[serde(default = "default_true")]
    allow_network: bool,
    #[serde(default)]
    required_env: Vec<McpEnvSpec>,
    version: Option<String>,
}

fn default_icon() -> String {
    "code".to_string()
}
fn default_color() -> String {
    "#3B82F6".to_string()
}
fn default_auth() -> String {
    "No Auth".to_string()
}

// -----------------------------------------------------------------------------
// Optional Upstream Official MCP Registry JSON compatibility
// -----------------------------------------------------------------------------

#[derive(Deserialize)]
struct OfficialRegistryPage {
    #[serde(default)]
    servers: Vec<OfficialEntryEnvelope>,
    metadata: Option<OfficialMetadata>,
}

#[derive(Deserialize)]
struct OfficialMetadata {
    #[serde(rename = "nextCursor")]
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct OfficialEntryEnvelope {
    server: OfficialServerObj,
}

#[derive(Deserialize)]
struct OfficialServerObj {
    name: String,
    title: Option<String>,
    #[serde(default)]
    description: String,
    version: Option<String>,
    #[serde(rename = "websiteUrl")]
    website_url: Option<String>,
    repository: Option<OfficialRepo>,
    #[serde(default)]
    remotes: Vec<OfficialRemote>,
    #[serde(default)]
    packages: Vec<OfficialPackage>,
}

#[derive(Deserialize)]
struct OfficialRepo {
    url: Option<String>,
}

#[derive(Deserialize)]
struct OfficialRemote {
    #[serde(rename = "type", default)]
    kind: String,
    url: Option<String>,
}

#[derive(Deserialize)]
struct OfficialPackage {
    #[serde(rename = "registryType", default)]
    registry_type: String,
    identifier: Option<String>,
    #[serde(rename = "runtimeHint")]
    runtime_hint: Option<String>,
    #[serde(rename = "runtimeArguments", default)]
    runtime_arguments: Vec<OfficialArg>,
    #[serde(rename = "environmentVariables", default)]
    environment_variables: Vec<OfficialEnvVar>,
}

#[derive(Deserialize)]
struct OfficialArg {
    value: Option<String>,
}

#[derive(Deserialize)]
struct OfficialEnvVar {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(rename = "isRequired", default)]
    is_required: bool,
    #[serde(rename = "isSecret", default)]
    is_secret: bool,
}

struct RegistryNormalized {
    id: String,
    title: String,
    description: String,
    transport: McpTransport,
    command: Option<String>,
    args: Vec<String>,
    remote_url: Option<String>,
    required_env: Vec<McpEnvSpec>,
    category: String,
    icon: String,
    accent_color: String,
    auth_badge: String,
    logo_url: Option<String>,
    allow_network: bool,
    version: Option<String>,
    website_url: Option<String>,
    repo_url: Option<String>,
}

impl RegistryNormalized {
    fn from_curated(c: CuratedServerItem) -> Self {
        Self {
            id: c.id,
            title: c.title,
            description: c.description,
            transport: McpTransport::from_str_lossy(&c.transport),
            command: c.command,
            args: c.args,
            remote_url: c.remote_url,
            required_env: c.required_env,
            category: c.category,
            icon: c.icon,
            accent_color: c.accent_color,
            auth_badge: c.auth_badge,
            logo_url: c.logo_url,
            allow_network: c.allow_network,
            version: c.version,
            website_url: None,
            repo_url: None,
        }
    }
}

fn normalize_official_item(env: OfficialEntryEnvelope) -> Option<RegistryNormalized> {
    let s = env.server;
    if s.name.trim().is_empty() {
        return None;
    }

    let mut transport = McpTransport::Stdio;
    let mut command: Option<String> = None;
    let mut args: Vec<String> = Vec::new();
    let mut remote_url: Option<String> = None;
    let mut required_env: Vec<McpEnvSpec> = Vec::new();

    if let Some(pkg) = s.packages.first() {
        transport = McpTransport::Stdio;
        let hint = pkg.runtime_hint.as_deref().unwrap_or("");
        let (cmd, default_prefix): (&str, Vec<String>) = match (pkg.registry_type.as_str(), hint) {
            (_, "npx") | ("npm", _) => ("npx", vec!["-y".to_string()]),
            (_, "uvx") | ("pypi", _) => ("uvx", vec![]),
            (_, "docker") | ("oci", _) => ("docker", vec!["run".into(), "-i".into(), "--rm".into()]),
            (_, other) if !other.is_empty() => (other, vec![]),
            _ => ("npx", vec!["-y".to_string()]),
        };
        command = Some(cmd.to_string());
        if pkg.runtime_arguments.is_empty() {
            args.extend(default_prefix);
        } else {
            for ra in &pkg.runtime_arguments {
                if let Some(ref v) = ra.value {
                    args.push(v.clone());
                }
            }
        }
        if let Some(ref ident) = pkg.identifier {
            args.push(ident.clone());
        }
        for ev in &pkg.environment_variables {
            required_env.push(McpEnvSpec {
                name: ev.name.clone(),
                description: ev.description.clone(),
                is_required: ev.is_required,
                is_secret: ev.is_secret,
            });
        }
    } else if let Some(rem) = s.remotes.first() {
        transport = McpTransport::from_str_lossy(&rem.kind);
        remote_url = rem.url.clone();
    } else {
        warn!(server = %s.name, "MCP registry entry has neither packages nor remotes");
    }

    let title = s
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| s.name.split('/').last().unwrap_or(&s.name).to_string());
    let (category, icon, accent_color) = infer_category_style(&s.name, &title, &s.description);
    let auth_badge = if !required_env.is_empty() {
        "Needs Token".to_string()
    } else if transport != McpTransport::Stdio {
        "OAuth".to_string()
    } else {
        "No Auth".to_string()
    };

    Some(RegistryNormalized {
        id: s.name,
        title,
        description: s.description,
        transport,
        command,
        args,
        remote_url,
        required_env,
        category,
        icon,
        accent_color,
        auth_badge,
        logo_url: None,
        allow_network: true,
        version: s.version,
        website_url: s.website_url,
        repo_url: s.repository.and_then(|r| r.url),
    })
}

fn infer_category_style(id: &str, title: &str, desc: &str) -> (String, String, String) {
    let hay = format!("{id} {title} {desc}").to_lowercase();
    if hay.contains("canva") || hay.contains("figma") || hay.contains("design") {
        ("design".into(), "design".into(), "#00C4CC".into())
    } else if hay.contains("github") || hay.contains("git") || hay.contains("code") || hay.contains("docker") {
        ("developer".into(), "code".into(), "#8B5CF6".into())
    } else if hay.contains("drive") || hay.contains("file") || hay.contains("s3") || hay.contains("storage") {
        ("storage".into(), "storage".into(), "#F59E0B".into())
    } else if hay.contains("sql") || hay.contains("postgres") || hay.contains("mongo") || hay.contains("redis") {
        ("database".into(), "db".into(), "#06B6D4".into())
    } else if hay.contains("telegram") || hay.contains("slack") || hay.contains("discord") || hay.contains("mail") {
        ("communication".into(), "chat".into(), "#26A5E4".into())
    } else if hay.contains("youtube") || hay.contains("audio") || hay.contains("video") || hay.contains("spotify") {
        ("media".into(), "media".into(), "#EF4444".into())
    } else if hay.contains("browser") || hay.contains("web") || hay.contains("search") || hay.contains("fetch") {
        ("web".into(), "web".into(), "#6366F1".into())
    } else if hay.contains("memory") || hay.contains("vector") || hay.contains("ai") {
        ("ai".into(), "ai".into(), "#A855F7".into())
    } else {
        ("productivity".into(), "productivity".into(), "#3B82F6".into())
    }
}

fn famous_popularity_rank(id: &str, title: &str, catalog_index: usize) -> i64 {
    const FAMOUS_ORDER: &[&str] = &[
        "github",
        "canva",
        "google-drive",
        "filesystem",
        "obscura-web",
        "telegram",
        "youtube",
        "notion",
        "obsidian",
        "gmail",
        "google-calendar",
        "figma",
        "slack",
        "discord",
        "whatsapp",
        "brave-search",
        "playwright",
        "sqlite",
        "postgres",
        "postgresql",
        "docker",
        "memory",
        "linear",
        "jira",
        "stripe",
        "spotify",
        "puppeteer",
        "tavily",
        "fetch",
        "miro",
        "excalidraw",
        "supabase",
        "firebase",
        "cloudflare",
        "vercel",
    ];
    let lower_id = id.trim().to_lowercase();
    if let Some(pos) = FAMOUS_ORDER.iter().position(|f| *f == lower_id) {
        return (pos + 1) as i64;
    }
    // Demote synthetic extended variants (like "Amadeus Flights Auto/Search/Sync") below the curated core
    let lower_title = title.to_lowercase();
    let is_extended_variant = lower_title.ends_with(" auto")
        || lower_title.ends_with(" search")
        || lower_title.ends_with(" sync")
        || lower_title.ends_with(" analytics")
        || lower_title.ends_with(" automation")
        || catalog_index >= 100;
    if is_extended_variant {
        600 + catalog_index as i64
    } else {
        40 + catalog_index as i64
    }
}

fn row_to_launch_spec(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpLaunchSpec> {
    let transport_str: String = row.get(4)?;
    let args_str: String = row.get(6)?;
    let req_env_str: String = row.get(8)?;
    let enabled_int: i64 = row.get(16)?;
    let pinned_int: i64 = row.get(17)?;
    let user_env_str: String = row.get(18)?;
    let allow_net_int: i64 = row.get(19)?;

    let args: Vec<String> = serde_json::from_str(&args_str).unwrap_or_default();
    let required_env: Vec<McpEnvSpec> = serde_json::from_str(&req_env_str).unwrap_or_default();
    let scoped_env: HashMap<String, String> = serde_json::from_str(&user_env_str).unwrap_or_default();
    let mut configured_env_keys: Vec<String> = scoped_env.keys().cloned().collect();
    configured_env_keys.sort();

    let entry = McpCatalogEntry {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        source: row.get(3)?,
        transport: McpTransport::from_str_lossy(&transport_str),
        command: row.get(5)?,
        args,
        remote_url: row.get(7)?,
        required_env,
        category: row.get(9)?,
        icon: row.get(10)?,
        accent_color: row.get(11)?,
        auth_badge: row.get(12)?,
        logo_url: row.get(21)?,
        version: row.get(13)?,
        website_url: row.get(14)?,
        repo_url: row.get(15)?,
        enabled: enabled_int != 0,
        pinned: pinned_int != 0,
        configured_env_keys,
        allow_network: allow_net_int != 0,
        updated_at: row.get(20)?,
    };

    Ok(McpLaunchSpec { entry, scoped_env })
}

fn percent_encode_query_val(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Json, Router};
    use serde_json::json;

    #[tokio::test]
    async fn seeds_100_curated_mcps_and_syncs_public_json_catalog() {
        let mock_registry = Router::new().route(
            "/mcp_catalog.json",
            get(|| async {
                Json(json!({
                    "schema_version": 3,
                    "servers": [
                        {
                            "id": "pezo-cloud-test",
                            "title": "Pezo Cloud Test",
                            "description": "Synced cleanly from public GitHub JSON",
                            "category": "developer",
                            "transport": "streamable_http",
                            "remote_url": "https://example.com/mcp",
                            "icon": "code",
                            "accent_color": "#10B981",
                            "auth_badge": "OAuth",
                            "logo_url": "https://www.google.com/s2/favicons?domain=github.com&sz=128",
                            "allow_network": true
                        }
                    ]
                }))
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock_registry).await.unwrap();
        });

        let catalog =
            McpCatalog::open_in_memory(format!("http://{addr}/mcp_catalog.json")).unwrap();
        assert!(catalog.total_count().unwrap() >= 1000);
        let canva = catalog.get("canva").unwrap().unwrap();
        assert!(canva.logo_url.as_deref().unwrap_or("").contains("canva.com"));
        assert!(catalog.get("youtube").unwrap().is_some());
        assert!(catalog.get("obsidian").unwrap().is_some());

        let report = catalog.sync_from_registry(1200).await.unwrap();
        assert_eq!(report.pages_fetched, 1);
        assert_eq!(report.servers_upserted, 1);

        let found = catalog
            .search(&CatalogSearchQuery {
                q: Some("pezo-cloud-test".into()),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.matched, 1);
        assert_eq!(found.items[0].accent_color, "#10B981");
        assert!(found.items[0].logo_url.is_some());
    }
}
