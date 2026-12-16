use std::sync::Arc;

use discord_context_mcp::app_state::{
    close_window_by_hwnd, drain_ui_commands_from, drain_ui_open_commands, AppState, UiCommand,
};
use discord_context_mcp::config::Config;
use discord_context_mcp::db::open_db;

fn test_state() -> (tempfile::TempDir, tokio::runtime::Runtime, AppState) {
    let tmp = tempfile::tempdir().expect("temp dir");
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let config = Config {
        data_dir: tmp.path().to_path_buf(),
        log_dir: tmp.path().to_path_buf(),
        port: 0,
        autostart: false,
        gateway_enabled: false,
        allow_writes: false,
    };
    let db = Arc::new(open_db(tmp.path()).expect("db"));
    let state = AppState::new(config, db, false, rt.handle().clone());
    (tmp, rt, state)
}

#[test]
fn show_native_window_without_a_handle_is_a_no_op() {
    let (_tmp, _rt, state) = test_state();

    assert!(!state.show_native_window());
    state.set_window_hwnd(0);
    assert!(!state.show_native_window());

    #[cfg(not(windows))]
    {
        // No native window API on other platforms.
        state.set_window_hwnd(42);
        assert!(!state.show_native_window());
    }
}

#[cfg(windows)]
#[test]
fn show_window_by_hwnd_rejects_zero() {
    assert!(!discord_context_mcp::app_state::show_window_by_hwnd(0));
}

#[test]
fn close_native_window_without_a_handle_is_a_no_op() {
    let (_tmp, _rt, state) = test_state();

    assert!(!state.close_native_window());
    state.set_window_hwnd(0);
    assert!(!state.close_native_window());

    assert!(!close_window_by_hwnd(0));
}

#[test]
fn drain_ui_commands_discards_open_and_preserves_quit() {
    let mut empty_stream = vec![].into_iter();
    assert_eq!(drain_ui_commands_from(|| empty_stream.next()), None);

    let mut open_stream = vec![UiCommand::Open, UiCommand::Open].into_iter();
    assert_eq!(drain_ui_commands_from(|| open_stream.next()), None);

    let mut quit_stream = vec![
        UiCommand::Open,
        UiCommand::Open,
        UiCommand::Quit,
        UiCommand::Open,
    ]
    .into_iter();
    assert_eq!(
        drain_ui_commands_from(|| quit_stream.next()),
        Some(UiCommand::Quit)
    );
}

#[tokio::test]
async fn drain_ui_open_commands_with_mpsc_channel() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<UiCommand>();
    tx.send(UiCommand::Open).unwrap();
    tx.send(UiCommand::Open).unwrap();
    assert_eq!(drain_ui_open_commands(&mut rx), None);

    tx.send(UiCommand::Open).unwrap();
    tx.send(UiCommand::Quit).unwrap();
    tx.send(UiCommand::Open).unwrap();
    assert_eq!(drain_ui_open_commands(&mut rx), Some(UiCommand::Quit));
}

#[cfg(windows)]
#[test]
fn show_window_by_hwnd_unhides_a_real_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindowVisible, CW_USEDEFAULT, WS_OVERLAPPEDWINDOW,
    };

    // The built-in STATIC class needs no registration and no extra crate feature.
    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();

    // Create a real top-level window without WS_VISIBLE, so it starts hidden.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null(), "CreateWindowExW failed");
    assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0, "window must start hidden");

    let (_tmp, _rt, state) = test_state();
    state.set_window_hwnd(hwnd as isize);
    assert_eq!(state.window_hwnd(), hwnd as isize);

    assert!(discord_context_mcp::app_state::show_window_by_hwnd(hwnd as isize));
    assert_ne!(unsafe { IsWindowVisible(hwnd) }, 0, "window must be visible");
    assert!(state.show_native_window(), "AppState must delegate to ShowWindow");

    unsafe { DestroyWindow(hwnd) };
    assert!(
        !discord_context_mcp::app_state::show_window_by_hwnd(hwnd as isize),
        "a destroyed window handle must be rejected"
    );
}

#[cfg(windows)]
#[test]
fn close_window_by_hwnd_posts_wm_close_to_a_real_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, CW_USEDEFAULT, WS_OVERLAPPEDWINDOW,
    };

    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null(), "CreateWindowExW failed");

    let (_tmp, _rt, state) = test_state();
    state.set_window_hwnd(hwnd as isize);

    assert!(state.close_native_window());

    unsafe { DestroyWindow(hwnd) };
    assert!(!close_window_by_hwnd(hwnd as isize));
}

#[cfg(windows)]
#[test]
fn pump_pending_win32_messages_dispatches_posted_wm_close() {
    use discord_context_mcp::ui::pump_pending_win32_messages;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, IsWindow, PostMessageW, CW_USEDEFAULT, WM_CLOSE, WS_OVERLAPPEDWINDOW,
    };

    // The built-in STATIC class needs no registration and no extra crate feature.
    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null(), "CreateWindowExW failed");
    assert_ne!(
        unsafe { IsWindow(hwnd) },
        0,
        "window must exist before WM_CLOSE is posted"
    );

    // WM_CLOSE is queued, so the window still exists until the message is
    // dispatched through the thread's message pump.
    assert_ne!(
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) },
        0,
        "PostMessageW failed"
    );
    assert_ne!(
        unsafe { IsWindow(hwnd) },
        0,
        "a posted WM_CLOSE must not destroy the window synchronously"
    );

    pump_pending_win32_messages();

    // Dispatching WM_CLOSE to DefWindowProcW calls DestroyWindow.
    assert_eq!(
        unsafe { IsWindow(hwnd) },
        0,
        "pumping must dispatch WM_CLOSE so DefWindowProcW destroys the window"
    );
}
