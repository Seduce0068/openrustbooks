//! reader_images module (split from web/src/lib.rs).

#[cfg(target_arch = "wasm32")]
use crate::reader_navigation::{scroll_content_to_top, scroll_to_fragment};
#[cfg(target_arch = "wasm32")]
use crate::reader_progress::{
    content_scroll_left, content_scroll_top, saved_scroll_left, scroll_position_matches,
    set_content_scroll_left, set_content_scroll_top,
};
#[cfg(target_arch = "wasm32")]
use crate::storage::{SavedPosition, SharedPositionKey, now_millis, save_position};
// Shared crate-level imports used by this module.
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::WasmEpubBook;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::wasm::sanitize_svg_wasm;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// 画像の読み込み待ちの上限（ミリ秒）。
#[cfg(target_arch = "wasm32")]
pub(crate) const IMAGE_SETTLE_MS: f64 = 2000.0;

/// `resolve_images()` が Blob URL を設定した `<img>` に付与する描画識別子。
/// error リスナーが現在の描画の画像かを判定するために使う（ADR-0225）。
#[cfg(target_arch = "wasm32")]
pub(crate) const IMAGE_RENDER_GENERATION_ATTRIBUTE: &str = "data-render-generation";
#[cfg(target_arch = "wasm32")]
pub(crate) const IMAGE_RENDER_CHAPTER_ATTRIBUTE: &str = "data-render-chapter";
/// 読み込み失敗の `error` を受け取った画像に付与する印。
#[cfg(target_arch = "wasm32")]
pub(crate) const IMAGE_ERROR_ATTRIBUTE: &str = "data-image-error";

/// error イベントの対象が現在の描画で生成された Blob URL 画像かどうか。
///
/// 章切替や Blob URL の revoke で古い画像の error が届いても、生成時の
/// generation / chapter が現在値と一致しなければ記録しない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn is_current_render_image(
    image: &web_sys::HtmlImageElement,
    generation: u32,
    chapter_index: usize,
) -> bool {
    let matches_generation = image
        .get_attribute(IMAGE_RENDER_GENERATION_ATTRIBUTE)
        .and_then(|value| value.parse::<u32>().ok())
        == Some(generation);
    let matches_chapter = image
        .get_attribute(IMAGE_RENDER_CHAPTER_ATTRIBUTE)
        .and_then(|value| value.parse::<usize>().ok())
        == Some(chapter_index);
    matches_generation && matches_chapter
}

