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
    #[serde(default)]
    pub breaks_per_day: u32,
    #[serde(default)]
    pub break_minutes: u32,
    #[serde(default)]
    pub breaks_used_date: Option<String>,
    #[serde(default)]
    pub breaks_used: u32,
    #[serde(default)]
    pub break_active_until: Option<i64>,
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
            breaks_per_day: 0,
            break_minutes: 0,
            breaks_used_date: None,
            breaks_used: 0,
            break_active_until: None,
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
    pub breaks_per_day: u32,
    pub break_minutes: u32,
    pub breaks_used: u32,
    pub breaks_left: u32,
    pub break_active: bool,
    pub break_ends_at_ms: Option<i64>,
}

pub struct BlockerStore {
    pub config: PersistedConfig,
    pub applied_domains: Vec<String>,
    pub applied_apps: Vec<String>,
    pub applied_blocking_enabled: bool,
    pub applied_force_safe_search: bool,
    pub is_unlocked: bool,
    /// Runtime-only: whether the hosts file is currently lifted for an active
    /// (or just-ended, not yet restored) break. Recomputed on startup.
    pub break_lift_applied: bool,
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
        // If a persisted break expiry is already in the past, the hosts file may
        // still be lifted (app was closed mid-break). Flag it so the watcher
        // restores blocking on its first tick.
        let now = now_ms();
        let break_lift_applied = config
            .break_active_until
            .map(|until| until <= now)
            .unwrap_or(false);

