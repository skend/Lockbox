use lockbox_lib::{apps, hosts, store::BlockerStore};
use std::fs;
use std::path::PathBuf;

fn unique_temp_path(prefix: &str, ext: &str) -> PathBuf {
    let id = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    std::env::temp_dir().join(format!("{}_{}_{}{}", prefix, id, nanos, ext))
}

#[test]
fn e2e_persistence_and_lock_lifecycle() {
    let config_path = unique_temp_path("siteblocker_e2e_cfg", ".json");
    let _ = fs::remove_file(&config_path);

    // 1. Fresh load, add website + app, apply
    let mut store = BlockerStore::load_from(config_path.clone());
    assert!(!store.has_pending_changes());

    let domain = hosts::normalize_domain("https://www.reddit.com/r/all").unwrap();
    let app = apps::normalize_app_name("/Applications/Telegram.app").unwrap();
    store.config.blocked_domains.push(domain);
    store.config.blocked_apps.push(app);
    assert!(store.has_pending_changes());
    assert!(store.has_pending_hosts_changes());

    store.mark_applied().expect("mark_applied should succeed");
    assert!(!store.has_pending_changes());

    // 2. Reload from disk and enable password protection
    let mut store = BlockerStore::load_from(config_path.clone());
    assert_eq!(store.applied_domains, vec!["reddit.com"]);
    assert_eq!(store.applied_apps, vec!["Telegram"]);
    assert!(store.is_unlocked);

    store
        .enable_password("my-secret")
        .expect("enable_password should succeed");
    assert!(!store.is_unlocked);
    assert!(!store.can_edit());

    // 3. Reload from disk: app must start locked
    let mut store = BlockerStore::load_from(config_path.clone());
    assert!(store.config.is_password_enabled);
    assert!(!store.is_unlocked);
    assert!(!store.can_edit());
    assert!(!store.can_remove_domain("reddit.com"));
    assert!(!store.can_remove_app("Telegram"));

    // 4. While locked: adding new items and applying is allowed
    store
        .config
        .blocked_domains
        .push(hosts::normalize_domain("youtube.com").unwrap());
    store
        .config
        .blocked_apps
        .push(apps::normalize_app_name("Discord.app").unwrap());
    assert!(store.can_remove_domain("youtube.com"));
    assert!(store.can_remove_app("Discord"));
    assert!(store.can_apply());
    store
        .mark_applied()
        .expect("additive apply while locked should succeed");

    // 5. Wrong password fails, right password unlocks
    assert!(!store.unlock("wrong-password"));
    assert!(!store.is_unlocked);
    assert!(store.unlock("my-secret"));
    assert!(store.is_unlocked);
    assert!(store.can_edit());

    // 6. Unlocked: can remove items, pause blocking, and disable password
    store.config.blocked_domains.retain(|d| d != "reddit.com");
    store.config.blocked_apps.retain(|a| a != "Telegram");
    store.config.is_blocking_enabled = false;
    store.mark_applied().expect("apply after unlock should succeed");
    store
        .disable_password()
        .expect("disable_password should succeed");

    let reloaded = BlockerStore::load_from(config_path.clone());
    assert!(!reloaded.config.is_password_enabled);
    assert!(reloaded.is_unlocked);
    assert!(!reloaded.applied_blocking_enabled);
    assert_eq!(reloaded.applied_domains, vec!["youtube.com"]);
    assert_eq!(reloaded.applied_apps, vec!["Discord"]);

    let _ = fs::remove_file(&config_path);
}

#[test]
fn e2e_hosts_file_roundtrip() {
    let hosts_path = unique_temp_path("siteblocker_e2e_hosts", ".txt");
    let original = "127.0.0.1 localhost\n::1 localhost\n10.0.0.5 myserver.local\n";
    fs::write(&hosts_path, original).unwrap();

    let domains = vec![
        hosts::normalize_domain("https://www.youtube.com/watch?v=123").unwrap(),
        hosts::normalize_domain("reddit.com").unwrap(),
    ];

    let existing = fs::read_to_string(&hosts_path).unwrap();
    let blocked = hosts::build_hosts_content(&existing, &domains, true, true);
    fs::write(&hosts_path, &blocked).unwrap();

    let on_disk = fs::read_to_string(&hosts_path).unwrap();
    assert!(on_disk.contains("10.0.0.5 myserver.local"));
    assert!(on_disk.contains("0.0.0.0 youtube.com"));
    assert!(on_disk.contains("::0 youtube.com"));
    assert!(on_disk.contains("0.0.0.0 www.youtube.com"));
    assert!(on_disk.contains("0.0.0.0 reddit.com"));
    assert!(on_disk.contains("216.239.38.120 google.com"));
    assert!(on_disk.contains("2001:4860:4802:32::78 www.google.com"));

    // Disable blocking and SafeSearch, verify original entries remain intact
    let unblocked = hosts::build_hosts_content(&on_disk, &domains, false, false);
    fs::write(&hosts_path, &unblocked).unwrap();

    let cleaned = fs::read_to_string(&hosts_path).unwrap();
    assert!(cleaned.contains("10.0.0.5 myserver.local"));
    assert!(!cleaned.contains("youtube.com"));
    assert!(!cleaned.contains("reddit.com"));
    assert!(!cleaned.contains("google.com"));

    let _ = fs::remove_file(&hosts_path);
}

#[cfg(unix)]
#[test]
fn e2e_real_process_termination() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    let short_name = format!("sb_e2e_{}", std::process::id() % 100_000);
    let bundle_dir = std::env::temp_dir().join(format!("{}.app", short_name));
    let macos_dir = bundle_dir.join("Contents").join("MacOS");
    let _ = fs::remove_dir_all(&bundle_dir);
    fs::create_dir_all(&macos_dir).expect("failed to create temp bundle dir");

    // Use a tiny shell script (not a symlink to /bin/sleep, since Ubuntu's uutils
    // coreutils rejects mismatched argv[0] names).
    let dummy_bin = macos_dir.join(&short_name);
    fs::write(&dummy_bin, "#!/bin/sh\nsleep 30\n").expect("failed to write dummy script");
    fs::set_permissions(&dummy_bin, fs::Permissions::from_mode(0o755))
        .expect("failed to chmod dummy script");

    let mut child = Command::new(&dummy_bin)
        .spawn()
        .expect("failed to spawn dummy process");

    std::thread::sleep(Duration::from_millis(100));
    assert!(
        child.try_wait().unwrap().is_none(),
        "dummy process should still be running"
    );

    // Terminate via Lockbox's real app blocker
    apps::terminate_all(&[short_name]);

    // Wait up to 2 seconds for termination
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut exited = false;
    while Instant::now() < deadline {
        if child.try_wait().unwrap().is_some() {
            exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = fs::remove_dir_all(&bundle_dir);

    assert!(exited, "apps::terminate_all should terminate the dummy process");
}