/// HTML 中の `<img>` のうち、`src` 属性を持つものだけを数える。
///
/// `resolve_images()` は解決できなかった画像から `src` を削除するため、
/// `<img` を単純に数えると実際より多く見積もり、位置復元が上限まで
/// 無駄に待つ。属性名の大文字小文字・`=` 前後の空白・クォートを許容して
/// タグ単位で走査する。属性値（クォート内）の文字は属性名として数えない。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn count_images_with_src(html: &str) -> usize {
    /// HTML の属性区切り空白（U+0009/000A/000C/000D/0020）。
    fn is_space(byte: u8) -> bool {
        matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ')
    }

    let bytes = html.as_bytes();
    let mut count = 0_usize;
    let mut cursor = 0_usize;
    while cursor + 4 <= bytes.len() {
        if !bytes[cursor..cursor + 4].eq_ignore_ascii_case(b"<img") {
            cursor += 1;
            continue;
        }
        let name_end = cursor + 4;
        // `<image>` などの別タグを誤検出しない。
        if name_end >= bytes.len()
            || !(is_space(bytes[name_end]) || bytes[name_end] == b'/' || bytes[name_end] == b'>')
        {
            cursor = name_end;
            continue;
        }
        // タグ末尾を探す。クォート内の `>` は属性値の一部なので終端にしない。
        let mut end = name_end;
        let mut quote = None;
        while end < bytes.len() {
            let byte = bytes[end];
            if let Some(quoted) = quote {
                if byte == quoted {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'>' {
                break;
            }
            end += 1;
        }
        // 属性名 `src` を探す。直前が空白または閉じクォートで、直後が区切りなら一致。
        // クォート内は属性値なので、そこに " src " があっても無視する。
        let mut position = name_end;
        let mut quote = None;
        let mut has_src = false;
        while position < end {
            let byte = bytes[position];
            let mut at_boundary = is_space(byte);
            if let Some(quoted) = quote {
                if byte == quoted {
                    quote = None;
                    at_boundary = true;
                } else {
                    position += 1;
                    continue;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
                position += 1;
                continue;
            }
            if at_boundary
                && position + 4 <= end
                && bytes[position + 1..position + 4].eq_ignore_ascii_case(b"src")
            {
                let after = position + 4;
                if after >= end
                    || is_space(bytes[after])
                    || matches!(bytes[after], b'=' | b'/' | b'>')
                {
                    has_src = true;
                    break;
                }
            }
            position += 1;
        }
        if has_src {
            count += 1;
        }
        cursor = end.saturating_add(1).min(bytes.len());
    }
    count
}

/// 本文の画像が DOM に現れ、すべて読み込みを終えたか判定する。
///
/// `expected` は設定した HTML のうち `src` を持つ `img` の数。本文の更新は
/// 非同期に DOM へ反映されるため、数が揃うまでは未確定として扱う。`src` が
/// 無い画像（解決できず除去したもの）は数えず、待たない。
///
/// 完了判定は `complete()` だけでは不十分。`complete()` は `src` 未設定・空・
/// broken・画像読み込み無効でも `true` を返すため、通常は自然サイズが未確定の
/// 画像を見逃さないよう `natural_width() > 0` も要求する（位置復元は自然サイズに
/// 依存）。ただし壊れた画像は `complete()` が `true` でも自然幅が 0 のままで、
/// 上限まで待たされるため、document の error リスナーが失敗を記録した画像だけ
/// 自然幅 0 を許容する（ADR-0225）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn images_settled(expected: usize) -> bool {
    let Some(window) = web_sys::window() else {
        return true;
    };
    let Some(document) = window.document() else {
        return true;
    };
    let Ok(images) = document.query_selector_all(".reader-html img") else {
        return expected == 0;
    };
    let mut with_source = 0_usize;
    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        if image.get_attribute("src").is_none() {
            continue;
        }
        with_source += 1;
        // 通常画像は自然幅が確定するまで待つ。error 済みの画像だけを豁免する。
        let errored = image.get_attribute(IMAGE_ERROR_ATTRIBUTE).as_deref() == Some("1");
        if !image.complete() || (image.natural_width() == 0 && !errored) {
            return false;
        }
    }
    with_source >= expected
}

/// 次の描画フレームで位置を適用し、実際の位置を保存する。
///
/// 本文の更新は非同期に DOM へ反映されるため、更新直後に
/// `getElementById` やスクロール位置の設定を行うと対象が古いことがある。
/// スクロール位置はレイアウトが終わるまで反映されないことがあるため、
/// 数フレームまで再試行する。
/// 位置の適用に必要な状態。再試行の間で共有するため `Clone` を持つ。
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub(crate) struct PositionApplyCtx {
    pub(crate) chapter_index: usize,
    pub(crate) fragment: Option<String>,
    pub(crate) scroll_top: Option<i32>,
    pub(crate) scroll_left: Option<i32>,
    pub(crate) vertical: bool,
    pub(crate) expected_images: usize,
    pub(crate) position_key: SharedPositionKey,
    /// 位置の適用中フラグ。適用中のスクロール保存を抑制する。
    pub(crate) applying: std::rc::Rc<std::cell::Cell<bool>>,
    /// 位置の適用を完了した時刻。適用直後のスクロール保存を抑制する。
    pub(crate) last_apply_time: std::rc::Rc<std::cell::Cell<f64>>,
    /// 章描画の世代。古い適用コールバックが新しい章を壊さないようにする。
    pub(crate) generation: u32,
    /// 現在の世代を保持する共有カウンタ。
    pub(crate) current_generation: std::rc::Rc<std::cell::Cell<u32>>,
    /// 状態メッセージの更新用（巨大画像の警告に使う）。
    pub(crate) set_status: std::rc::Rc<dyn Fn(String)>,
    /// 巨大画像を縮小するか（既定オフ）。
    pub(crate) downscale_images: bool,
    /// 生成した Blob URL の管理リスト。
    pub(crate) object_urls: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    /// 縮小 JPEG の品質（パーセント）。
    pub(crate) jpeg_quality: usize,
}

