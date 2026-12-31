use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// Portable state snapshot saved to `state.json` after every checkpoint so
/// Laptop, Mobile (Android), and Cloud failover can resume seamlessly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableState {
    pub schema_version: u32,
    pub agent_version: String,
    pub updated_at: String,
    pub active_task_id: Option<String>,
    pub active_task_status: Option<String>,
    pub last_checkpoint_id: Option<String>,
    pub last_step_index: Option<i64>,
    pub pending_approval_id: Option<String>,
    pub last_summary: Option<String>,
}

impl Default for PortableState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
            updated_at: Utc::now().to_rfc3339(),
            active_task_id: None,
            active_task_status: None,
            last_checkpoint_id: None,
            last_step_index: None,
            pending_approval_id: None,
            last_summary: None,
        }
    }
}

/// Manages atomic read/write of `state.json`.
#[derive(Debug, Clone)]
pub struct StateStore {
    path: PathBuf,
}

impl StateStore {
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<PortableState> {
        if !self.path.exists() {
            return Ok(PortableState::default());
        }
        let raw = std::fs::read_to_string(&self.path)?;
        let parsed: PortableState = serde_json::from_str(&raw)?;
        Ok(parsed)
    }

    /// Atomically writes `state.json` via a sibling temp file + rename.
    pub fn save(&self, state: &PortableState) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut copy = state.clone();
        copy.updated_at = Utc::now().to_rfc3339();
        let json = serde_json::to_string_pretty(&copy)?;
        let tmp_path = self.path.with_extension("json.tmp");
        std::fs::write(&tmp_path, json)?;
        std::fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}
