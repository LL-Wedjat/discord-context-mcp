use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::Mutex;

use crate::config::Config;
use crate::db::Db;
use crate::discord::DiscordClient;
use crate::mcp::AppContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenSettings,
    Reconnect,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiCommand {
    Open,
    Quit,
}

#[derive(Clone)]
pub struct AppState {
    pub status: Arc<StdMutex<String>>,
    pub token_present: Arc<Mutex<bool>>,
    pub autostart: Arc<Mutex<bool>>,
    pub gateway_enabled: Arc<AtomicBool>,
    pub allow_writes: Arc<AtomicBool>,
    pub write_circuit_open: Arc<AtomicBool>,
    pub validating: Arc<AtomicBool>,
    pub shutdown: Arc<AtomicBool>,
    pub ctx: Arc<Mutex<Option<AppContext>>>,
    pub config: Config,
    pub db: Arc<Db>,
    pub client: Arc<Mutex<Option<Arc<DiscordClient>>>>,
    pub tokio_handle: tokio::runtime::Handle,
    pub repaint_signal: Arc<Mutex<Option<egui::Context>>>,
    /// Native window handle (HWND on Windows), captured when the UI is created.
    pub window_hwnd: Arc<AtomicIsize>,
    pub action_tx: Option<tokio::sync::mpsc::UnboundedSender<TrayAction>>,
}

impl AppState {
    pub fn new(
        config: Config,
        db: Arc<Db>,
        token_present: bool,
        tokio_handle: tokio::runtime::Handle,
    ) -> Self {
        let initial_status = if token_present {
            "Ready".to_string()
        } else {
            "No token configured".to_string()
        };

        Self {
            status: Arc::new(StdMutex::new(initial_status)),
            token_present: Arc::new(Mutex::new(token_present)),
            autostart: Arc::new(Mutex::new(config.autostart)),
            gateway_enabled: Arc::new(AtomicBool::new(config.gateway_enabled)),
            allow_writes: Arc::new(AtomicBool::new(config.allow_writes)),
            write_circuit_open: Arc::new(AtomicBool::new(false)),
            validating: Arc::new(AtomicBool::new(false)),
            shutdown: Arc::new(AtomicBool::new(false)),
            ctx: Arc::new(Mutex::new(None)),
            config,
            db,
            client: Arc::new(Mutex::new(None)),
            tokio_handle,
            repaint_signal: Arc::new(Mutex::new(None)),
            window_hwnd: Arc::new(AtomicIsize::new(0)),
            action_tx: None,
        }
    }

    pub fn refresh_gateway_enabled(&self) -> bool {
        let persisted = crate::config::load_gateway(&self.config.data_dir);
        self.gateway_enabled.store(persisted, Ordering::SeqCst);
        persisted
    }

    pub fn refresh_allow_writes(&self) -> bool {
        let persisted = crate::config::load_allow_writes(&self.config.data_dir);
        self.allow_writes.store(persisted, Ordering::SeqCst);
        persisted
    }

    pub fn set_status(&self, status: impl Into<String>) {
        let status_str = status.into();
        {
            let mut guard = self
                .status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = status_str;
        }

        // Spawn a task only to notify repaint if repaint context is registered
        let repaint_arc = Arc::clone(&self.repaint_signal);
        self.tokio_handle.spawn(async move {
            if let Some(ctx) = repaint_arc.lock().await.as_ref() {
                ctx.request_repaint();
            }
        });
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    pub fn trigger_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.close_native_window();
        let repaint_arc = Arc::clone(&self.repaint_signal);
        self.tokio_handle.spawn(async move {
            if let Some(ctx) = repaint_arc.lock().await.as_ref() {
                ctx.request_repaint();
            }
        });
    }

    pub fn set_window_hwnd(&self, hwnd: isize) {
        self.window_hwnd.store(hwnd, Ordering::SeqCst);
    }

    pub fn window_hwnd(&self) -> isize {
        self.window_hwnd.load(Ordering::SeqCst)
    }

