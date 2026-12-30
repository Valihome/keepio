use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use tauri::{Manager, State};
use tracing_subscriber::EnvFilter;

/// Tauri-managed state holding the dynamically assigned local API base URL
/// and background server task handle for clean shutdown on exit.
pub struct EmbeddedBackendState {
    pub port: u16,
    server_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl EmbeddedBackendState {
    fn new(port: u16, handle: tokio::task::JoinHandle<()>) -> Self {
        Self {
            port,
            server_handle: Mutex::new(Some(handle)),
        }
    }

    pub fn api_base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.server_handle.lock() {
            if let Some(handle) = guard.take() {
                tracing::info!(port = self.port, "Stopping Keepio embedded backend task");
                handle.abort();
            }
        }
    }
}

impl Drop for EmbeddedBackendState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Returns the local HTTP origin of the embedded Keepio backend (`http://127.0.0.1:<port>`).
#[tauri::command]
fn get_api_base_url(state: State<'_, EmbeddedBackendState>) -> String {
    state.api_base_url()
}

/// Opens the native OS file manager with the given file highlighted/selected.
/// - Windows: `explorer /select,<path>`
/// - macOS: `open -R <path>`
/// - Linux: `xdg-open <parent_dir>`
#[tauri::command]
fn reveal_in_explorer(path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("File path is empty.".to_string());
    }

    let target = PathBuf::from(trimmed);
    if !target.exists() {
        return Err(format!("Path does not exist: {}", target.display()));
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let normalized = trimmed.replace('/', "\\");
        let normalized = normalized.strip_prefix(r"\\?\").unwrap_or(&normalized);
        if normalized.contains('"') {
            return Err("Invalid character in file path.".to_string());
        }

        Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", normalized))
            .spawn()
            .map_err(|err| format!("Failed to open Windows Explorer: {err}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(&target)
            .spawn()
            .map_err(|err| format!("Failed to reveal file in Finder: {err}"))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if target.is_dir() {
            target.as_path()
        } else {
            target.parent().unwrap_or(target.as_path())
        };

        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|err| format!("Failed to open file manager: {err}"))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        Err("Opening the native file explorer is not supported on this OS.".to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("keepio_backend=info,keepio_desktop_lib=info")),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let (port, handle) = tauri::async_runtime::block_on(
                keepio_backend::start_embedded_server(data_dir),
            )
            .map_err(|err| -> Box<dyn std::error::Error> { err })?;

            let backend_state = EmbeddedBackendState::new(port, handle);
            tracing::info!(
                port,
                api_base_url = %backend_state.api_base_url(),
                "Keepio Desktop embedded backend ready"
            );

            app.manage(backend_state);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main"
                && matches!(
                    event,
                    tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
                )
            {
                if let Some(state) = window.app_handle().try_state::<EmbeddedBackendState>() {
                    state.shutdown();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![get_api_base_url, reveal_in_explorer])
        .build(tauri::generate_context!())
        .expect("error while building Keepio Desktop application")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                if let Some(state) = app_handle.try_state::<EmbeddedBackendState>() {
                    state.shutdown();
                }
            }
        });
}