        Self {
            config,
            applied_domains,
            applied_apps,
            applied_blocking_enabled,
            applied_force_safe_search,
            is_unlocked,
            break_lift_applied,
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

    /// Daily break windows: on-demand, password-lock users get a fixed number
    /// of short blocking-lift windows per day. Starting a break consumes one.
    pub fn is_break_active_at(&self, now: i64) -> bool {
        self.config
            .break_active_until
            .map(|until| until > now)
            .unwrap_or(false)
    }

    pub fn is_break_active(&self) -> bool {
        self.is_break_active_at(now_ms())
    }

    /// Breaks left today, accounting for the midnight rollover without mutating state.
    pub fn breaks_left(&self) -> u32 {
        if self.config.breaks_per_day == 0 {
            return 0;
        }
        let used_today = if self.config.breaks_used_date.as_deref() == Some(today_string().as_str())
        {
            self.config.breaks_used
        } else {
            0
        };
        self.config.breaks_per_day.saturating_sub(used_today)
    }

    /// Starts a break: validates, consumes one of today's uses, and returns the
    /// expiry timestamp (epoch ms). Persisted immediately so restarts can't
    /// reset the quota or fake an expiry. The caller is responsible for lifting
    /// the hosts file; `break_lift_applied` is set optimistically so the
    /// watcher doesn't race the caller, and must be reverted via
    /// `cancel_break_start` if the lift fails.
    pub fn begin_break(&mut self, now: i64) -> Result<i64, String> {
        if self.config.breaks_per_day == 0 || self.config.break_minutes == 0 {
            return Err(
                "Daily breaks aren't configured. Set them up in the Daily Breaks section."
                    .to_string(),
            );
        }
        if !self.applied_blocking_enabled {
            return Err(
                "Blocking is paused. Turn blocking on before starting a break.".to_string(),
            );
        }
        if self.is_break_active_at(now) {
            return Err("A break is already active.".to_string());
        }
        let today = today_string();
        if self.config.breaks_used_date.as_deref() != Some(today.as_str()) {
            self.config.breaks_used = 0;
            self.config.breaks_used_date = Some(today);
        }
        if self.config.breaks_used >= self.config.breaks_per_day {
            return Err("No breaks left today. Your quota resets at midnight.".to_string());
        }
        self.config.breaks_used += 1;
        let ends_at = now + self.config.break_minutes as i64 * 60_000;
        self.config.break_active_until = Some(ends_at);
        self.break_lift_applied = true;
        self.save()?;
        Ok(ends_at)
    }

    /// Reverts an optimistic `begin_break` after a failed hosts lift, so a
    /// cancelled admin prompt consumes nothing.
    pub fn cancel_break_start(&mut self) {
        self.config.breaks_used = self.config.breaks_used.saturating_sub(1);
        self.config.break_active_until = None;
        self.break_lift_applied = false;
        let _ = self.save();
    }

    /// Clears the persisted break state once blocking has been restored.
    pub fn complete_break_end(&mut self) {
        self.config.break_active_until = None;
        self.break_lift_applied = false;
        let _ = self.save();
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
        let now = now_ms();
        let break_active = self.is_break_active_at(now);
        let breaks_used = if self.config.breaks_used_date.as_deref() == Some(today_string().as_str())
        {
            self.config.breaks_used
        } else {
            0
        };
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
            breaks_per_day: self.config.breaks_per_day,
            break_minutes: self.config.break_minutes,
            breaks_used,
            breaks_left: self.breaks_left(),
            break_active,
            break_ends_at_ms: if break_active {
                self.config.break_active_until
            } else {
                None
            },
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
            breaks_per_day: self.config.breaks_per_day,
            break_minutes: self.config.break_minutes,
            breaks_used_date: self.config.breaks_used_date.clone(),
            breaks_used: self.config.breaks_used,
            break_active_until: self.config.break_active_until,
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

/// Current unix time in milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Local calendar date used for the daily break quota rollover.
fn today_string() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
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
            break_lift_applied: false,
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
            break_lift_applied: false,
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
                breaks_per_day: 0,
                break_minutes: 0,
                breaks_used_date: None,
                breaks_used: 0,
                break_active_until: None,
            },
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec!["Telegram".into()],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: false,
            break_lift_applied: false,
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

    #[test]
    fn break_quota_consumption_and_rollover() {
        let mut store = BlockerStore {
            config: PersistedConfig {
                is_password_enabled: true,
                breaks_per_day: 2,
                break_minutes: 10,
                ..PersistedConfig::default()
            },
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: true,
            is_unlocked: false,
            break_lift_applied: false,
            config_path: PathBuf::from("/tmp/lockbox-break-test.json"),
        };
        let now = now_ms();

        // Starts a break, consumes one use, and sets a future expiry.
        let ends_at = store.begin_break(now).expect("first break should start");
        assert_eq!(ends_at, now + 10 * 60_000);
        assert!(store.is_break_active_at(now));
        assert!(store.break_lift_applied);
        assert_eq!(store.breaks_left(), 1);

        // Cannot start a second break while one is active.
        assert!(store.begin_break(now + 1000).is_err());
        assert_eq!(store.breaks_left(), 1);

        // Once the break expires, the second window can be used.
        let later = ends_at + 1;
        assert!(!store.is_break_active_at(later));
        store
            .begin_break(later)
            .expect("second break should start after expiry");
        assert_eq!(store.breaks_left(), 0);

        // Quota exhausted for today.
        assert!(store.begin_break(later + 1000).is_err());
    }

    #[test]
    fn break_works_without_password_but_needs_configuration() {
        let mut store = BlockerStore {
            config: PersistedConfig::default(),
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: true,
            break_lift_applied: false,
            config_path: PathBuf::from("/tmp/lockbox-break-test2.json"),
        };

        // Unconfigured by default: starting fails and consumes nothing.
        assert!(store.begin_break(now_ms()).is_err());
        assert_eq!(store.breaks_left(), 0);

        // No password needed: once configured, breaks work standalone.
        store.config.breaks_per_day = 3;
        store.config.break_minutes = 10;
        store
            .begin_break(now_ms())
            .expect("break should work without password protection");
        assert_eq!(store.breaks_left(), 2);
    }

    #[test]
    fn break_cannot_start_while_blocking_is_paused() {
        let mut store = BlockerStore {
            config: PersistedConfig {
                breaks_per_day: 2,
                break_minutes: 10,
                ..PersistedConfig::default()
            },
            applied_domains: vec![],
            applied_apps: vec![],
            applied_blocking_enabled: false,
            applied_force_safe_search: false,
            is_unlocked: true,
            break_lift_applied: false,
            config_path: PathBuf::from("/tmp/lockbox-break-test5.json"),
        };

        // A break is meaningless while blocking is paused; it must not
        // silently consume one of today's windows.
        assert!(store.begin_break(now_ms()).is_err());
        assert!(!store.is_break_active());
        assert_eq!(store.breaks_left(), 2);
    }

    #[test]
    fn cancel_break_start_refunds_the_use() {
        let mut store = BlockerStore {
            config: PersistedConfig {
                is_password_enabled: true,
                breaks_per_day: 1,
                break_minutes: 10,
                ..PersistedConfig::default()
            },
            applied_domains: vec![],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: false,
            break_lift_applied: false,
            config_path: PathBuf::from("/tmp/lockbox-break-test3.json"),
        };

        store.begin_break(now_ms()).expect("break should start");
        assert_eq!(store.breaks_left(), 0);

        store.cancel_break_start();
        assert!(!store.is_break_active());
        assert!(!store.break_lift_applied);
        assert_eq!(store.breaks_left(), 1);
        assert!(store.begin_break(now_ms()).is_ok());
    }

    #[test]
    fn break_state_persists_across_reload() {
        let path = PathBuf::from("/tmp/lockbox-break-test4.json");
        let _ = std::fs::remove_file(&path);

        let mut store = BlockerStore {
            config: PersistedConfig {
                is_password_enabled: true,
                breaks_per_day: 2,
                break_minutes: 10,
                ..PersistedConfig::default()
            },
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: false,
            break_lift_applied: false,
            config_path: path.clone(),
        };
        let ends_at = store.begin_break(now_ms()).expect("break should start");

        // Reload: the active break survives, so a restart can't reset the quota.
        let reloaded = BlockerStore::load_from(path.clone());
        assert!(reloaded.is_break_active());
        assert!(!reloaded.break_lift_applied);
        assert_eq!(reloaded.config.break_active_until, Some(ends_at));
        assert_eq!(reloaded.breaks_left(), 1);

        // An expiry already in the past is flagged so blocking gets restored.
        let now = now_ms();
        let expired = BlockerStore {
            config: PersistedConfig {
                is_password_enabled: true,
                breaks_per_day: 2,
                break_minutes: 10,
                breaks_used_date: Some("2000-01-01".into()),
                breaks_used: 1,
                break_active_until: Some(now - 1000),
                ..PersistedConfig::default()
            },
            applied_domains: vec!["reddit.com".into()],
            applied_apps: vec![],
            applied_blocking_enabled: true,
            applied_force_safe_search: false,
            is_unlocked: false,
            break_lift_applied: false,
            config_path: path.clone(),
        };
        expired.save().expect("save should work");
        let recovered = BlockerStore::load_from(path);
        assert!(!recovered.is_break_active());
        assert!(
            recovered.break_lift_applied,
            "expired break must be restored by the watcher"
        );
    }
}