/// 縮小後の Blob URL を `src` に設定し、実際に読み込まれた後に完了シグナルを付与する。
///
/// `load` リスナーを `src` の差し替えより前に登録することで、差し替えた画像の
/// 読み込み完了を取りこぼさない。E2E は `data-downscaled="1"` を待つ。
#[cfg(target_arch = "wasm32")]
pub(crate) fn set_downscaled_src(image: &web_sys::HtmlImageElement, url: &str) {
    let target = image.clone();
    let on_load = Closure::once_into_js(move || {
        let _ = target.set_attribute("data-downscaled", "1");
    });
    let _ = image.add_event_listener_with_callback("load", on_load.unchecked_ref());
    let _ = image.set_attribute("src", url);
}

/// 巨大画像を Canvas で縮小し、Blob URL を差し替える。
///
/// CSS の `max-width: 100%` で表示幅が決まる画像（自然幅が本文領域より大きい
/// もの）だけを対象にする。狭い画像を縮小すると表示サイズが変わり、
/// スクロール位置補正が壊れるため除外する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn downscale_large_images(
    object_urls: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    jpeg_quality: usize,
    attempt: u32,
    generation: u32,
    current_generation: std::rc::Rc<std::cell::Cell<u32>>,
) {
    const DOWNSCALE_THRESHOLD: u32 = 4000;
    const MIN_MAX_DIMENSION: u32 = 2000;
    const NATURAL_SIZE_RETRY_LIMIT: u32 = 20;
    const NATURAL_SIZE_RETRY_MS: i32 = 100;
    // 章が切り替わった後の遅延処理は、古い DOM・URL リストへ触れない。
    if generation != current_generation.get() {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(images) = document.query_selector_all(".reader-html img") else {
        return;
    };
    let Ok(Some(content)) = document.query_selector(".reader-content") else {
        return;
    };
    let content_width = content.client_width().max(0) as u32;
    let max_dimension = MIN_MAX_DIMENSION.max(content_width);
    // 自然サイズが未確定の巨大画像候補が一枚でもあれば、今回はスキップして
    // 呼び出し単位で高々一度だけ再スケジュールする。
    let mut needs_retry = false;

    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        // 縮小済みの画像は対象外（再試行時の二重縮小を防ぐ）。
        if image.get_attribute("data-downscaled").as_deref() == Some("1") {
            continue;
        }
        let width = image.natural_width();
        let height = image.natural_height();
        // 4000px 超の候補でも、自然サイズが未確定（読み込み中）なら縮小できない。
        // 永久スキップを避けるため、今回は見送って後で再スケジュールする。
        if width == 0 || height == 0 {
            needs_retry = true;
            continue;
        }
        if width <= DOWNSCALE_THRESHOLD && height <= DOWNSCALE_THRESHOLD {
            continue;
        }
        // 表示幅が自然幅に依存する画像は縮小しない（レイアウト変化を避ける）。
        if width <= content_width {
            continue;
        }
        let scale = max_dimension as f64 / width.max(height) as f64;
        let target_width = (width as f64 * scale).round().max(1.0) as u32;
        let target_height = (height as f64 * scale).round().max(1.0) as u32;
        let Ok(canvas) = document.create_element("canvas") else {
            continue;
        };
        let Ok(canvas) = canvas.dyn_into::<web_sys::HtmlCanvasElement>() else {
            continue;
        };
        canvas.set_width(target_width);
        canvas.set_height(target_height);
        let Ok(Some(context)) = canvas.get_context("2d") else {
            continue;
        };
        let Ok(context) = context.dyn_into::<web_sys::CanvasRenderingContext2d>() else {
            continue;
        };
        if context
            .draw_image_with_html_image_element_and_dw_and_dh(
                &image,
                0.0,
                0.0,
                target_width as f64,
                target_height as f64,
            )
            .is_err()
        {
            continue;
        }
        let old_url = image.get_attribute("src").unwrap_or_default();
        // 元画像の MIME は resolve_images が付けた属性から得る。blob URL の
        // fetch はハングし得るため使わない。属性が無い/不正なら PNG を既定とし、
        // JPEG / WebP は属性経由で同じ形式のまま再エンコードする。
        let mime = image
            .get_attribute("data-source-mime")
            .filter(|value| matches!(value.as_str(), "image/jpeg" | "image/png" | "image/webp"))
            .unwrap_or_else(|| "image/png".to_string());
        let urls = std::rc::Rc::clone(&object_urls);
        let target = image.clone();
        let generation_cell = std::rc::Rc::clone(&current_generation);
        let callback = Closure::once_into_js(move |blob: web_sys::Blob| {
            let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
                return;
            };
            // 描画世代が変わっていたら、作った URL を即座に破棄して
            // 古い画像・URL リストへ触れない（リークと二重 revoke を防ぐ）。
            if generation_cell.get() != generation {
                let _ = web_sys::Url::revoke_object_url(&url);
                return;
            }
            set_downscaled_src(&target, &url);
            urls.borrow_mut().push(url);
            if !old_url.is_empty() {
                let _ = web_sys::Url::revoke_object_url(&old_url);
            }
        });
        let callback: js_sys::Function = callback.unchecked_into();
        if mime == "image/jpeg" {
            // JPEG は品質を明示してブラウザ依存の既定値を避ける。
            let options = js_sys::Object::new();
            if js_sys::Reflect::set(
                &options,
                &JsValue::from_str("quality"),
                &JsValue::from_f64(jpeg_quality as f64 / 100.0),
            )
            .is_ok()
            {
                let _ = canvas.to_blob_with_type_and_encoder_options(
                    &callback,
                    &mime,
                    &JsValue::from(options),
                );
            }
        } else {
            let _ = canvas.to_blob_with_type(&callback, &mime);
        }
    }

    if needs_retry && attempt < NATURAL_SIZE_RETRY_LIMIT {
        let urls = std::rc::Rc::clone(&object_urls);
        let current = std::rc::Rc::clone(&current_generation);
        let retry = Closure::once_into_js(move || {
            if current.get() != generation {
                return;
            }
            let urls = std::rc::Rc::clone(&urls);
            let current = std::rc::Rc::clone(&current);
            wasm_bindgen_futures::spawn_local(async move {
                downscale_large_images(urls, jpeg_quality, attempt + 1, generation, current).await;
            });
        });
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            retry.unchecked_ref(),
            NATURAL_SIZE_RETRY_MS,
        );
    }
}

