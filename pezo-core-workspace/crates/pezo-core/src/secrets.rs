use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{PezoError, Result};

/// Allowlisted secret & integration keys that may be synced securely from localhost UI / Android Keystore.
pub const ALLOWED_SECRET_KEYS: &[&str] = &[
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "NVIDIA_API_KEY",
    "GROQ_API_KEY",
    "XAI_API_KEY",
    "CUSTOM_API_KEY",
    "CUSTOM_BASE_URL",
    "GITHUB_TOKEN",
    "CANVA_ACCESS_TOKEN",
    "TELEGRAM_BOT_TOKEN",
    "TELEGRAM_CHAT_ID",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyStatusEntry {
    pub name: String,
    pub configured: bool,
    pub is_secret: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyVaultStatus {
    pub env_file_exists: bool,
    pub keys: Vec<KeyStatusEntry>,
}

/// Manages secure `.env` persistence (`0600` on Unix) without ever exposing raw secret values over HTTP.
#[derive(Debug, Clone)]
pub struct SecretVault {
    env_path: PathBuf,
}

impl SecretVault {
    pub fn new(env_path: PathBuf) -> Self {
        Self { env_path }
    }

    pub fn env_path(&self) -> &Path {
        &self.env_path
    }

    /// Returns ONLY boolean `configured` status for each allowlisted key — NEVER raw values.
    pub fn status(&self) -> KeyVaultStatus {
        let file_map = read_env_map(&self.env_path);
        let keys = ALLOWED_SECRET_KEYS
            .iter()
            .map(|&name| {
                let in_proc = std::env::var(name)
                    .ok()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
                let in_file = file_map
                    .get(name)
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
                KeyStatusEntry {
                    name: name.to_string(),
                    configured: in_proc || in_file,
                    is_secret: !matches!(name, "TELEGRAM_CHAT_ID" | "CUSTOM_BASE_URL"),
                }
            })
            .collect();

        KeyVaultStatus {
            env_file_exists: self.env_path.is_file(),
            keys,
        }
    }

    /// Updates allowlisted keys atomically in `.env` (chmod 0600 on Unix) and in process env.
    /// Empty string clears a key. Non-allowlisted keys are rejected.
    pub fn update_keys(&self, updates: &HashMap<String, String>) -> Result<KeyVaultStatus> {
        for key in updates.keys() {
            if !ALLOWED_SECRET_KEYS.contains(&key.as_str()) {
                return Err(PezoError::SafetyRejected(format!(
                    "key '{key}' is not in ALLOWED_SECRET_KEYS"
                )));
            }
        }

        let mut lines: Vec<String> = if self.env_path.is_file() {
            std::fs::read_to_string(&self.env_path)?
                .lines()
                .map(String::from)
                .collect()
        } else {
            vec![
                "# Pezo local secrets (managed securely; gitignored, chmod 600)".to_string(),
            ]
        };

        for (key, raw_val) in updates {
            let val = raw_val.trim();
            if val.contains('\n') || val.contains('\r') {
                return Err(PezoError::Config(format!(
                    "key '{key}' contains invalid newline characters"
                )));
            }

            let prefix = format!("{key}=");
            lines.retain(|l| !l.trim_start().starts_with(&prefix));

            if val.is_empty() {
                std::env::remove_var(key);
            } else {
                lines.push(format!("{key}={val}"));
                std::env::set_var(key, val);
            }
        }

        if let Some(parent) = self.env_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut content = lines.join("\n");
        content.push('\n');

        let tmp = self.env_path.with_extension("env.tmp");
        std::fs::write(&tmp, content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &self.env_path)?;

        Ok(self.status())
    }
}

/// Computes lowercase hex SHA-256 checksum for portable state/brain sync verification.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn read_env_map(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn saves_only_allowlisted_keys_with_600_perms_and_never_exposes_values() {
        let dir = tempdir().unwrap();
        let env_path = dir.path().join(".env");
        let vault = SecretVault::new(env_path.clone());

        let mut bad = HashMap::new();
        bad.insert("PATH".into(), "/evil".into());
        assert!(matches!(
            vault.update_keys(&bad),
            Err(PezoError::SafetyRejected(_))
        ));

        let mut good = HashMap::new();
        good.insert("TELEGRAM_CHAT_ID".into(), "123456789".into());
        let status = vault.update_keys(&good).unwrap();
        assert!(status.env_file_exists);
        let tg_entry = status
            .keys
            .iter()
            .find(|k| k.name == "TELEGRAM_CHAT_ID")
            .unwrap();
        assert!(tg_entry.configured);

        // Verify JSON serialization contains no secret value
        let serialized = serde_json::to_string(&status).unwrap();
        assert!(!serialized.contains("123456789"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&env_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Clean up process env
        std::env::remove_var("TELEGRAM_CHAT_ID");
    }
}
