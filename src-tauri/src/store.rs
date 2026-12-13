use directories::ProjectDirs;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedConfig {
    pub blocked_domains: Vec<String>,
    #[serde(default)]
    pub blocked_apps: Vec<String>,
    pub is_blocking_enabled: bool,
    #[serde(default)]
    pub force_safe_search: bool,
    pub is_password_enabled: bool,
    pub password_salt: Option<String>,
    pub password_hash: Option<String>,
    #[serde(default)]
    pub auto_update_enabled: bool,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        Self {
            blocked_domains: Vec::new(),
            blocked_apps: Vec::new(),
            is_blocking_enabled: true,
            force_safe_search: false,
            is_password_enabled: false,
            password_salt: None,
            password_hash: None,
            auto_update_enabled: false,
        }
    }
}

/// Public snapshot sent to the frontend (never exposes password hash or salt).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicState {
    pub blocked_domains: Vec<String>,
    pub applied_domains: Vec<String>,
    pub blocked_apps: Vec<String>,
    pub applied_apps: Vec<String>,
    pub is_blocking_enabled: bool,
    pub force_safe_search: bool,
    pub applied_force_safe_search: bool,
    pub is_password_enabled: bool,
    pub is_unlocked: bool,
    pub has_pending_changes: bool,
    pub auto_update_enabled: bool,
}

pub struct BlockerStore {
    pub config: PersistedConfig,
    pub applied_domains: Vec<String>,
    pub applied_apps: Vec<String>,
    pub applied_blocking_enabled: bool,
    pub applied_force_safe_search: bool,
    pub is_unlocked: bool,
    config_path: PathBuf,
}

impl BlockerStore {
    pub fn load() -> Self {
        let config_path = Self::resolve_config_path();
        if !config_path.exists() {
            if let Some(legacy_path) = Self::resolve_legacy_config_path() {
                if legacy_path.exists() {
                    if let Some(parent) = config_path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::copy(&legacy_path, &config_path);
                }
            }
        }
        Self::load_from(config_path)
    }

    pub fn load_from(config_path: PathBuf) -> Self {
        let config = fs::read_to_string(&config_path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedConfig>(&s).ok())
            .unwrap_or_default();

        let applied_domains = config.blocked_domains.clone();
        let applied_apps = config.blocked_apps.clone();
        let applied_blocking_enabled = config.is_blocking_enabled;
        let applied_force_safe_search = config.force_safe_search;
        let is_unlocked = !config.is_password_enabled;

        Self {
            config,
            applied_domains,
            applied_apps,
            applied_blocking_enabled,
            applied_force_safe_search,
            is_unlocked,
            config_path,
        }
    }

    pub fn can_edit(&self) -> bool {
        !self.config.is_password_enabled || self.is_unlocked
    }

    /// While locked, SafeSearch can be turned ON (or toggled back off if not yet applied),
    /// but cannot be turned OFF once applied.
    pub fn can_set_force_safe_search(&self, enabled: bool) -> bool {
        if self.can_edit() || enabled {
            return true;
        }
        !self.applied_force_safe_search
    }

    /// While locked, changes are only permitted if they are strictly additive:
    /// blocking state is unchanged, SafeSearch is not weakened, and no already-applied
    /// domain or app is removed.
    pub fn can_apply(&self) -> bool {
        if self.can_edit() {
            return true;
        }
        self.config.is_blocking_enabled == self.applied_blocking_enabled
            && (self.config.force_safe_search || !self.applied_force_safe_search)
            && self
                .applied_domains
                .iter()
                .all(|d| self.config.blocked_domains.contains(d))
            && self
                .applied_apps
                .iter()
                .all(|a| self.config.blocked_apps.contains(a))
    }

    pub fn can_remove_domain(&self, domain: &str) -> bool {
        if self.can_edit() {
            return true;
        }
        !self.applied_domains.iter().any(|d| d == domain)
    }

