pub mod apps;
#[cfg(target_os = "macos")]
pub mod helper;
pub mod hosts;
pub mod store;

use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::{BlockerStore, PublicState};
#[cfg(target_os = "macos")]
use tauri::Manager;
use tauri::State;

struct AppState(Arc<Mutex<BlockerStore>>);

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> Result<PublicState, String> {
    let store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    Ok(store.public_state())
}

#[tauri::command]
fn add_domain(raw_input: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    let domain = hosts::normalize_domain(&raw_input)
        .ok_or_else(|| "Enter a valid domain or URL (e.g. youtube.com).".to_string())?;
    if store.config.blocked_domains.contains(&domain) {
        return Err(format!("{} is already in your list.", domain));
    }
    store.config.blocked_domains.push(domain);
    store.config.blocked_domains.sort();
    Ok(store.public_state())
}

#[tauri::command]
fn remove_domain(domain: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_remove_domain(&domain) {
        return Err(
            "Settings are locked. Unlock with your password to remove blocked sites.".to_string(),
        );
    }
    store.config.blocked_domains.retain(|d| d != &domain);
    Ok(store.public_state())
}

#[tauri::command]
fn add_app(raw_input: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    let app = apps::normalize_app_name(&raw_input)
        .ok_or_else(|| "Enter a valid app name (e.g. Telegram, Discord, Slack).".to_string())?;
    if store
        .config
        .blocked_apps
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&app))
    {
        return Err(format!("{} is already in your blocked apps list.", app));
    }
    store.config.blocked_apps.push(app);
    store
        .config
        .blocked_apps
        .sort_by_key(|a| a.to_ascii_lowercase());
    Ok(store.public_state())
}

#[tauri::command]
fn remove_app(app: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_remove_app(&app) {
        return Err(
            "Settings are locked. Unlock with your password to remove blocked apps.".to_string(),
        );
    }
    store
        .config
        .blocked_apps
        .retain(|a| !a.eq_ignore_ascii_case(&app));
    Ok(store.public_state())
}

#[tauri::command]
fn set_blocking_enabled(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_edit() {
        return Err("Settings are locked. Unlock with your password first.".to_string());
    }
    store.config.is_blocking_enabled = enabled;
    Ok(store.public_state())
}

#[tauri::command]
fn set_force_safe_search(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_set_force_safe_search(enabled) {
        return Err(
            "Settings are locked. Unlock with your password to turn off SafeSearch.".to_string(),
        );
    }
    store.config.force_safe_search = enabled;
    Ok(store.public_state())
}

#[tauri::command]
async fn apply_changes(state: State<'_, AppState>) -> Result<PublicState, String> {
    let (domains, apps_list, enabled, force_safe_search, needs_hosts_write) = {
        let store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
        if store.is_break_active() {
            return Err(
                "A break is active. Wait for it to end before applying changes.".to_string(),
            );
        }
        if !store.can_apply() {
            return Err("Settings are locked. Unlock with your password first.".to_string());
        }
        (
            store.config.blocked_domains.clone(),
            store.config.blocked_apps.clone(),
            store.config.is_blocking_enabled,
            store.config.force_safe_search,
            store.has_pending_hosts_changes(),
        )
    };

    if needs_hosts_write {
        tauri::async_runtime::spawn_blocking(move || {
            hosts::apply_hosts(&domains, enabled, force_safe_search)
        })
        .await
        .map_err(|e| format!("Task failed: {}", e))??;
    }

    if enabled && !apps_list.is_empty() {
        let apps_for_kill = apps_list.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || apps::terminate_all(&apps_for_kill))
            .await;
    }

    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    store.mark_applied()?;
    Ok(store.public_state())
}

#[tauri::command]
fn discard_changes(state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    store.discard_changes();
    Ok(store.public_state())
}

#[tauri::command]
fn enable_password(password: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    store.enable_password(&password)?;
    Ok(store.public_state())
}

