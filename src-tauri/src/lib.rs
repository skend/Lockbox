pub mod apps;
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

fn spawn_app_watcher(shared: Arc<Mutex<BlockerStore>>) {
    std::thread::spawn(move || loop {
        let apps_to_block = {
            if let Ok(store) = shared.lock() {
                if store.applied_blocking_enabled && !store.applied_apps.is_empty() {
                    Some(store.applied_apps.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(list) = apps_to_block {
            apps::terminate_all(&list);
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
            set_auto_update_enabled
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