    pub fn can_remove_app(&self, app: &str) -> bool {
        if self.can_edit() {
            return true;
        }
        !self.applied_apps.iter().any(|a| a.eq_ignore_ascii_case(app))
    }

    pub fn has_pending_hosts_changes(&self) -> bool {
        let domains_changed = self.config.blocked_domains != self.applied_domains;
        let safe_search_changed = self.config.force_safe_search != self.applied_force_safe_search;
        let toggle_affects_hosts = self.config.is_blocking_enabled != self.applied_blocking_enabled
            && (!self.config.blocked_domains.is_empty() || !self.applied_domains.is_empty());
        domains_changed || safe_search_changed || toggle_affects_hosts
    }

    pub fn has_pending_changes(&self) -> bool {
        self.config.blocked_domains != self.applied_domains
            || self.config.blocked_apps != self.applied_apps
            || self.config.is_blocking_enabled != self.applied_blocking_enabled
            || self.config.force_safe_search != self.applied_force_safe_search
    }

    pub fn mark_applied(&mut self) -> Result<(), String> {
        self.applied_domains = self.config.blocked_domains.clone();
        self.applied_apps = self.config.blocked_apps.clone();
        self.applied_blocking_enabled = self.config.is_blocking_enabled;
        self.applied_force_safe_search = self.config.force_safe_search;
        self.save()
    }

    pub fn discard_changes(&mut self) {
        self.config.blocked_domains = self.applied_domains.clone();
        self.config.blocked_apps = self.applied_apps.clone();
        self.config.is_blocking_enabled = self.applied_blocking_enabled;
        self.config.force_safe_search = self.applied_force_safe_search;
    }

    pub fn public_state(&self) -> PublicState {
        PublicState {
            blocked_domains: self.config.blocked_domains.clone(),
            applied_domains: self.applied_domains.clone(),
            blocked_apps: self.config.blocked_apps.clone(),
            applied_apps: self.applied_apps.clone(),
            is_blocking_enabled: self.config.is_blocking_enabled,
            force_safe_search: self.config.force_safe_search,
            applied_force_safe_search: self.applied_force_safe_search,
            is_password_enabled: self.config.is_password_enabled,
            is_unlocked: self.is_unlocked,
            has_pending_changes: self.has_pending_changes(),
            auto_update_enabled: self.config.auto_update_enabled,
        }
    }

    /// Saves only the last-applied blocking state alongside password and update settings,
    /// so unapplied drafts aren't mistakenly treated as applied after restart.
    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }
        let persisted = PersistedConfig {
            blocked_domains: self.applied_domains.clone(),
            blocked_apps: self.applied_apps.clone(),
            is_blocking_enabled: self.applied_blocking_enabled,
            force_safe_search: self.applied_force_safe_search,
            is_password_enabled: self.config.is_password_enabled,
            password_salt: self.config.password_salt.clone(),
            password_hash: self.config.password_hash.clone(),
            auto_update_enabled: self.config.auto_update_enabled,
        };
        let json = serde_json::to_string_pretty(&persisted)
            .map_err(|e| format!("Failed to serialize config: {}", e))?;
        fs::write(&self.config_path, json)
            .map_err(|e| format!("Failed to write config file: {}", e))
    }

    pub fn enable_password(&mut self, password: &str) -> Result<(), String> {
        if password.is_empty() {
            return Err("Password cannot be empty.".to_string());
        }
        let salt = generate_salt_hex();
        let hash = hash_password(password, &salt);
        self.config.password_salt = Some(salt);
        self.config.password_hash = Some(hash);
        self.config.is_password_enabled = true;
        self.is_unlocked = false;
        self.save()
    }

    pub fn disable_password(&mut self) -> Result<(), String> {
        if !self.is_unlocked {
            return Err("Unlock settings with your password first.".to_string());
        }
        self.config.password_salt = None;
        self.config.password_hash = None;
        self.config.is_password_enabled = false;
        self.is_unlocked = true;
        self.save()
    }

    pub fn verify_password(&self, candidate: &str) -> bool {
        match (&self.config.password_salt, &self.config.password_hash) {
            (Some(salt), Some(expected)) => hash_password(candidate, salt) == *expected,
            _ => false,
        }
    }

    pub fn unlock(&mut self, candidate: &str) -> bool {
        if self.verify_password(candidate) {
            self.is_unlocked = true;
            true
        } else {
            false
        }
    }

    pub fn lock(&mut self) {
        if self.config.is_password_enabled {
            self.is_unlocked = false;
        }
    }

    fn resolve_config_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("org", "lockbox", "Lockbox") {
            dirs.config_dir().join("config.json")
        } else {
            PathBuf::from("lockbox-config.json")
        }
    }

    fn resolve_legacy_config_path() -> Option<PathBuf> {
        ProjectDirs::from("org", "siteblocker", "SiteBlocker")
            .map(|dirs| dirs.config_dir().join("config.json"))
    }
}

