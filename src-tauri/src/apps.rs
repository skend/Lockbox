use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// Normalizes a user-supplied application name or path into a safe canonical name.
/// Examples:
/// - "/Applications/Telegram.app" -> Some("Telegram")
/// - "Telegram.app"               -> Some("Telegram")
/// - "Discord.exe"                -> Some("Discord")
/// - "SiteBlocker"                -> None (cannot block self)
pub fn normalize_app_name(raw: &str) -> Option<String> {
    let mut text = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if text.is_empty() {
        return None;
    }

    // Take the final path component if a full path was pasted
    if let Some(pos) = text.rfind(['/', '\\']) {
        text = &text[pos + 1..];
    }

    // Strip common platform bundle/executable extensions (case-insensitive)
    let lower = text.to_ascii_lowercase();
    let stripped = if lower.ends_with(".app") {
        &text[..text.len() - 4]
    } else if lower.ends_with(".exe") {
        &text[..text.len() - 4]
    } else {
        text
    };

    let cleaned = stripped.trim();
    if cleaned.is_empty() {
        return None;
    }

    let cleaned_lower = cleaned.to_ascii_lowercase();
    if cleaned_lower == "siteblocker" {
        return None;
    }

    let valid = cleaned.chars().all(|c| {
        c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_' || c == '.' || c == '+'
    });
    if !valid {
        return None;
    }

    Some(cleaned.to_string())
}

/// Terminates all matching running processes for every app in the list.
pub fn terminate_all(apps: &[String]) {
    if apps.is_empty() {
        return;
    }
    #[cfg(unix)]
    terminate_all_unix(apps);

    #[cfg(target_os = "windows")]
    for app in apps {
        terminate_app_windows(app);
    }
}

/// Checks whether a process command line matches a blocked app name.
/// Matches either:
/// - macOS `.app` bundle path: `/<app>.app/Contents/MacOS/...` (case-insensitive)
/// - Exact executable basename of argv[0]: e.g. `/usr/bin/telegram` or `Telegram`
#[cfg(any(unix, test))]
pub fn command_matches_app(args: &str, app_name: &str) -> bool {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower_args = trimmed.to_ascii_lowercase();
    let lower_app = app_name.to_ascii_lowercase();

    // 1. macOS .app bundle path match (handles spaces in app names like "Google Chrome.app")
    let bundle_marker = format!("/{}.app/contents/macos/", lower_app);
    if lower_args.contains(&bundle_marker) {
        return true;
    }

    // 2. Exact basename match on argv[0] (first whitespace-separated token)
    if let Some(first_token) = lower_args.split_whitespace().next() {
        let basename = first_token.rsplit('/').next().unwrap_or(first_token);
        if basename == lower_app {
            return true;
        }
    }

    false
}

#[cfg(unix)]
fn terminate_all_unix(apps: &[String]) {
    let output = match Command::new("ps").args(["-ax", "-o", "pid=,args="]).output() {
        Ok(out) if out.status.success() => out,
        _ => return,
    };

    let my_pid = std::process::id();
    let stdout = String::from_utf8_lossy(&output.stdout);

    for line in stdout.lines() {
        let trimmed = line.trim_start();
        let Some((pid_str, args)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        if apps.iter().any(|app| command_matches_app(args, app)) {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
        }
    }
}

#[cfg(target_os = "windows")]
fn terminate_app_windows(app_name: &str) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let image = format!("{}.exe", app_name);
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", &image])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_app_names_and_paths() {
        assert_eq!(
            normalize_app_name("/Applications/Telegram.app"),
            Some("Telegram".into())
        );
        assert_eq!(normalize_app_name("Telegram.app"), Some("Telegram".into()));
        assert_eq!(normalize_app_name("Discord.exe"), Some("Discord".into()));
        assert_eq!(
            normalize_app_name("  Google Chrome  "),
            Some("Google Chrome".into())
        );
        assert_eq!(normalize_app_name("SiteBlocker"), None);
        assert_eq!(normalize_app_name("siteblocker.app"), None);
        assert_eq!(normalize_app_name(""), None);
        assert_eq!(normalize_app_name("bad;rm -rf /"), None);
    }

    #[test]
    fn matches_bundle_and_binary_names() {
        assert!(command_matches_app(
            "/Applications/Telegram.app/Contents/MacOS/Telegram",
            "Telegram"
        ));
        assert!(command_matches_app(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --flag",
            "Google Chrome"
        ));
        assert!(command_matches_app("/usr/bin/telegram --minimized", "Telegram"));
        assert!(!command_matches_app("/usr/bin/vim telegram-notes.txt", "Telegram"));
    }
}
