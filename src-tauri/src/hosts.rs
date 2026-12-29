use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const START_MARKER: &str = "# >>> Lockbox START";
const END_MARKER: &str = "# <<< Lockbox END";
const LEGACY_START_MARKER: &str = "# >>> SiteBlocker START";
const LEGACY_END_MARKER: &str = "# <<< SiteBlocker END";

// Google's official SafeSearch VIP (forcesafesearch.google.com)
const GOOGLE_SAFESEARCH_IPV4: &str = "216.239.38.120";
const GOOGLE_SAFESEARCH_IPV6: &str = "2001:4860:4802:32::78";
const GOOGLE_SAFESEARCH_DOMAINS: &[&str] = &[
    "google.com",
    "google.co.uk",
    "google.ca",
    "google.com.au",
    "google.de",
    "google.fr",
    "google.es",
    "google.it",
    "google.nl",
    "google.co.in",
    "google.co.jp",
    "google.com.br",
    "google.ie",
    "google.co.nz",
];

/// Returns the platform-specific hosts file path.
pub fn hosts_file_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"C:\Windows\System32\drivers\etc\hosts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/etc/hosts")
    }
}

/// Normalizes a user-supplied URL or hostname into a canonical lowercase domain.
/// Examples:
/// - "https://www.reddit.com/r/all" -> Some("reddit.com")
/// - "YOUTUBE.COM/watch?v=123"      -> Some("youtube.com")
/// - "old.reddit.com"               -> Some("old.reddit.com")
/// - "localhost"                    -> None
pub fn normalize_domain(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }

    // Strip scheme if present (e.g. "https://")
    if let Some(pos) = text.find("://") {
        text = text[pos + 3..].to_string();
    }

    // Strip path, query, fragment
    if let Some(pos) = text.find(|c| c == '/' || c == '?' || c == '#') {
        text.truncate(pos);
    }

    // Strip credentials if present (user:pass@host)
    if let Some(pos) = text.rfind('@') {
        text = text[pos + 1..].to_string();
    }

    // Strip port if present
    if let Some(pos) = text.rfind(':') {
        text.truncate(pos);
    }

    text = text.trim_matches('.').to_string();

    if let Some(stripped) = text.strip_prefix("www.") {
        if stripped.contains('.') {
            text = stripped.to_string();
        }
    }

    if !text.contains('.') || text == "localhost" || text.contains("..") {
        return None;
    }

    let valid = text
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    if !valid {
        return None;
    }

    Some(text)
}

fn expanded_hosts(domain: &str) -> Vec<String> {
    if let Some(bare) = domain.strip_prefix("www.") {
        if bare.contains('.') {
            return vec![bare.to_string(), domain.to_string()];
        }
        return vec![domain.to_string()];
    }
    vec![domain.to_string(), format!("www.{}", domain)]
}

/// Builds the updated hosts file content while preserving all user/OS entries outside
/// Lockbox's marker block (also cleaning any legacy SiteBlocker marker block).
pub fn build_hosts_content(
    existing: &str,
    domains: &[String],
    enabled: bool,
    force_safe_search: bool,
) -> String {
    let line_ending = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let mut cleaned: Vec<String> = Vec::new();
    let mut inside_block = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed == START_MARKER || trimmed == LEGACY_START_MARKER {
            inside_block = true;
            continue;
        }
        if trimmed == END_MARKER || trimmed == LEGACY_END_MARKER {
            inside_block = false;
            continue;
        }
        if !inside_block {
            cleaned.push(line.to_string());
        }
    }

    while cleaned.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        cleaned.pop();
    }

    let has_blocked_domains = enabled && !domains.is_empty();
    if has_blocked_domains || force_safe_search {
        if !cleaned.is_empty() {
            cleaned.push(String::new());
        }
        cleaned.push(START_MARKER.to_string());
        let mut seen = HashSet::new();

        if has_blocked_domains {
            for domain in domains {
                for host in expanded_hosts(domain) {
                    if seen.insert(host.clone()) {
                        cleaned.push(format!("0.0.0.0 {}", host));
                        cleaned.push(format!("::0 {}", host));
                    }
                }
            }
        }

        if force_safe_search {
            for domain in GOOGLE_SAFESEARCH_DOMAINS {
                for host in expanded_hosts(domain) {
                    if seen.insert(host.clone()) {
                        cleaned.push(format!("{} {}", GOOGLE_SAFESEARCH_IPV4, host));
                        cleaned.push(format!("{} {}", GOOGLE_SAFESEARCH_IPV6, host));
                    }
                }
            }
        }

        cleaned.push(END_MARKER.to_string());
    }

    let mut out = cleaned.join(line_ending);
    out.push_str(line_ending);
    out
}

/// Writes the updated hosts file using native OS privilege elevation and flushes DNS.
///
/// On macOS, a one-time-installed privileged helper daemon is preferred: the
/// app sends the update over a local socket with no admin prompt. Only when
/// the helper is unavailable does this fall back to per-op elevation, and that
/// fallback also (re)installs the helper — so the admin prompt is needed just
/// once, not on every change.
pub fn apply_hosts(
    domains: &[String],
    enabled: bool,
    force_safe_search: bool,
) -> Result<(), String> {
    let hosts_path = hosts_file_path();
    let existing = fs::read_to_string(&hosts_path).unwrap_or_default();
    let updated = build_hosts_content(&existing, domains, enabled, force_safe_search);

    #[cfg(target_os = "macos")]
    {
        if crate::helper::try_write_hosts_via_helper(&updated).is_ok() {
            return Ok(());
        }
        let temp_file = std::env::temp_dir().join(format!(
            "lockbox-hosts-{}.tmp",
            rand::random::<u64>()
        ));
        fs::write(&temp_file, &updated)
            .map_err(|e| format!("Failed to write temporary hosts file: {}", e))?;
        let result = apply_privileged(&temp_file, &hosts_path);
        let _ = fs::remove_file(&temp_file);
        return result;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let temp_file = std::env::temp_dir().join(format!(
            "lockbox-hosts-{}.tmp",
            rand::random::<u64>()
        ));
        fs::write(&temp_file, updated)
            .map_err(|e| format!("Failed to write temporary hosts file: {}", e))?;

        let result = apply_privileged(&temp_file, &hosts_path);
        let _ = fs::remove_file(&temp_file);
        result
    }
}

