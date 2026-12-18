//! errors module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use wasm_bindgen::prelude::*;

/// 保存失敗を利用者へ通知する共通メッセージ（機微情報は含めない）。
pub(crate) const SAVE_ERROR_MESSAGE: &str =
    "保存に失敗しました。ブラウザの設定または空き容量を確認してください。";

/// 保存失敗通知の送信先（ADR-0164 のリスナー競合を解消する）。
///
/// 送信先ごとにイベント名を分ける。リスナーは Owner 破棄時に解除するが、
/// 同じイベントを両画面が購読すると status が競合するため送信先で分ける。
/// イベントへ載せるのは送信先を表すイベント名だけで、本文・値・キー名は
/// 含めない（ADR-0154 の redaction 方針を維持）。
#[derive(Clone, Copy)]
pub(crate) enum SaveErrorTarget {
    /// Reader の保存失敗通知は wasm ビルドだけが発行する（native の Reader は stub）。
    #[cfg(target_arch = "wasm32")]
    Reader,
    Editor,
}

impl SaveErrorTarget {
    /// 各画面のリスナーが購読するイベント名。
    pub(crate) fn event_name(self) -> &'static str {
        match self {
            #[cfg(target_arch = "wasm32")]
            Self::Reader => "openrustbooks:save-error:reader",
            Self::Editor => "openrustbooks:save-error:editor",
        }
    }
}

/// Reader の操作失敗を console.error へ操作名だけの固定文言で通知する。
///
/// 生エラー（JsValue / CoreError の Debug や to_string）はパス・本文・URL を
/// 含み得るため渡さない（ADR-0098 / 0103 / 0154）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn report_reader_error(operation: &str) {
    web_sys::console::error_1(&JsValue::from_str(&format!("openrustbooks: {operation}")));
}

/// ファイル読込失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const FILE_READ_FAILED_MESSAGE: &str =
    "ファイルの読み込みに失敗しました。もう一度お試しください。";
/// EPUB オープン失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const EPUB_OPEN_FAILED_MESSAGE: &str =
    "EPUB を開けませんでした。形式が未対応かファイルが破損している可能性があります。";
/// 章一覧の読込失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const CHAPTER_LIST_FAILED_MESSAGE: &str = "章一覧を読み込めませんでした。";
/// 章描画の失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const CHAPTER_RENDER_FAILED_MESSAGE: &str = "章を表示できませんでした。";
/// リンク解決の失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const LINK_RESOLUTION_FAILED_MESSAGE: &str = "リンクを解決できませんでした。";
/// 目次の解析失敗の status 固定文言（生エラー・href は出さない）。
#[cfg(target_arch = "wasm32")]
pub(crate) const TOC_PARSE_FAILED_MESSAGE: &str = "目次を読み込めませんでした。";
/// ランドマークの解析失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const LANDMARK_PARSE_FAILED_MESSAGE: &str = "ランドマークを読み込めませんでした。";
/// ページ一覧の解析失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
pub(crate) const PAGE_LIST_PARSE_FAILED_MESSAGE: &str = "ページ一覧を読み込めませんでした。";
/// 現在値保護でバックアップの表示設定を復元しなかった場合の status 固定文言。
/// 設定値・キー・パスは載せない。
#[cfg(target_arch = "wasm32")]
pub(crate) const SETTINGS_PRESERVED_MESSAGE: &str =
    "表示設定は現在の値を保持しました。バックアップの表示設定は復元されていません。";

/// localStorage の保存失敗をコンソールと status に通知する。
///
/// wasm では tracing の出力が確認しづらいため `console.error` を使う。
/// save 関数は `set_status` を直接持たないので、window へのカスタムイベントで
/// 送信先の画面へ伝え、そこで status を更新する。通常の `Event` を使い、
/// 本文・値・キー名はイベントにも固定文言にも載せない。
pub(crate) fn report_save_failure(context: &str, target: SaveErrorTarget) {
    web_sys::console::error_1(&JsValue::from_str(&format!(
        "openrustbooks: {context} の保存に失敗しました"
    )));
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new(target.event_name())
    {
        let _ = window.dispatch_event(&event);
    }
}

// 容量超過で削除した件数・残件数・再保存結果を Reader のリスナーへ渡す一時領域。
//
// `dispatch_event` は同期なので、ペイロードは thread_local に置き、リスナーが
// 読み取った時点でクリアする。イベント自体は常に素の `Event` のままで、
// キー名・ファイル名・生エラーは一切載せない（数値と成否だけを渡す）。
// `Event` 型をこの領域へ保持しないこと（ADR-0164 の event 分離を崩さない）。
#[cfg(target_arch = "wasm32")]
thread_local! {
    static POSITION_PRUNE_NOTICE: std::cell::Cell<Option<(usize, usize, bool)>> =
        std::cell::Cell::new(None);
}

/// リスナーが削除通知のペイロードを読み取り、同時にクリアする。
#[cfg(target_arch = "wasm32")]
pub(crate) fn take_position_prune_notice() -> Option<(usize, usize, bool)> {
    POSITION_PRUNE_NOTICE.take()
}