/// 本文の巨大画像を検出する（閾値より大きい場合のみ警告）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn find_large_image() -> Option<String> {
    const LARGE_IMAGE_THRESHOLD: u32 = 4000;
    let document = web_sys::window()?.document()?;
    let images = document.query_selector_all(".reader-html img").ok()?;
    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        let width = image.natural_width();
        let height = image.natural_height();
        if width > LARGE_IMAGE_THRESHOLD || height > LARGE_IMAGE_THRESHOLD {
            return Some(format!(
                "大きな画像を検出しました（{width}x{height}）。警告のみで縮小は実行されません。より小さい画像を使用してください。"
            ));
        }
    }
    None
}

/// OS/ブラウザで「動きを減らす」設定が有効かどうか。
///
/// E2E が emulation を動的に切り替えるため、起動時にキャッシュせず
/// 位置を適用するたびに毎回読み直す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn prefers_reduced_motion() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    match window.match_media("(prefers-reduced-motion: reduce)") {
        Ok(Some(query)) => query.matches(),
        Ok(None) | Err(_) => false,
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_position_after_render(ctx: PositionApplyCtx) {
    let deadline = now_millis() + IMAGE_SETTLE_MS;
    apply_position_frame(ctx, 0, deadline);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_position_frame(ctx: PositionApplyCtx, attempt: u32, deadline: f64) {
    // より新しい章の描画が始まっていたら、画像待ちループに入る前にも
    // 破棄する（古い描画のループが無駄に回り続けるのを防ぐ）。
    if ctx.generation != ctx.current_generation.get() {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    // 画像の読み込みで本文の高さが変わると、同じ scrollTop が別の内容を指す。
    // 画像が DOM に現れて確定するまで（上限付きで）位置の適用を待つ。
    if !images_settled(ctx.expected_images) && now_millis() < deadline {
        let next = ctx.clone();
        let callback = Closure::once_into_js(move || {
            apply_position_frame(next, attempt, deadline);
        });
        let _ = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
        return;
    }
    let callback = Closure::once_into_js(move || {
        // より新しい章の描画が始まっていたら、古い適用は破棄する。
        // 連続した章移動で前の章の先頭リセットが新しい章に効くのを防ぐ。
        if ctx.generation != ctx.current_generation.get() {
            return;
        }
        match ctx.fragment.as_deref() {
            Some(fragment) => scroll_to_fragment(fragment),
            None => {
                if ctx.vertical {
                    match ctx.scroll_left {
                        Some(offset) if offset != 0 => set_content_scroll_left(offset),
                        _ => scroll_content_to_top(),
                    }
                } else {
                    match ctx.scroll_top {
                        Some(offset) if offset > 0 => set_content_scroll_top(offset),
                        _ => scroll_content_to_top(),
                    }
                }
            }
        }
        let actual_top = content_scroll_top();
        let actual_left = content_scroll_left();
        let wanted_top = ctx.scroll_top.unwrap_or(0);
        let wanted_left = ctx.scroll_left.unwrap_or(0);
        // 要求した位置に届いていない場合は再試行する。スクロール位置は
        // レイアウトが終わるまで反映されないことがあるため。
        // フラグメント移動でも、画像のレイアウト確定前に scrollIntoView が
        // 走ると 0 のままになるため再試行する。
        // Reduce では画像確定待ちの後に 1 回だけ適用し、この再試行ループを
        // 回さない（位置保存や後始末は従来どおり必ず通す）。
        let reduced_motion = prefers_reduced_motion();
        let fragment_not_applied = ctx.fragment.is_some()
            && if ctx.vertical {
                actual_left == 0
            } else {
                actual_top == 0
            };
        if !reduced_motion && ctx.fragment.is_some() && fragment_not_applied && attempt < 12 {
            // 画像のレイアウトが確定する前に scrollTop を設定すると 0 のまま
            // になるため、1 フレーム相当の間隔を空けて再試行する。
            let next = ctx.clone();
            let retry = Closure::once_into_js(move || {
                apply_position_frame(next, attempt + 1, deadline);
            });
            if let Some(retry_window) = web_sys::window() {
                let _ = retry_window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    retry.unchecked_ref(),
                    16,
                );
            }
            return;
        }
        if !reduced_motion
            && ctx.fragment.is_none()
            && !scroll_position_matches(
                ctx.vertical,
                actual_top,
                wanted_top,
                actual_left,
                wanted_left,
            )
            && attempt < 3
        {
            apply_position_frame(ctx.clone(), attempt + 1, deadline);
            return;
        }
        // フラグメント移動のときだけ、適用後の位置を保存する。
        // None の場合は render_chapter で既に保存済み。
        if ctx.fragment.is_some()
            && let Some(key) = ctx.position_key.borrow().as_ref()
        {
            save_position(
                key,
                &SavedPosition {
                    chapter_index: ctx.chapter_index,
                    fragment: ctx.fragment.clone(),
                    scroll_top: actual_top,
                    scroll_left: saved_scroll_left(ctx.vertical, actual_left),
                    saved_at: 0.0,
                },
            );
        }
        // 巨大画像を検出しても表示は変えず、警告だけを出す。
        if let Some(message) = find_large_image() {
            (ctx.set_status)(message);
        }
        if ctx.downscale_images {
            let urls = std::rc::Rc::clone(&ctx.object_urls);
            let quality = ctx.jpeg_quality;
            let current = std::rc::Rc::clone(&ctx.current_generation);
            let generation = ctx.generation;
            wasm_bindgen_futures::spawn_local(async move {
                downscale_large_images(urls, quality, 0, generation, current).await;
            });
        }
        ctx.last_apply_time.set(now_millis());
        ctx.applying.set(false);
    });
    let _ =
        window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
}

/// 画像の拡張子から MIME タイプを推定する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn mime_for_path(path: &str) -> &'static str {
    let path = path.split(['#', '?']).next().unwrap_or(path);
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

/// SVG からスクリプト実行と外部リソース参照の経路を除去したバイト列を返す。
///
/// 実装は core の [`sanitize_svg_wasm`] に一本化した（旧 DomParser 手動実装は
/// 削除）。fail-closed の契約も core 側が担う。
#[cfg(target_arch = "wasm32")]
pub(crate) fn sanitize_svg_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    sanitize_svg_wasm(bytes)
}