#[cfg(target_os = "macos")]
fn apply_privileged(temp_file: &PathBuf, hosts_path: &PathBuf) -> Result<(), String> {
    // The elevated run doubles as the one-time helper install/refresh: it
    // copies this binary to /Library/PrivilegedHelperTools and bootstraps the
    // LaunchDaemon, then performs the requested hosts update.
    let shell_cmd = crate::helper::elevated_install_and_write_script(
        &temp_file.to_string_lossy(),
        &hosts_path.to_string_lossy(),
    );
    let applescript = format!(
        "do shell script \"{}\" with administrator privileges",
        applescript_escape(&shell_cmd)
    );

    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&applescript)
        .output()
        .map_err(|e| format!("Failed to launch macOS privilege prompt: {}", e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.to_lowercase().contains("user canceled") || stderr.contains("-128") {
            Err("Administrator authentication was cancelled. No changes were made.".to_string())
        } else {
            Err(format!("Failed to update /etc/hosts: {}", stderr))
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_privileged(temp_file: &PathBuf, hosts_path: &PathBuf) -> Result<(), String> {
    let temp_str = temp_file.to_string_lossy().replace('\'', "''");
    let hosts_str = hosts_path.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "$p = Start-Process cmd -Verb RunAs -PassThru -Wait -WindowStyle Hidden -ArgumentList '/c copy /Y \"{}\" \"{}\" && ipconfig /flushdns'; exit $p.ExitCode",
        temp_str, hosts_str
    );

    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps_cmd])
        .output()
        .map_err(|e| format!("Failed to launch Windows UAC prompt: {}", e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.to_lowercase().contains("canceled") || stderr.to_lowercase().contains("cancelled")
        {
            Err("Administrator authentication was cancelled. No changes were made.".to_string())
        } else {
            Err(format!("Failed to update hosts file: {}", stderr))
        }
    }
}

#[cfg(target_os = "linux")]
fn apply_privileged(temp_file: &PathBuf, hosts_path: &PathBuf) -> Result<(), String> {
    let temp_str = shell_escape(&temp_file.to_string_lossy());
    let hosts_str = shell_escape(&hosts_path.to_string_lossy());
    let shell_cmd = format!(
        "cp {} {} && chmod 644 {} && (resolvectl flush-caches 2>/dev/null || systemd-resolve --flush-caches 2>/dev/null || true)",
        temp_str, hosts_str, hosts_str
    );

    let output = Command::new("pkexec")
        .args(["sh", "-c", &shell_cmd])
        .output()
        .map_err(|e| format!("Failed to launch pkexec privilege prompt: {}", e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if output.status.code() == Some(126) || output.status.code() == Some(127) {
            Err("Administrator authentication was cancelled. No changes were made.".to_string())
        } else {
            Err(format!("Failed to update /etc/hosts: {}", stderr))
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn shell_escape(val: &str) -> String {
    format!("'{}'", val.replace('\'', "'\\''"))
}

#[cfg(target_os = "macos")]
fn applescript_escape(val: &str) -> String {
    val.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_urls_and_domains() {
        assert_eq!(
            normalize_domain("https://www.reddit.com/r/rust"),
            Some("reddit.com".into())
        );
        assert_eq!(
            normalize_domain("YOUTUBE.COM/watch?v=123"),
            Some("youtube.com".into())
        );
        assert_eq!(
            normalize_domain("  old.reddit.com  "),
            Some("old.reddit.com".into())
        );
        assert_eq!(normalize_domain("localhost"), None);
        assert_eq!(normalize_domain("not a url"), None);
        assert_eq!(normalize_domain(""), None);
    }

    #[test]
    fn builds_and_removes_hosts_block_cleanly() {
        let existing = "127.0.0.1 localhost\n::1 localhost\n";
        let domains = vec!["reddit.com".to_string()];

        let blocked = build_hosts_content(existing, &domains, true, false);
        assert!(blocked.contains("127.0.0.1 localhost"));
        assert!(blocked.contains("0.0.0.0 reddit.com"));
        assert!(blocked.contains("::0 reddit.com"));
        assert!(blocked.contains("0.0.0.0 www.reddit.com"));
        assert!(blocked.contains("::0 www.reddit.com"));
        assert!(!blocked.contains(GOOGLE_SAFESEARCH_IPV4));

        let with_safe = build_hosts_content(&blocked, &domains, true, true);
        assert!(with_safe.contains("216.239.38.120 google.com"));
        assert!(with_safe.contains("2001:4860:4802:32::78 www.google.com"));

        let unblocked = build_hosts_content(&with_safe, &domains, false, false);
        assert!(!unblocked.contains("reddit.com"));
        assert!(!unblocked.contains("google.com"));
        assert!(unblocked.contains("127.0.0.1 localhost"));
    }
}
