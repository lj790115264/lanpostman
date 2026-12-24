//! 设置读写（LP0-04）。存储与默认值逻辑都在核心，这里只做命令封装。

use lanpostman_core::{
    error::IpcError,
    paths::app_data_dir,
    settings::{load_settings, save_settings as save_settings_to_disk, Settings},
};

#[tauri::command]
pub fn get_settings() -> Result<Settings, IpcError> {
    Ok(load_settings(&app_data_dir()))
}

#[tauri::command]
pub fn save_settings(new_settings: Settings) -> Result<(), IpcError> {
    save_settings_to_disk(&app_data_dir(), &new_settings).map_err(IpcError::from)
}
