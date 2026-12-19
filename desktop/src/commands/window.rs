//! Window management commands.

use crate::commands::{ipc_error, ipc_message};
use openrustbooks_core::{CoreError, CoreResult};
use tauri::{WebviewWindow, command};

/// ウィンドウタイトルの最大文字数。OS ウィンドウマネージャへの過大入力を防ぐ。
const MAX_WINDOW_TITLE_CHARS: usize = 256;

/// IPC から渡されたウィンドウタイトルを検証する（fail-closed）。
///
/// 制御文字（NUL / CR / LF / ESC 等）および上限超えを拒否する。
fn validate_window_title(title: &str) -> CoreResult<&str> {
    if title.chars().count() > MAX_WINDOW_TITLE_CHARS {
        return Err(CoreError::validation("Window title exceeds maximum length"));
    }
    if title.chars().any(char::is_control) {
        return Err(CoreError::validation(
            "Window title must not contain control characters",
        ));
    }
    Ok(title)
}

/// Close window
#[command]
pub fn close_window(window: WebviewWindow) -> Result<(), String> {
    // tauri::Error の Display は内部情報を含み得るため IPC へ出さない。
    window
        .close()
        .map_err(|_| ipc_message("WINDOW_INTERNAL").to_string())
}

/// Set window title
#[command]
pub fn set_title(window: WebviewWindow, title: String) -> Result<(), String> {
    let title = validate_window_title(&title).map_err(ipc_error)?;
    window
        .set_title(title)
        .map_err(|_| ipc_message("WINDOW_INTERNAL").to_string())
}

/// Get window state
#[command]
pub fn get_window_state(window: WebviewWindow) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "maximized": window.is_maximized().unwrap_or(false),
        "minimized": window.is_minimized().unwrap_or(false),
        "fullscreen": window.is_fullscreen().unwrap_or(false),
        "visible": window.is_visible().unwrap_or(false),
        "width": window.inner_size().map(|s| s.width).unwrap_or(0),
        "height": window.inner_size().map(|s| s.height).unwrap_or(0),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_window_title_accepts_normal_and_boundary_titles() {
        assert_eq!(
            validate_window_title("openrustbooks").unwrap(),
            "openrustbooks"
        );
        assert_eq!(
            validate_window_title("日本語タイトル").unwrap(),
            "日本語タイトル"
        );
        assert_eq!(validate_window_title("").unwrap(), "");
        let boundary = "あ".repeat(MAX_WINDOW_TITLE_CHARS);
        assert_eq!(validate_window_title(&boundary).unwrap(), boundary);
    }

    #[test]
    fn validate_window_title_rejects_control_chars_and_excess_length() {
        for bad in [
            "bad\0title",
            "line1\nline2",
            "line1\rline2",
            "esc\x1b[31mred",
            "\tindent",
        ] {
            assert!(
                matches!(validate_window_title(bad), Err(CoreError::Validation(_))),
                "control char title must be rejected: {bad:?}"
            );
        }
        let too_long = "a".repeat(MAX_WINDOW_TITLE_CHARS + 1);
        assert!(matches!(
            validate_window_title(&too_long),
            Err(CoreError::Validation(_))
        ));
    }
}