fn generate_salt_hex() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn hash_password(password: &str, salt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update(b":");
    hasher.update(password.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_and_verify() {
        let salt = generate_salt_hex();
        let h1 = hash_password("secret123", &salt);
        let h2 = hash_password("secret123", &salt);
        let h3 = hash_password("wrong", &salt);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn tracks_pending_changes_and_discard() {
        let mut store = BlockerStore {
            config: PersistedConfig::default(),
            applied_domains: vec![],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: true,
            config_path: PathBuf::from("/tmp/siteblocker-unused-test.json"),
        };

        assert!(!store.has_pending_changes());
        store.config.blocked_domains.push("reddit.com".into());
        store.config.blocked_apps.push("Telegram".into());
        assert!(store.has_pending_changes());
        assert!(store.has_pending_hosts_changes());

        store.discard_changes();
        assert!(!store.has_pending_changes());
        assert!(store.config.blocked_domains.is_empty());
        assert!(store.config.blocked_apps.is_empty());
    }

    #[test]
    fn app_only_changes_do_not_require_hosts_write() {
        let mut store = BlockerStore {
            config: PersistedConfig::default(),
            applied_domains: vec![],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: true,
            config_path: PathBuf::from("/tmp/siteblocker-unused-test3.json"),
        };

        store.config.blocked_apps.push("Telegram".into());
        assert!(store.has_pending_changes());
        assert!(!store.has_pending_hosts_changes());
    }

    #[test]
    fn allows_additive_changes_only_while_locked() {
        let mut store = BlockerStore {
            config: PersistedConfig {
                blocked_domains: vec!["reddit.com".into()],
                blocked_apps: vec!["Telegram".into()],
                is_blocking_enabled: true,
                force_safe_search: false,
                is_password_enabled: true,
                password_salt: Some("salt".into()),
                password_hash: Some("hash".into()),
                auto_update_enabled: false,
            },
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec!["Telegram".into()],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: false,
            config_path: PathBuf::from("/tmp/siteblocker-unused-test2.json"),
        };

        assert!(!store.can_edit());
        assert!(!store.can_remove_domain("reddit.com"));
        assert!(!store.can_remove_app("Telegram"));

        // SafeSearch can be turned ON while locked, and applied
        assert!(store.can_set_force_safe_search(true));
        store.config.force_safe_search = true;
        assert!(store.can_apply());

        // Once applied, SafeSearch cannot be turned OFF while locked
        store.applied_force_safe_search = true;
        assert!(!store.can_set_force_safe_search(false));
        store.config.force_safe_search = false;
        assert!(!store.can_apply());
        store.config.force_safe_search = true;

        // Adding a new domain or app while locked is allowed and can be applied
        store.config.blocked_domains.push("youtube.com".into());
        store.config.blocked_apps.push("Discord".into());
        assert!(store.can_remove_domain("youtube.com"));
        assert!(store.can_remove_app("Discord"));
        assert!(store.can_apply());

        // Removing an already-applied app would not be applyable while locked
        store.config.blocked_apps.retain(|a| a != "Telegram");
        assert!(!store.can_apply());
    }
}
