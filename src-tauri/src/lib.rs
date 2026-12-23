//! localAIse core.
//!
//! The Rust side owns everything that touches the disk, the model files and the
//! llama-server process. The frontend only asks for results over Tauri commands,
//! so a folder never has to be exposed to the web view.

pub mod activity;
pub mod agent;
pub mod commands;
pub mod config;
pub mod error;
pub mod hardware;
pub mod harness;
pub mod index;
pub mod ingest;
pub mod models;
pub mod network;
pub mod personal;
pub mod planner;
pub mod projects;
pub mod research;
pub mod retrieval;
pub mod runtime;
pub mod sandbox;
pub mod skills;
pub mod tools;
#[cfg(windows)]
pub mod updater;
pub mod util;
pub mod eval;

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use tauri::{AppHandle, Manager};
use tauri_plugin_log::{Target, TargetKind};

use crate::config::app_config::Registry;
use crate::config::paths::AppDirs;
use crate::error::{AppError, AppResult};
use crate::runtime::backend::CapabilityCache;
use crate::runtime::supervisor::Supervisor;

/// Everything a command needs: where the app keeps its own files, which folders
/// the user has registered, and the single llama-server this session runs.
pub struct AppState {
    pub dirs: AppDirs,
    pub registry: Mutex<Registry>,
    pub supervisor: Mutex<Supervisor>,
    /// What the llama-server build in use can do. Probing a binary is slow
    /// enough to be worth remembering.
    pub capabilities: Mutex<CapabilityCache>,
    /// Recently scanned model inventory. GGUF header reads are expensive and
    /// the inventory only needs refreshing periodically or after mutations.
    pub model_inventory: Mutex<Option<(Instant, Vec<models::registry::ModelGroup>)>>,
    /// Persistent MCP stdio children, shared with `harness::mcp`'s global
    /// pool; stopped on `RunEvent::Exit`.
    pub mcp_pool: std::sync::Arc<harness::mcp::McpPool>,
}

impl AppState {
    pub fn registry(&self) -> AppResult<MutexGuard<'_, Registry>> {
        self.registry
            .lock()
            .map_err(|_| AppError::msg("the project list is busy; try again"))
    }

    pub fn supervisor(&self) -> AppResult<MutexGuard<'_, Supervisor>> {
        self.supervisor
            .lock()
            .map_err(|_| AppError::msg("the local runtime is busy; try again"))
    }

    pub fn capabilities(&self) -> AppResult<MutexGuard<'_, CapabilityCache>> {
        self.capabilities
            .lock()
            .map_err(|_| AppError::msg("the local runtime is busy; try again"))
    }

    /// The personal space folder, falling back to the default location.
    pub fn personal_space(&self) -> AppResult<PathBuf> {
        Ok(self.registry()?.personal_space_or_default(&self.dirs))
    }
}