/// バイト列から Blob URL を作る。呼び出し側が寿命を管理する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn object_url_for(bytes: &[u8], href: &str) -> Result<String, JsValue> {
    let mime = mime_for_path(href);
    // SVG は Blob URL を直接開かれるとアプリのオリジンで評価されるため、
    // スクリプトの経路を除去してから Blob にする。
    let payload = if mime == "image/svg+xml" {
        match sanitize_svg_bytes(bytes) {
            Some(safe) => safe,
            None => return Err(JsValue::from_str("Failed to sanitize SVG.")),
        }
    } else {
        bytes.to_vec()
    };
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(payload.as_slice()));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(parts.as_ref(), &options)?;
    web_sys::Url::create_object_url_with_blob(&blob)
}

/// SVG ルート要素の `width` / `height` を自然寸法として読む。
///
/// 数値のみ許容し、0・上限超え・単位付き・viewBox のみの場合は `None`
/// （属性を付けない）。ADR-0136 の方針に従い、絶対サイズがブラウザ依存の
/// viewBox からは寸法を推測しない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8(bytes.to_vec()).ok()?;
    let parser = web_sys::DomParser::new().ok()?;
    let document = parser
        .parse_from_string(&text, web_sys::SupportedType::ImageSvgXml)
        .ok()?;
    let root = document.document_element()?;
    let width = parse_svg_dimension(&root.get_attribute("width")?)?;
    let height = parse_svg_dimension(&root.get_attribute("height")?)?;
    Some((width, height))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn parse_svg_dimension(value: &str) -> Option<u32> {
    let value = value.trim().parse::<u32>().ok()?;
    if value == 0 || value > openrustbooks_core::MAX_DIMENSION {
        return None;
    }
    Some(value)
}