    /// Request the native window to close by posting WM_CLOSE directly to its HWND.
    pub fn close_native_window(&self) -> bool {
        #[cfg(windows)]
        {
            close_window_by_hwnd(self.window_hwnd())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Reveal the native window directly, bypassing eframe's viewport-command
    /// queue. A hidden Win32 window is not guaranteed to produce a frame
    /// (`WM_PAINT`), so queued viewport commands may not flush until the window
    /// is shown first.
    pub fn show_native_window(&self) -> bool {
        #[cfg(windows)]
        {
            show_window_by_hwnd(self.window_hwnd())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

#[cfg(windows)]
pub fn show_window_by_hwnd(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    if hwnd == 0 {
        return false;
    }

    unsafe {
        if IsWindow(hwnd as HWND) == 0 {
            return false;
        }
        let cmd = if IsIconic(hwnd as HWND) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd as HWND, cmd);
        SetForegroundWindow(hwnd as HWND);
    }
    true
}

#[cfg(windows)]
pub fn close_window_by_hwnd(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE};

    if hwnd == 0 {
        return false;
    }

    unsafe {
        if IsWindow(hwnd as HWND) == 0 {
            return false;
        }
        PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) != 0
    }
}

#[cfg(not(windows))]
pub fn close_window_by_hwnd(_hwnd: isize) -> bool {
    false
}

/// Drains queued UI commands using a receiver closure.
/// Discards any `UiCommand::Open` messages and returns `Some(UiCommand::Quit)` immediately
/// if a quit command is encountered, or `None` if all queued commands were drained without quitting.
pub fn drain_ui_commands_from<F>(mut try_recv: F) -> Option<UiCommand>
where
    F: FnMut() -> Option<UiCommand>,
{
    while let Some(cmd) = try_recv() {
        match cmd {
            UiCommand::Open => continue,
            UiCommand::Quit => return Some(UiCommand::Quit),
        }
    }
    None
}

/// Drains any queued `UiCommand::Open` messages from the unbounded receiver that arrived
/// while the settings window was open, stopping immediately and returning `Some(UiCommand::Quit)`
/// if a quit command is encountered.
pub fn drain_ui_open_commands(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<UiCommand>,
) -> Option<UiCommand> {
    drain_ui_commands_from(|| match rx.try_recv() {
        Ok(cmd) => Some(cmd),
        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => Some(UiCommand::Quit),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty) => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_close_window_by_hwnd_rejects_zero() {
        assert!(!close_window_by_hwnd(0));
    }

    #[test]
    fn test_drain_ui_commands_empty() {
        let result = drain_ui_commands_from(|| None);
        assert_eq!(result, None);
    }

    #[test]
    fn test_drain_ui_commands_discards_open_messages() {
        let mut queue = vec![UiCommand::Open, UiCommand::Open, UiCommand::Open].into_iter();
        let result = drain_ui_commands_from(|| queue.next());
        assert_eq!(result, None);
    }

    #[test]
    fn test_drain_ui_commands_preserves_and_returns_quit() {
        let mut queue = vec![
            UiCommand::Open,
            UiCommand::Open,
            UiCommand::Quit,
            UiCommand::Open,
        ]
        .into_iter();
        let result = drain_ui_commands_from(|| queue.next());
        assert_eq!(result, Some(UiCommand::Quit));
    }

    #[tokio::test]
    async fn test_drain_ui_open_commands_unbounded_channel() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<UiCommand>();
        tx.send(UiCommand::Open).unwrap();
        tx.send(UiCommand::Open).unwrap();
        assert_eq!(drain_ui_open_commands(&mut rx), None);

        tx.send(UiCommand::Open).unwrap();
        tx.send(UiCommand::Quit).unwrap();
        tx.send(UiCommand::Open).unwrap();
        assert_eq!(drain_ui_open_commands(&mut rx), Some(UiCommand::Quit));
    }
}
