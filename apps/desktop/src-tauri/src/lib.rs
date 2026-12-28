use recall_ai::{AgenticSearcher, AskEvent, AskOptions, AskResponse};
use recall_core::{
    execute_action, run_watch_loop, IndexDb, IndexStats, LaunchMode, LaunchOutcome, RecallConfig,
    SearchHit, SearchRequest, SyncEngine, SyncReport,
};
use recall_protocol::{SessionAction, Turn};
use recall_providers::ProviderRegistry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

struct AppState {
    config: Mutex<RecallConfig>,
    db_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SettingsPayload {
    api_base: String,
    model: String,
    api_key_configured: bool,
    hotkey: String,
    preferred_terminal: String,
    theme: String,
    redact_before_send: bool,
    default_open_mode: BTreeMap<String, String>,
    stats: IndexStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SaveSettingsInput {
    api_base: String,
    model: String,
    api_key: Option<String>,
    hotkey: String,
    preferred_terminal: String,
    theme: String,
    redact_before_send: bool,
    #[serde(default)]
    default_open_mode: BTreeMap<String, String>,
}

fn toggle_popup(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        if visible {
            let _ = win.hide();
        } else {
            let _ = win.center();
            let _ = win.show();
            let _ = win.set_focus();
            let _ = app.emit("recall:focused", ());
        }
    }
}

#[tauri::command]
fn search_sessions(
    state: State<'_, Arc<AppState>>,
    req: SearchRequest,
) -> Result<Vec<SearchHit>, String> {
    let db = IndexDb::open(&state.db_path).map_err(|e| e.to_string())?;
    db.search(&req).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_session_turns(
    state: State<'_, Arc<AppState>>,
    uid: String,
    start_turn: Option<u32>,
) -> Result<Vec<Turn>, String> {
    let cfg = state.config.lock().unwrap().clone();
    let registry = ProviderRegistry::load(&cfg);
    let db = IndexDb::open(&state.db_path).map_err(|e| e.to_string())?;
    let sess = db
        .get_session(&uid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Session {} not found", uid))?;
    if let Some(provider) = registry.by_id(&sess.provider_id) {
        if let Ok(turns) = provider.fetch_turns(&sess.locator, start_turn) {
            if !turns.is_empty() {
                return Ok(turns.into_iter().take(80).collect());
            }
        }
    }
    // Fall back to indexed chunks when raw transcript is unavailable
    let chunks = db.get_chunks(&sess.uid, 30).map_err(|e| e.to_string())?;
    Ok(chunks
        .into_iter()
        .map(|c| Turn {
            turn_index: c.turn_start,
            role: recall_protocol::TurnRole::Assistant,
            timestamp_ms: c.timestamp_ms,
            text: c.raw_excerpt,
            tool_calls: Vec::new(),
            files: c.files,
        })
        .collect())
}

#[tauri::command]
fn get_session_actions(
    state: State<'_, Arc<AppState>>,
    uid: String,
) -> Result<Vec<SessionAction>, String> {
    let cfg = state.config.lock().unwrap().clone();
    let registry = ProviderRegistry::load(&cfg);
    let db = IndexDb::open(&state.db_path).map_err(|e| e.to_string())?;
    let sess = db
        .get_session(&uid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Session {} not found", uid))?;
    let provider = registry
        .by_id(&sess.provider_id)
        .ok_or_else(|| format!("Provider {} not registered", sess.provider_id))?;
    Ok(cfg.order_actions_for_provider(&sess.provider_id, provider.list_actions(&sess.to_meta())))
}

#[tauri::command]
fn execute_session_action(
    state: State<'_, Arc<AppState>>,
    uid: String,
    action_id: Option<String>,
) -> Result<LaunchOutcome, String> {
    let cfg = state.config.lock().unwrap().clone();
    let registry = ProviderRegistry::load(&cfg);
    let db = IndexDb::open(&state.db_path).map_err(|e| e.to_string())?;
    let sess = db
        .get_session(&uid)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Session {} not found", uid))?;
    let provider = registry
        .by_id(&sess.provider_id)
        .ok_or_else(|| format!("Provider {} not registered", sess.provider_id))?;
    let actions =
        cfg.order_actions_for_provider(&sess.provider_id, provider.list_actions(&sess.to_meta()));
    let chosen = match action_id {
        Some(id) => actions
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| format!("Action '{}' not available for {}", id, uid))?,
        None => actions
            .into_iter()
            .next()
            .ok_or_else(|| "No jump actions available for this session".to_string())?,
    };
    let mode = LaunchMode::InNewTerminal {
        preferred_terminal: cfg.gui.preferred_terminal.clone(),
    };
    execute_action(&chosen.spec, &mode).map_err(|e| e.to_string())
}

#[tauri::command]
async fn ask_ai(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    opts: AskOptions,
) -> Result<AskResponse, String> {
    let cfg = state.config.lock().unwrap().clone();
    let db_path = state.db_path.clone();
    let searcher = AgenticSearcher::new(cfg.clone());
    let registry = ProviderRegistry::load(&cfg);

    searcher
        .ask(&db_path, &registry, &opts, |ev: AskEvent| {
            let _ = app.emit("recall:ai-event", &ev);
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_now(state: State<'_, Arc<AppState>>, full: bool) -> Result<SyncReport, String> {
    let cfg = state.config.lock().unwrap().clone();
    let db_path = state.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let registry = ProviderRegistry::load(&cfg);
        let mut db = IndexDb::open(&db_path).map_err(|e| e.to_string())?;
        SyncEngine::sync_providers(&mut db, registry.all(), full).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_settings(state: State<'_, Arc<AppState>>) -> Result<SettingsPayload, String> {
    let cfg = state.config.lock().unwrap().clone();
    let db = IndexDb::open(&state.db_path).map_err(|e| e.to_string())?;
    let stats = db.stats().map_err(|e| e.to_string())?;
    Ok(SettingsPayload {
        api_base: cfg.llm.resolved_api_base(),
        model: cfg.llm.resolved_model(),
        api_key_configured: cfg.llm.resolved_api_key().is_some(),
        hotkey: cfg.gui.hotkey.clone(),
        preferred_terminal: cfg.gui.preferred_terminal.clone(),
        theme: cfg.gui.theme.clone(),
        redact_before_send: cfg.llm.redact_before_send,
        default_open_mode: cfg.default_open_mode.clone(),
        stats,
    })
}

#[tauri::command]
fn save_settings(state: State<'_, Arc<AppState>>, input: SaveSettingsInput) -> Result<(), String> {
    let mut cfg = state.config.lock().unwrap();
    cfg.llm.api_base = input.api_base;
    cfg.llm.model = input.model;
    if let Some(key) = input.api_key {
        if !key.trim().is_empty() {
            cfg.llm.api_key = key;
        }
    }
    cfg.llm.redact_before_send = input.redact_before_send;
    cfg.gui.hotkey = input.hotkey;
    cfg.gui.preferred_terminal = input.preferred_terminal;
    cfg.gui.theme = input.theme;
    cfg.default_open_mode = input
        .default_open_mode
        .into_iter()
        .filter(|(_, v)| matches!(v.as_str(), "gui" | "cli"))
        .collect();
    cfg.save().map_err(|e| e.to_string())
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let config = RecallConfig::load().unwrap_or_default();
    let hotkey = config.gui.hotkey.clone();
    let db_path = RecallConfig::index_db_path();
    let state = Arc::new(AppState {
        config: Mutex::new(config.clone()),
        db_path: db_path.clone(),
    });

    tauri::Builder::default()
        .manage(state.clone())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_popup(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            // Register global shortcut (default CommandOrControl+Shift+K, fallback Alt+Shift+Space)
            if app.global_shortcut().register(hotkey.as_str()).is_err() {
                let _ = app.global_shortcut().register("Alt+Shift+Space");
            }

            // Show floating popup over all macOS workspaces and fullscreen apps
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_visible_on_all_workspaces(true);
            }

            // System Tray / macOS Menu Bar
            let toggle_item =
                MenuItem::with_id(app, "toggle", "Toggle Recall", true, None::<&str>)?;
            let sync_item =
                MenuItem::with_id(app, "sync", "Sync Sessions Now", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Recall", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&toggle_item, &sync_item, &quit_item])?;

            let bg_state = state.clone();
            let mut tray_builder = TrayIconBuilder::new()
                .tooltip("Recall — AI Session Search")
                .menu(&menu);
            if let Ok(tray_img) =
                tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png"))
            {
                tray_builder = tray_builder.icon(tray_img).icon_as_template(true);
            } else {
                tray_builder = tray_builder.title("Recall");
            }
            let _tray = tray_builder
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "toggle" => toggle_popup(app),
                    "sync" => {
                        let st = bg_state.clone();
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            let cfg = st.config.lock().unwrap().clone();
                            let registry = ProviderRegistry::load(&cfg);
                            if let Ok(mut db) = IndexDb::open(&st.db_path) {
                                if let Ok(rep) =
                                    SyncEngine::sync_providers(&mut db, registry.all(), false)
                                {
                                    let _ = app_handle.emit("recall:synced", rep);
                                }
                            }
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            // Live FSEvents background watcher with 60s fallback poll
            let watch_state = state.clone();
            let app_handle = app.handle().clone();
            std::thread::spawn(move || {
                let cfg = watch_state.config.lock().unwrap().clone();
                let registry = ProviderRegistry::load(&cfg);
                let _ = run_watch_loop(
                    watch_state.db_path.clone(),
                    registry.all().to_vec(),
                    Duration::from_millis(1500),
                    Duration::from_secs(60),
                    move |rep| {
                        if rep.total_updated > 0 {
                            let _ = app_handle.emit("recall:synced", rep);
                        }
                    },
                );
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            // Auto-hide spotlight popup when clicking outside
            if let WindowEvent::Focused(false) = event {
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            search_sessions,
            get_session_turns,
            get_session_actions,
            execute_session_action,
            ask_ai,
            sync_now,
            get_settings,
            save_settings,
            hide_window
        ])
        .run(tauri::generate_context!())
        .expect("error running Recall desktop app");
}
