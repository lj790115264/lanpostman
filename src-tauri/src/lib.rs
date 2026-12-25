//! 应用壳：命令、事件、应用状态（技术文档 2.2）。业务逻辑都在 lanpostman-core。

mod commands;
mod logging;
mod state;
mod watcher;

use tauri::Emitter;

pub fn run() {
    logging::init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::meta::app_version,
            commands::settings::get_settings,
            commands::settings::save_settings,
            commands::workspace::open_workspace,
            commands::workspace::rescan_workspace,
            commands::workspace::list_recent_workspaces,
            commands::workspace::create_collection,
            commands::workspace::create_folder,
            commands::workspace::create_request,
            commands::workspace::select_environment,
            commands::workspace::rename_node,
            commands::workspace::delete_node,
            commands::workspace::move_node,
            commands::workspace::copy_collection,
            commands::workspace::reorder,
            commands::workspace::reset_order,
            commands::workspace::load_workspace_ui,
            commands::workspace::save_workspace_ui,
            commands::auth::get_effective_auth,
            commands::document::read_document,
            commands::document::read_document_raw,
            commands::document::write_document,
            commands::env::create_environment,
            commands::env::rename_environment,
            commands::env::delete_environment,
            commands::env::copy_environment,
            commands::env::get_globals,
            commands::env::save_globals,
            commands::env::get_effective_variables,
            commands::env::persist_overlay,
            commands::env::clear_overlay,
            commands::run::start_run,
            commands::run::cancel_run,
            commands::run::get_run,
            commands::run::get_response_body,
            commands::run::save_response_body,
            commands::history::list_history,
            commands::history::delete_history,
            commands::history::clear_history,
            commands::import::parse_curl,
            commands::import::import_preview,
            commands::import::import_commit,
            commands::import::import_postman_environment,
            commands::import::export_postman_environment,
            commands::import::export_curl,
            commands::import::analyze_script,
            commands::import::get_effective_scripts,
            commands::import::save_text_file,
        ])
        .setup(|app| {
            // 历史保留策略清理（技术文档 6.11：下次启动时执行）
            let data_dir = lanpostman_core::paths::app_data_dir();
            let settings = lanpostman_core::settings::load_settings(&data_dir);
            lanpostman_core::history::cleanup(&data_dir, &settings);

            app.handle().emit(
                "app://ready",
                serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }),
            )?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("lanpostman 启动失败");
}