#[tauri::command]
fn disable_password(
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.is_unlocked {
        let candidate = password.ok_or_else(|| "Password required.".to_string())?;
        if !store.unlock(&candidate) {
            return Err("Incorrect password.".to_string());
        }
    }
    store.disable_password()?;
    Ok(store.public_state())
}

#[tauri::command]
fn unlock(password: String, state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if store.unlock(&password) {
        Ok(store.public_state())
    } else {
        Err("Incorrect password.".to_string())
    }
}

#[tauri::command]
fn lock(state: State<'_, AppState>) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    store.lock();
    Ok(store.public_state())
}

#[tauri::command]
fn set_auto_update_enabled(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_edit() {
        return Err("Settings are locked. Unlock with your password first.".to_string());
    }
    store.config.auto_update_enabled = enabled;
    store.save()?;
    Ok(store.public_state())
}

#[tauri::command]
fn set_break_settings(
    times_per_day: u32,
    minutes: u32,
    state: State<'_, AppState>,
) -> Result<PublicState, String> {
    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    if !store.can_edit() {
        return Err("Settings are locked. Unlock with your password first.".to_string());
    }
    if times_per_day > 20 {
        return Err("Daily breaks can be set to at most 20 per day.".to_string());
    }
    if times_per_day > 0 && !(1..=240).contains(&minutes) {
        return Err("Break length must be between 1 and 240 minutes.".to_string());
    }
    store.config.breaks_per_day = times_per_day;
    if times_per_day > 0 {
        store.config.break_minutes = minutes;
    }
    store.save()?;
    Ok(store.public_state())
}

/// Starts a daily break: consumes one of today's windows and lifts blocking
/// (websites via the hosts file, apps via the watcher) until it expires.
/// Available even while settings are locked — that's the point of the feature.
#[tauri::command]
async fn start_break(state: State<'_, AppState>) -> Result<PublicState, String> {
    let (domains, force_safe_search) = {
        let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
        store.begin_break(store::now_ms())?;
        (store.applied_domains.clone(), store.applied_force_safe_search)
    };

    let lift = tauri::async_runtime::spawn_blocking(move || {
        hosts::apply_hosts(&domains, false, force_safe_search)
    })
    .await
    .map_err(|e| format!("Task failed: {}", e));

    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    match lift {
        Ok(Ok(())) => Ok(store.public_state()),
        Ok(Err(hosts_err)) => {
            // A cancelled admin prompt consumes nothing.
            store.cancel_break_start();
            Err(hosts_err)
        }
        Err(task_err) => {
            store.cancel_break_start();
            Err(task_err)
        }
    }
}

/// Ends the active break early. The window is still consumed for today.
#[tauri::command]
async fn end_break_early(state: State<'_, AppState>) -> Result<PublicState, String> {
    let (domains, apps_list, enabled, force_safe_search) = {
        let store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
        if !store.is_break_active() {
            return Err("No break is currently active.".to_string());
        }
        (
            store.applied_domains.clone(),
            store.applied_apps.clone(),
            store.applied_blocking_enabled,
            store.applied_force_safe_search,
        )
    };

    tauri::async_runtime::spawn_blocking(move || {
        hosts::apply_hosts(&domains, enabled, force_safe_search)
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))??;

    if enabled && !apps_list.is_empty() {
        let apps_for_kill = apps_list.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || apps::terminate_all(&apps_for_kill))
            .await;
    }

    let mut store = state.0.lock().map_err(|_| "State lock poisoned".to_string())?;
    store.complete_break_end();
    Ok(store.public_state())
}

enum WatcherAction {
    /// Lift blocking for an active break (hosts write only; SafeSearch stays).
    LiftBreak {
        domains: Vec<String>,
        force_safe_search: bool,
    },
    /// A break expired (or was left lifted): restore blocking and re-kill apps.
    RestoreBlocking {
        domains: Vec<String>,
        apps_list: Vec<String>,
        force_safe_search: bool,
        enabled: bool,
    },
    KillApps(Vec<String>),
    Nothing,
}