/// 解決できた画像に自然寸法の `width` / `height` を付与する（ADR-0136）。
///
/// ラスター形式は core の pure 関数（`imagesize`）でヘッダーから取得する。
/// SVG は `imagesize` の対象外なのでルート要素の属性を読み、img 側の既存
/// 属性は上書きしない。取得できない場合は何も付けない（fail-closed）。
/// 付けた属性は縦横比の予約のみに使い、警告・縮小判定は naturalWidth に
/// 依存した既存ロジックのまま変更しない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_image_dimensions(image: &web_sys::HtmlImageElement, bytes: &[u8], mime: &str) {
    let dimensions = if mime == "image/svg+xml" {
        svg_dimensions(bytes)
    } else {
        openrustbooks_core::wasm::image_dimensions_wasm(bytes).and_then(|values| {
            match values.as_slice() {
                [width, height] => Some((*width, *height)),
                _ => None,
            }
        })
    };
    let Some((width, height)) = dimensions else {
        return;
    };
    let respect_existing = mime == "image/svg+xml";
    if !respect_existing || !image.has_attribute("width") {
        let _ = image.set_attribute("width", &width.to_string());
    }
    if !respect_existing || !image.has_attribute("height") {
        let _ = image.set_attribute("height", &height.to_string());
    }
}

/// `src` を削除した画像からは予約寸法も落とす（ゴーストボックス対策）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn clear_image_dimensions(image: &web_sys::HtmlImageElement) {
    let _ = image.remove_attribute("width");
    let _ = image.remove_attribute("height");
}