pub fn run() {
    // Debug builds talk to the terminal that ran `npm start`; both builds also
    // keep a rolling log file under the app's log directory.
    let log_level = if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };

    let log_plugin = tauri_plugin_log::Builder::new()
        .level(log_level)
        .targets([
            Target::new(TargetKind::Stdout),
            Target::new(TargetKind::LogDir {
                file_name: Some("localaise".into()),
            }),
        ])
        .build();

    #[cfg(windows)]
    let mut builder = tauri::Builder::default()
        .plugin(log_plugin)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None::<Vec<&str>>,
        ))
        .on_window_event(|window, event| {
            // Closing the window keeps the reminder ticker alive in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        });

    #[cfg(not(windows))]
    let builder = tauri::Builder::default()
        .plugin(log_plugin)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None::<Vec<&str>>,
        ))
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        });

    #[cfg(windows)]
    {
        builder = builder
            .plugin(tauri_plugin_updater::Builder::new().build())
            .plugin(tauri_plugin_process::init());
    }

    builder
        .setup(|app| {
            // Ensure writable runtime exists and base CPU files are staged before supervisor launches
            if let Err(e) = crate::runtime::gpu_build::ensure_runtime(app.handle()) {
                log::warn!("[runtime] Warning: ensure_runtime: {e}");
            }

            let dirs = AppDirs::resolve(app.handle())?;
            let registry = Registry::load(&dirs.state_file);

            app.manage(AppState {
                dirs,
                registry: Mutex::new(registry),
                supervisor: Mutex::new(Supervisor::new()),
                capabilities: Mutex::new(CapabilityCache::default()),
                model_inventory: Mutex::new(None),
                mcp_pool: harness::mcp::McpPool::global(),
            });

            // Initialize updater: load state, spawn background checker
            #[cfg(windows)]
            crate::updater::init(app.handle());

            // Keep every project's index in step with its folder's files.
            crate::projects::watcher::start(app.handle());

            // Reminders are PC-only: the tray keeps the ticker alive while the
            // window is hidden, and autostart brings it back after a reboot.
            setup_tray(app.handle())?;
            use tauri_plugin_autostart::ManagerExt as _;
            if let Err(error) = app.handle().autolaunch().enable() {
                log::warn!("[startup] could not enable autostart: {error}");
            }
            crate::planner::scheduler::start(app.handle());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::gpu::detect_gpu,
            commands::gpu::list_backends,
            commands::gpu::install_backend,
            commands::gpu::remove_backend,
            commands::gpu::cancel_install,
            commands::projects::list_projects,
            commands::projects::open_project,
            commands::projects::rename_project,
            commands::projects::remove_project,
            commands::projects::list_sources,
            commands::projects::reindex_sources,
            commands::projects::set_project_internet,
            commands::projects::set_project_system_prompt,
            commands::projects::set_project_chat_mode,
            commands::projects::set_project_diary,
            commands::projects::set_project_inference,
            commands::providers::list_api_providers,
            commands::providers::save_api_provider,
            commands::providers::delete_api_provider,
            commands::providers::provider_key_status,
            commands::providers::clear_api_provider_key,
            commands::providers::test_api_provider,
            commands::providers::test_api_provider_config,
            commands::providers::list_api_provider_models,
            commands::projects::create_project_folder,
            commands::projects::read_document,
            commands::files::list_project_directory,
            commands::files::list_all_project_files,
            commands::files::create_project_entry,
            commands::files::rename_project_entry,
            commands::files::copy_project_entry,
            commands::files::import_project_files,
            commands::files::delete_project_entry,
            commands::files::read_project_file_bytes,
            commands::files::write_file_content,
            commands::projects::list_project_chats,
            commands::projects::read_project_chat,
            commands::projects::delete_project_chat,
            commands::projects::add_project_folder,
            commands::projects::create_project,
            commands::projects::attach_file_to_project,
            commands::research::analyze_document,
            commands::research::summarize_document,
            commands::research::create_research_plan,
            commands::research::execute_research_plan,
            commands::research::run_deep_research,
            commands::research::plan_deep_research,
            commands::research::research_stop,
            commands::research::export_research_report,
            commands::research::reveal_path,
            commands::chat::chat_send,
            commands::chat::chat_stop,
            commands::chat::harness_respond_request,
            commands::chat::harness_list_agents,
            commands::chat::harness_list_checkpoints,
            commands::chat::harness_rollback_checkpoint,
            commands::chat::harness_list_providers,
            commands::models::select_model,
            commands::models::load_model,
            commands::models::unload_model,
            commands::models::delete_model,
            commands::models::list_available_models,
            commands::models::rescan_models,
            commands::models::get_selected_model,
            commands::models::list_model_folders,
            commands::models::add_model_folder,
            commands::models::remove_model_folder,
            commands::models::pick_model_folder,
            commands::models::get_hardware_report,
            commands::models::runtime_status,
            commands::models::get_runtime_profile,
            commands::models::get_runtime_capabilities,
            commands::models::validate_runtime_profile,
            commands::models::apply_runtime_profile,
            commands::models::get_profile_estimate,
            commands::models::get_server_binary,
            commands::models::pick_server_binary,
            commands::models::is_model_reasoning,
            commands::gpu::list_gpu_builds,
            commands::gpu::install_gpu_build,
            commands::gpu::set_gpu_backend,
            commands::personal::list_diary_pages,
            commands::personal::create_diary_page,
            commands::personal::save_diary_page,
            commands::personal::delete_diary_page,
            commands::personal::list_calendar_events,
            commands::personal::create_calendar_event,
            commands::personal::update_calendar_event,
            commands::personal::delete_calendar_event,
            commands::personal::export_calendar_ics,
            commands::personal::import_calendar_ics,
            commands::personal::search_personal,
            commands::planner::planner_today_summary,
            commands::planner::planner_list_routines,
            commands::planner::planner_upsert_routine,
            commands::planner::planner_log_routine,
            commands::planner::planner_routine_logs,
            commands::planner::planner_delete_routine,
            commands::planner::planner_list_reminders,
            commands::planner::planner_add_reminder,
            commands::planner::planner_mark_reminder_fired,
            commands::planner::planner_delete_reminder,
            commands::planner::planner_list_jobs,
            commands::planner::planner_upsert_job,
            commands::planner::planner_delete_job,
            commands::mcp::list_mcp_servers,
            commands::mcp::mcp_status,
            commands::mcp::restart_mcp_server,
            commands::mcp::save_secret,
            commands::mcp::secret_status,
            commands::mcp::get_mcp_settings,
            commands::mcp::set_mcp_settings,
            commands::activity::list_activity,
            #[cfg(windows)]
            updater::commands::check_now,
            #[cfg(windows)]
            updater::commands::get_update_status,
            #[cfg(windows)]
            updater::commands::install_update,
            #[cfg(windows)]
            updater::commands::skip_version,
            #[cfg(windows)]
            updater::commands::get_auto_update_check,
            #[cfg(windows)]
            updater::commands::set_auto_update_check,
            #[cfg(windows)]
            updater::commands::get_last_check,
        ])
        .build(tauri::generate_context!())
        .expect("could not start localAIse")
        .run(on_event);
}

/// Brings the main window back from the tray.
fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Adds the tray icon: left click shows the window, the menu can quit for real.
fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "Show LocalAIse", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Stops llama-server on the way out, so closing the window never leaves a
/// model loaded in the background.
fn on_event(app: &AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::Exit = event {
        crate::planner::scheduler::stop();
        crate::projects::watcher::stop();
        if let Some(state) = app.try_state::<AppState>() {
            if let Ok(mut supervisor) = state.supervisor.lock() {
                supervisor.stop();
            }
            // Pooled MCP children must not outlive the app.
            let pool = std::sync::Arc::clone(&state.mcp_pool);
            tauri::async_runtime::block_on(pool.shutdown());
        }
    }
}
