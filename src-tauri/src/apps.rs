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
    for app in apps {
        terminate_app(app);
    }
}

#[cfg(target_os = "macos")]
fn terminate_app(app_name: &str) {
    // 1. Exact case-insensitive process name match (e.g. "Telegram")
    let _ = Command::new("pkill").args(["-ix", app_name]).output();

    // 2. Match macOS .app bundle path (catches apps whose binary name differs from .app name)
    let pattern = format!("/{}.app/Contents/MacOS/", escape_regex(app_name));
    let _ = Command::new("pkill").args(["-if", &pattern]).output();
}

#[cfg(target_os = "windows")]
fn terminate_app(app_name: &str) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let image = format!("{}.exe", app_name);
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", &image])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

#[cfg(target_os = "linux")]
fn terminate_app(app_name: &str) {
    let _ = Command::new("pkill").args(["-ix", app_name]).output();
}

#[cfg(any(target_os = "macos", test))]
fn escape_regex(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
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
    fn escapes_regex_metacharacters() {
        assert_eq!(escape_regex("C++ App 2.0"), r"C\+\+ App 2\.0");
    }
}