fn watcher_tick(shared: &Arc<Mutex<BlockerStore>>) -> WatcherAction {
    let mut store = match shared.lock() {
        Ok(store) => store,
        Err(_) => return WatcherAction::Nothing,
    };
    let now = store::now_ms();

    if let Some(until) = store.config.break_active_until {
        if until > now {
            if store.break_lift_applied {
                return WatcherAction::Nothing;
            }
            return WatcherAction::LiftBreak {
                domains: store.applied_domains.clone(),
                force_safe_search: store.applied_force_safe_search,
            };
        }
        // Break expired: restore blocking if we lifted it (or if the app was
        // closed mid-break, flagged at startup). Retried each tick until the
        // privileged write succeeds, so a cancelled prompt isn't silently ignored.
        if store.break_lift_applied {
            return WatcherAction::RestoreBlocking {
                domains: store.applied_domains.clone(),
                apps_list: store.applied_apps.clone(),
                force_safe_search: store.applied_force_safe_search,
                enabled: store.applied_blocking_enabled,
            };
        }
        // Expired but never lifted: just clear the stale state.
        store.complete_break_end();
        return WatcherAction::Nothing;
    }

    if store.break_lift_applied {
        return WatcherAction::RestoreBlocking {
            domains: store.applied_domains.clone(),
            apps_list: store.applied_apps.clone(),
            force_safe_search: store.applied_force_safe_search,
            enabled: store.applied_blocking_enabled,
        };
    }

    if store.applied_blocking_enabled && !store.applied_apps.is_empty() {
        return WatcherAction::KillApps(store.applied_apps.clone());
    }
    WatcherAction::Nothing
}

fn spawn_app_watcher(shared: Arc<Mutex<BlockerStore>>) {
    std::thread::spawn(move || loop {
        match watcher_tick(&shared) {
            WatcherAction::LiftBreak {
                domains,
                force_safe_search,
            } => {
                if hosts::apply_hosts(&domains, false, force_safe_search).is_ok() {
                    if let Ok(mut store) = shared.lock() {
                        store.break_lift_applied = true;
                    }
                }
            }
            WatcherAction::RestoreBlocking {
                domains,
                apps_list,
                force_safe_search,
                enabled,
            } => {
                if hosts::apply_hosts(&domains, enabled, force_safe_search).is_ok() {
                    if let Ok(mut store) = shared.lock() {
                        store.complete_break_end();
                    }
                    if enabled && !apps_list.is_empty() {
                        apps::terminate_all(&apps_list);
                    }
                }
            }
            WatcherAction::KillApps(list) => apps::terminate_all(&list),
            WatcherAction::Nothing => {}
        }

        std::thread::sleep(Duration::from_millis(1500));
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let shared_store = Arc::new(Mutex::new(BlockerStore::load()));
    spawn_app_watcher(Arc::clone(&shared_store));

    let store_for_events = Arc::clone(&shared_store);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(AppState(shared_store))
        .invoke_handler(tauri::generate_handler![
            get_state,
            add_domain,
            remove_domain,
            add_app,
            remove_app,
            set_blocking_enabled,
            set_force_safe_search,
            apply_changes,
            discard_changes,
            enable_password,
            disable_password,
            unlock,
            lock,
            set_auto_update_enabled,
            set_break_settings,
            start_break,
            end_break_early
        ])
        .on_window_event(move |window, event| {
            #[cfg(target_os = "macos")]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let keep_watching = store_for_events
                    .lock()
                    .map(|s| s.applied_blocking_enabled && !s.applied_apps.is_empty())
                    .unwrap_or(false);
                if keep_watching {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (window, event, &store_for_events);
        })
        .build(tauri::generate_context!())
        .expect("error while building Lockbox");

    app.run(|app_handle, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen {
            has_visible_windows,
            ..
        } = event
        {
            if !has_visible_windows {
                if let Some(win) = app_handle.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (app_handle, event);
    });
}