/// サニタイズ済み HTML の画像を Blob URL に置き換える。
///
/// 解決できない画像は `src` を削除し、alt テキストだけを残す。Blob URL を設定
/// した画像には描画の世代・章を記録し、error リスナーが現在の描画だけに失敗の
/// 印を付けられるようにする（ADR-0225）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn resolve_images(
    book: &WasmEpubBook,
    index: usize,
    generation: u32,
    html: &str,
) -> Result<(String, Vec<String>), JsValue> {
    let parser = web_sys::DomParser::new()?;
    let document = parser.parse_from_string(html, web_sys::SupportedType::TextHtml)?;
    let Some(body) = document.body() else {
        return Ok((html.to_string(), Vec::new()));
    };
    let images = body.query_selector_all("img[src]")?;
    let mut urls = Vec::new();
    for position in 0..images.length() {
        let Some(node) = images.get(position) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        let Some(src) = web_sys::Element::get_attribute(&image, "src") else {
            continue;
        };
        let mime = mime_for_path(&src);
        match book.chapter_resource(index, src.clone()) {
            Ok(bytes) => match object_url_for(&bytes, &src) {
                Ok(url) => {
                    // デコードを非同期にして本文の描画をブロックしない。
                    // `loading="lazy"` は付けない（位置補正が `complete` を
                    // 待つため、画面外の画像が永久に未完了になる）。
                    let _ = image.set_attribute("decoding", "async");
                    // 縮小時の MIME 判定は blob URL の fetch に依存せず、この属性から得る
                    // （fetch はハングし得るため）。
                    let _ = image.set_attribute("data-source-mime", mime);
                    // error リスナーが現在の描画の画像だけを記録できるように、
                    // Blob URL を設定した img に世代と章を埋め込む。
                    let _ = image
                        .set_attribute(IMAGE_RENDER_GENERATION_ATTRIBUTE, &generation.to_string());
                    let _ = image.set_attribute(IMAGE_RENDER_CHAPTER_ATTRIBUTE, &index.to_string());
                    apply_image_dimensions(&image, &bytes, mime);
                    image.set_attribute("src", &url)?;
                    urls.push(url);
                }
                Err(_) => {
                    image.remove_attribute("src").ok();
                    clear_image_dimensions(&image);
                }
            },
            Err(_) => {
                image.remove_attribute("src").ok();
                clear_image_dimensions(&image);
            }
        }
    }
    Ok((body.inner_html(), urls))
}

#[cfg(test)]
mod image_count_tests {
    use super::count_images_with_src;

    #[test]
    fn ignores_src_text_inside_quoted_attributes() {
        // 回帰: alt/title の値に " src " があっても画像として数えない。
        assert_eq!(count_images_with_src(r#"<img alt="image src here">"#), 0);
        assert_eq!(count_images_with_src(r#"<img title='a src b'>"#), 0);
        assert_eq!(count_images_with_src(r#"<img alt="x src=y">"#), 0);
        // クォート内の ">" でタグが終わったと誤判定しないことも確認する。
        assert_eq!(count_images_with_src(r#"<img alt="a > b" src="x">"#), 1);
    }

    #[test]
    fn counts_only_images_with_a_src_attribute() {
        assert_eq!(count_images_with_src(r#"<img src="x">"#), 1);
        assert_eq!(count_images_with_src(r#"<IMG SRC = 'x'>"#), 1);
        assert_eq!(count_images_with_src(r#"<img alt="x">"#), 0);
        assert_eq!(count_images_with_src(r#"<img>"#), 0);
        assert_eq!(count_images_with_src(r#"<img data-src="x" srcdoc="y">"#), 0);
        // src なし画像が混在しても、src を持つものだけを数える。
        assert_eq!(
            count_images_with_src(r#"<img alt="image src here"><img src="x">"#),
            1
        );
        // 閉じクォート直後に空白なしで続く src 属性も検出し、タグ外の src は誤検出しない。
        assert_eq!(count_images_with_src(r#"<img alt="x"src="y">"#), 1);
        assert_eq!(count_images_with_src(r#"<img alt="x"srcdoc="y">"#), 0);
        assert_eq!(count_images_with_src(r#"<img >src="y""#), 0);
    }
}