/// 削除通知のペイロードから利用者向け status 文言を作る（数値のみ）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn position_prune_status(deleted: usize, remaining: usize, saved: bool) -> String {
    if saved {
        format!(
            "空き容量を確保するため古い読書位置を {deleted} 件削除しました（残り {remaining} 件）。バックアップはエクスポートから保存できます。"
        )
    } else {
        format!(
            "空き容量不足で読書位置を {deleted} 件削除しましたが保存できませんでした（残り {remaining} 件）。"
        )
    }
}

/// 容量超過による古い位置の削除結果を console と Reader の status へ通知する。
///
/// `SaveErrorTarget::Reader` と同じカスタムイベントで status へ届けるが、
/// 文言は保存失敗の固定文言とは別で、数値（削除件数・残件数・成否）だけを
/// thread_local 経由で渡す。`dispatch_event` 後にペイロードを必ずクリアし、
/// リスナーが居ない場合も次回通知へ持ち越さない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn report_position_prune(deleted: usize, remaining: usize, saved: bool) {
    if saved {
        web_sys::console::log_1(&JsValue::from_str(&format!(
            "openrustbooks: 読書位置を {deleted} 件削除しました（残り {remaining} 件）"
        )));
    } else {
        web_sys::console::error_1(&JsValue::from_str(&format!(
            "openrustbooks: 空き容量不足で読書位置を {deleted} 件削除しましたが保存できませんでした（残り {remaining} 件）"
        )));
    }
    POSITION_PRUNE_NOTICE.set(Some((deleted, remaining, saved)));
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new(SaveErrorTarget::Reader.event_name())
    {
        let _ = window.dispatch_event(&event);
    }
    // dispatch_event は同期。リスナーが take 済みでも必ずクリアする。
    POSITION_PRUNE_NOTICE.set(None);
}

/// 設定コマンド共通のエラー。Promise reject が Object なら `code` だけを取り、
/// 生 `message`（設定値・パス・秘密情報を含み得る）は保持しない（ADR-0269 / 0226）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandError {
    pub(crate) code: String,
}

impl CommandError {
    /// code ごとの固定日本語文言。生 message は status へ出さない。
    pub(crate) fn status_message(&self) -> &'static str {
        match self.code.as_str() {
            "CONFIG_CONFLICT" => {
                "設定が他の更新と競合しました。再読み込みしてからもう一度お試しください。"
            }
            "CONFIG_VALIDATION" => "設定値が正しくありません。入力内容を確認してください。",
            "CONFIG_STORAGE" => {
                "設定の保存に失敗しました。しばらくしてからもう一度お試しください。"
            }
            "CONFIG_LOAD_FAILED" => {
                "設定ファイルを読み込めませんでした。読み込み失敗のため保存は無効です。config.toml を確認してください。"
            }
            "AI_PROVIDER" => {
                "AI 機能の処理に失敗しました。しばらくしてからもう一度お試しください。"
            }
            // 未知 code は code 文字列自体を出さず、安全な既定文言へ落とす（現状維持）。
            _ => "設定を保存できませんでした。",
        }
    }
}

#[cfg(test)]
mod command_error_tests {
    use super::CommandError;

    fn error(code: &str) -> CommandError {
        CommandError {
            code: code.to_string(),
        }
    }

    #[test]
    fn status_message_uses_fixed_text_for_known_codes() {
        assert_eq!(
            error("CONFIG_CONFLICT").status_message(),
            "設定が他の更新と競合しました。再読み込みしてからもう一度お試しください。"
        );
        assert_eq!(
            error("CONFIG_VALIDATION").status_message(),
            "設定値が正しくありません。入力内容を確認してください。"
        );
        assert_eq!(
            error("CONFIG_STORAGE").status_message(),
            "設定の保存に失敗しました。しばらくしてからもう一度お試しください。"
        );
        assert_eq!(
            error("CONFIG_LOAD_FAILED").status_message(),
            "設定ファイルを読み込めませんでした。読み込み失敗のため保存は無効です。config.toml を確認してください。"
        );
        assert_eq!(
            error("AI_PROVIDER").status_message(),
            "AI 機能の処理に失敗しました。しばらくしてからもう一度お試しください。"
        );
    }

    /// desktop が返し得る code はすべて固定文言を持ち、既定文言へ落ちないこと。
    #[test]
    fn all_desktop_codes_have_dedicated_messages() {
        let fallback = error("__unknown__").status_message();
        for code in [
            "CONFIG_CONFLICT",
            "CONFIG_VALIDATION",
            "CONFIG_STORAGE",
            "CONFIG_LOAD_FAILED",
            "AI_PROVIDER",
        ] {
            let message = error(code).status_message();
            assert_ne!(
                message, fallback,
                "desktop code {code} が既定文言へ落ちている"
            );
            assert!(!message.contains(code), "code {code} が文言へ漏れている");
        }
    }

    #[test]
    fn unknown_code_falls_back_to_safe_message_without_echoing_code() {
        let secret_code = "sk-leak-host-body";
        let message = error(secret_code).status_message();

        assert_eq!(message, "設定を保存できませんでした。");
        assert!(!message.contains(secret_code));
    }
}
