//! 連続スクロール（次の章の自動連結）の判定・連結管理ロジック。

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

/// 同時に連結表示する章数の上限（起点の章を含む）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MAX_CONNECTED_CHAPTERS: usize = 8;

/// 末尾からこの距離（px）以内に到達したら次の章の連結を試みる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const AUTO_CONNECT_THRESHOLD_PX: f64 = 600.0;

/// スクロール位置から末尾までの残量（px）を返す。
///
/// 縦書き（`vertical-rl`）では `scrollLeft` が負方向へ進む環境があるため
/// 絶対値で読み進み量を扱う。不正値は判定不能として無限大を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn remaining_scroll_distance(position: f64, scroll_size: f64, client_size: f64) -> f64 {
    if !position.is_finite() || !scroll_size.is_finite() || !client_size.is_finite() {
        return f64::INFINITY;
    }
    let scrollable = (scroll_size - client_size).max(0.0);
    let consumed = position.abs().min(scrollable);
    (scrollable - consumed).max(0.0)
}

/// 末尾付近に到達しているか判定する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn near_scroll_end(
    position: f64,
    scroll_size: f64,
    client_size: f64,
    threshold: f64,
) -> bool {
    if !threshold.is_finite() || threshold < 0.0 {
        return false;
    }
    remaining_scroll_distance(position, scroll_size, client_size) <= threshold
}

/// 次の章の自動連結要求に対する結果。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContinuousLoadAction {
    /// `index` の章を読み込んで連結する。
    Load(usize),
    /// 既に取得中の章がある（重複取得の防止）。
    Busy,
    /// 同時連結章数の上限に達した。
    LimitReached,
    /// 次の章が存在しない。
    NoNextChapter,
    /// 直近の連結失敗により停止中。
    StoppedAfterFailure,
}

/// 連結済み章と取得中章を管理する。
///
/// `in_flight` で同じ章の重複取得を防ぎ、`loaded` で既に DOM へ
/// 連結済みの章を追跡する。明示的な章移動やトグル OFF では `reset` で
/// 初期状態へ戻す。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone)]
pub(crate) struct ContinuousChapterChain {
    max_chapters: usize,
    loaded: Vec<usize>,
    in_flight: Option<usize>,
    failed: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
impl ContinuousChapterChain {
    pub(crate) fn new(max_chapters: usize) -> Self {
        Self {
            max_chapters: max_chapters.max(1),
            loaded: Vec::new(),
            in_flight: None,
            failed: false,
        }
    }

    /// 起点の章だけを表示している通常状態へ戻す。
    pub(crate) fn reset(&mut self, first: usize) {
        self.loaded.clear();
        self.loaded.push(first);
        self.in_flight = None;
        self.failed = false;
    }

    pub(crate) fn clear(&mut self) {
        self.loaded.clear();
        self.in_flight = None;
        self.failed = false;
    }

    pub(crate) fn loaded(&self) -> &[usize] {
        &self.loaded
    }

    pub(crate) fn len(&self) -> usize {
        self.loaded.len()
    }

    pub(crate) fn request_next(&mut self, chapter_count: usize) -> ContinuousLoadAction {
        if self.in_flight.is_some() {
            return ContinuousLoadAction::Busy;
        }
        if self.failed {
            return ContinuousLoadAction::StoppedAfterFailure;
        }
        let Some(last) = self.loaded.last().copied() else {
            return ContinuousLoadAction::NoNextChapter;
        };
        let Some(next) = last.checked_add(1) else {
            return ContinuousLoadAction::NoNextChapter;
        };
        if next >= chapter_count || self.loaded.contains(&next) {
            return ContinuousLoadAction::NoNextChapter;
        }
        if self.loaded.len() >= self.max_chapters {
            return ContinuousLoadAction::LimitReached;
        }
        self.in_flight = Some(next);
        ContinuousLoadAction::Load(next)
    }

    /// 取得結果を反映する。対象が in-flight でなければ古い完了として無視する。
    /// 成功時のみ `loaded` へ追加し、失敗時は以後の自動連結を停止する。
    pub(crate) fn finish_load(&mut self, index: usize, success: bool) -> bool {
        if self.in_flight != Some(index) {
            return false;
        }
        self.in_flight = None;
        if !success {
            self.failed = true;
            return false;
        }
        if self.loaded.contains(&index) || self.loaded.len() >= self.max_chapters {
            return false;
        }
        self.loaded.push(index);
        true
    }
}

/// 連結セクションの読み進み軸上の範囲（横書きは top/bottom、縦書きは left/right）。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ContinuousSectionSpan {
    pub(crate) chapter_index: usize,
    pub(crate) start: f64,
    pub(crate) end: f64,
}

/// 本文の読み進み位置 `head` にある表示中の章インデックスを返す。
///
/// 横書きは上端、縦書き（`vertical-rl`）は左端を読み進み位置とする。
/// 追加セクションは読み進み順に並んでいる前提で、該当しなくなるまで
/// 後ろのセクションへ進む。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn active_continuous_chapter(
    base_chapter: usize,
    head: f64,
    vertical: bool,
    sections: &[ContinuousSectionSpan],
) -> usize {
    if !head.is_finite() {
        return base_chapter;
    }
    let mut active = base_chapter;
    for section in sections {
        let entered = if vertical {
            section.end >= head
        } else {
            section.start <= head
        };
        if entered {
            active = section.chapter_index;
        } else {
            break;
        }
    }
    active
}

/// セクション内の読み進み率（0.0〜1.0）を返す。
///
/// 横書きは上端から下端へ、縦書きは右端から左端へ読み進む。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn continuous_chapter_fraction(head: f64, start: f64, end: f64, vertical: bool) -> f64 {
    if !head.is_finite() || !start.is_finite() || !end.is_finite() {
        return 0.0;
    }
    let extent = end - start;
    if extent <= 0.0 {
        return 0.0;
    }
    let consumed = if vertical { end - head } else { head - start };
    (consumed / extent).clamp(0.0, 1.0)
}

/// 章インデックスとセクション内読み進み率から全体進捗（0〜100%）を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn continuous_progress_percent(
    chapter_index: usize,
    chapter_count: usize,
    chapter_fraction: f64,
) -> u8 {
    if chapter_count == 0 || chapter_index >= chapter_count {
        return 0;
    }
    let fraction = if chapter_fraction.is_finite() {
        chapter_fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let progress = ((chapter_index as f64 + fraction) / chapter_count as f64) * 100.0;
    if !progress.is_finite() {
        return 0;
    }
    progress.clamp(0.0, 100.0).floor() as u8
}

/// 連続スクロール中の縦書き章内相対 `scrollLeft` を計算する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn continuous_vertical_scroll_left(
    active_chapter: usize,
    base_chapter: usize,
    container_scroll_left: i32,
    container_left: f64,
    container_right: f64,
    active_span: ContinuousSectionSpan,
) -> i32 {
    if active_chapter == base_chapter {
        return container_scroll_left;
    }
    if !container_left.is_finite()
        || !container_right.is_finite()
        || !active_span.start.is_finite()
        || !active_span.end.is_finite()
    {
        return 0;
    }
    if container_scroll_left > 0 {
        (container_left - active_span.start).round().max(0.0) as i32
    } else {
        let consumed = (active_span.end - container_right).round().max(0.0) as i32;
        if consumed == 0 { 0 } else { -consumed }
    }
}

/// スクロール中の表示状態（表示中の章・進捗・保存用の章内位置）。
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContinuousScrollSnapshot {
    pub(crate) active_chapter: usize,
    pub(crate) progress_percent: u8,
    pub(crate) scroll_top: i32,
    pub(crate) scroll_left: Option<i32>,
}

/// 現在の DOM から連続スクロールの表示状態を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn continuous_scroll_snapshot(
    base_chapter: usize,
    chapter_count: usize,
    vertical: bool,
) -> ContinuousScrollSnapshot {
    let fallback = ContinuousScrollSnapshot {
        active_chapter: base_chapter,
        progress_percent: 0,
        scroll_top: 0,
        scroll_left: if vertical { Some(0) } else { None },
    };
    let Some(window) = web_sys::window() else {
        return fallback;
    };
    let Some(document) = window.document() else {
        return fallback;
    };
    let Ok(Some(content)) = document.query_selector(".reader-content") else {
        return fallback;
    };
    let Ok(Some(reader_html)) = document.query_selector(".reader-html") else {
        return fallback;
    };
    let content_rect = content.get_bounding_client_rect();
    let html_rect = reader_html.get_bounding_client_rect();
    let mut sections = Vec::new();
    if let Ok(nodes) = document.query_selector_all(".reader-html .reader-continuous-section") {
        for position in 0..nodes.length() {
            let Some(node) = nodes.get(position) else {
                continue;
            };
            let Ok(element) = node.dyn_into::<web_sys::Element>() else {
                continue;
            };
            let Some(chapter_index) = element
                .get_attribute("data-continuous-chapter")
                .and_then(|value| value.parse::<usize>().ok())
            else {
                continue;
            };
            let rect = element.get_bounding_client_rect();
            let (start, end) = if vertical {
                (rect.left(), rect.right())
            } else {
                (rect.top(), rect.bottom())
            };
            if start.is_finite() && end.is_finite() {
                sections.push(ContinuousSectionSpan {
                    chapter_index,
                    start,
                    end,
                });
            }
        }
    }
    let head = if vertical {
        content_rect.left()
    } else {
        content_rect.top()
    };
    let active_chapter = active_continuous_chapter(base_chapter, head, vertical, &sections);
    let active_span = if let Some(span) = sections
        .iter()
        .find(|span| span.chapter_index == active_chapter)
    {
        *span
    } else if let Some(first) = sections.first() {
        if vertical {
            ContinuousSectionSpan {
                chapter_index: base_chapter,
                start: first.end,
                end: html_rect.right(),
            }
        } else {
            ContinuousSectionSpan {
                chapter_index: base_chapter,
                start: html_rect.top(),
                end: first.start,
            }
        }
    } else if vertical {
        ContinuousSectionSpan {
            chapter_index: base_chapter,
            start: html_rect.left(),
            end: html_rect.right(),
        }
    } else {
        ContinuousSectionSpan {
            chapter_index: base_chapter,
            start: html_rect.top(),
            end: html_rect.bottom(),
        }
    };
    let chapter_fraction =
        continuous_chapter_fraction(head, active_span.start, active_span.end, vertical);
    let progress_percent =
        continuous_progress_percent(active_chapter, chapter_count, chapter_fraction);
    let scroll_top = if vertical {
        0
    } else if active_chapter == base_chapter {
        content.scroll_top()
    } else {
        (head - active_span.start).round().max(0.0) as i32
    };
    let scroll_left = if vertical {
        Some(continuous_vertical_scroll_left(
            active_chapter,
            base_chapter,
            content.scroll_left(),
            content_rect.left(),
            content_rect.right(),
            active_span,
        ))
    } else {
        None
    };
    ContinuousScrollSnapshot {
        active_chapter,
        progress_percent,
        scroll_top,
        scroll_left,
    }
}

/// 自動連結で追加したセクションを DOM から取り除く。
#[cfg(target_arch = "wasm32")]
pub(crate) fn remove_continuous_sections() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(nodes) = document.query_selector_all(".reader-html .reader-continuous-section") else {
        return;
    };
    for position in 0..nodes.length() {
        let Some(node) = nodes.get(position) else {
            continue;
        };
        if let Some(parent) = node.parent_node() {
            let _ = parent.remove_child(&node);
        }
    }
}

/// 章区切り見出し付きのセクション要素として本文 HTML を末尾へ連結する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn append_continuous_chapter(
    chapter_index: usize,
    title: &str,
    html: &str,
) -> Result<(), wasm_bindgen::JsValue> {
    let window = web_sys::window().ok_or_else(|| wasm_bindgen::JsValue::from_str("no window"))?;
    let document = window
        .document()
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("no document"))?;
    let container = document
        .query_selector(".reader-html")?
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("no reader html"))?;
    let section = document.create_element("section")?;
    section.set_attribute("class", "reader-continuous-section")?;
    section.set_attribute("data-continuous-chapter", &chapter_index.to_string())?;
    let heading = document.create_element("h2")?;
    heading.set_attribute("class", "reader-continuous-heading")?;
    let trimmed = title.trim_start();
    let label = if trimmed.is_empty() {
        format!("第{}章", chapter_index.saturating_add(1))
    } else {
        trimmed.to_string()
    };
    heading.set_text_content(Some(&label));
    section.append_child(&heading)?;
    let body = document.create_element("div")?;
    body.set_attribute("class", "reader-continuous-body")?;
    body.set_inner_html(html);
    section.append_child(&body)?;
    container.append_child(&section)?;
    Ok(())
}

#[cfg(test)]
mod continuous_scroll_tests {
    use super::{
        AUTO_CONNECT_THRESHOLD_PX, ContinuousChapterChain, ContinuousLoadAction,
        ContinuousSectionSpan, MAX_CONNECTED_CHAPTERS, active_continuous_chapter,
        continuous_chapter_fraction, continuous_progress_percent, continuous_vertical_scroll_left,
        near_scroll_end, remaining_scroll_distance,
    };

    #[test]
    fn continuous_scroll_limits_are_bounded() {
        assert_eq!(MAX_CONNECTED_CHAPTERS, 8);
        assert_eq!(AUTO_CONNECT_THRESHOLD_PX, 600.0);
    }

    #[test]
    fn scroll_end_threshold_handles_horizontal_and_negative_vertical_positions() {
        assert_eq!(remaining_scroll_distance(0.0, 1000.0, 500.0), 500.0);
        assert_eq!(remaining_scroll_distance(250.0, 1000.0, 500.0), 250.0);
        assert_eq!(remaining_scroll_distance(500.0, 1000.0, 500.0), 0.0);
        assert_eq!(remaining_scroll_distance(9999.0, 1000.0, 500.0), 0.0);
        assert_eq!(remaining_scroll_distance(-250.0, 1000.0, 500.0), 250.0);
        assert!(near_scroll_end(400.0, 1000.0, 500.0, 100.0));
        assert!(!near_scroll_end(399.0, 1000.0, 500.0, 100.0));
        assert!(near_scroll_end(-400.0, 1000.0, 500.0, 100.0));
        // スクロール不要なほど短い本文は末尾とみなす。
        assert!(near_scroll_end(0.0, 400.0, 500.0, 0.0));
    }

    #[test]
    fn scroll_end_threshold_rejects_invalid_inputs() {
        assert!(!near_scroll_end(0.0, 1000.0, 500.0, -1.0));
        assert!(!near_scroll_end(0.0, 1000.0, 500.0, f64::NAN));
        assert!(!near_scroll_end(f64::NAN, 1000.0, 500.0, 100.0));
        assert!(!near_scroll_end(0.0, f64::INFINITY, 500.0, 100.0));
    }

    #[test]
    fn chain_loads_sequentially_and_prevents_duplicate_requests() {
        let mut chain = ContinuousChapterChain::new(3);
        chain.reset(0);
        assert_eq!(chain.loaded(), &[0]);
        assert_eq!(chain.len(), 1);
        assert_eq!(chain.request_next(10), ContinuousLoadAction::Load(1));
        // in-flight 中の再要求は重複取得しない。
        assert_eq!(chain.request_next(10), ContinuousLoadAction::Busy);
        assert!(chain.finish_load(1, true));
        assert_eq!(chain.loaded(), &[0, 1]);
        assert_eq!(chain.len(), 2);
        // 古い完了通知は無視する。
        assert!(!chain.finish_load(1, true));
        assert_eq!(chain.request_next(10), ContinuousLoadAction::Load(2));
        assert!(chain.finish_load(2, true));
        assert_eq!(chain.loaded(), &[0, 1, 2]);
        // 上限到達後は自動連結を止める。
        assert_eq!(chain.request_next(10), ContinuousLoadAction::LimitReached);
        assert_eq!(chain.loaded(), &[0, 1, 2]);
    }

    #[test]
    fn chain_reports_no_next_chapter_at_end_or_when_empty() {
        let mut chain = ContinuousChapterChain::new(8);
        assert_eq!(chain.request_next(5), ContinuousLoadAction::NoNextChapter);
        chain.reset(4);
        assert_eq!(chain.request_next(5), ContinuousLoadAction::NoNextChapter);
        chain.reset(usize::MAX);
        assert_eq!(chain.request_next(5), ContinuousLoadAction::NoNextChapter);
    }

    #[test]
    fn chain_failure_stops_until_reset_and_reset_clears_state() {
        let mut chain = ContinuousChapterChain::new(8);
        chain.reset(0);
        assert_eq!(chain.request_next(5), ContinuousLoadAction::Load(1));
        assert!(!chain.finish_load(1, false));
        assert_eq!(
            chain.request_next(5),
            ContinuousLoadAction::StoppedAfterFailure
        );
        chain.reset(2);
        assert_eq!(chain.loaded(), &[2]);
        assert_eq!(chain.request_next(5), ContinuousLoadAction::Load(3));
        chain.clear();
        assert!(chain.loaded().is_empty());
        assert_eq!(chain.request_next(5), ContinuousLoadAction::NoNextChapter);
    }

    #[test]
    fn active_chapter_selection_follows_horizontal_reading_head() {
        let sections = [
            ContinuousSectionSpan {
                chapter_index: 1,
                start: 1000.0,
                end: 2000.0,
            },
            ContinuousSectionSpan {
                chapter_index: 2,
                start: 2000.0,
                end: 3000.0,
            },
        ];
        assert_eq!(active_continuous_chapter(0, 0.0, false, &sections), 0);
        assert_eq!(active_continuous_chapter(0, 999.0, false, &sections), 0);
        assert_eq!(active_continuous_chapter(0, 1000.0, false, &sections), 1);
        assert_eq!(active_continuous_chapter(0, 1999.0, false, &sections), 1);
        assert_eq!(active_continuous_chapter(0, 2000.0, false, &sections), 2);
        assert_eq!(active_continuous_chapter(0, 4000.0, false, &sections), 2);
        assert_eq!(active_continuous_chapter(0, f64::NAN, false, &sections), 0);
    }

    #[test]
    fn active_chapter_selection_follows_vertical_rl_reading_head() {
        // 縦書きは右から左へ進む。後の章ほど左（座標が小さい）。
        let sections = [
            ContinuousSectionSpan {
                chapter_index: 1,
                start: 1000.0,
                end: 2000.0,
            },
            ContinuousSectionSpan {
                chapter_index: 2,
                start: 0.0,
                end: 1000.0,
            },
        ];
        assert_eq!(active_continuous_chapter(0, 2500.0, true, &sections), 0);
        assert_eq!(active_continuous_chapter(0, 2001.0, true, &sections), 0);
        assert_eq!(active_continuous_chapter(0, 2000.0, true, &sections), 1);
        assert_eq!(active_continuous_chapter(0, 1001.0, true, &sections), 1);
        assert_eq!(active_continuous_chapter(0, 1000.0, true, &sections), 2);
        assert_eq!(active_continuous_chapter(0, -500.0, true, &sections), 2);
        assert_eq!(
            active_continuous_chapter(4, 0.0, true, &[] as &[ContinuousSectionSpan]),
            4
        );
    }

    #[test]
    fn chapter_fraction_and_progress_clamp_to_valid_range() {
        assert_eq!(continuous_chapter_fraction(0.0, 0.0, 500.0, false), 0.0);
        assert_eq!(continuous_chapter_fraction(250.0, 0.0, 500.0, false), 0.5);
        assert_eq!(continuous_chapter_fraction(600.0, 0.0, 500.0, false), 1.0);
        assert_eq!(continuous_chapter_fraction(500.0, 0.0, 500.0, true), 0.0);
        assert_eq!(continuous_chapter_fraction(250.0, 0.0, 500.0, true), 0.5);
        assert_eq!(continuous_chapter_fraction(0.0, 0.0, 500.0, true), 1.0);
        assert_eq!(continuous_chapter_fraction(10.0, 100.0, 100.0, false), 0.0);
        assert_eq!(
            continuous_chapter_fraction(f64::NAN, 0.0, 500.0, false),
            0.0
        );

        assert_eq!(continuous_progress_percent(0, 4, 0.0), 0);
        assert_eq!(continuous_progress_percent(1, 4, 0.5), 37);
        assert_eq!(continuous_progress_percent(3, 4, 1.0), 100);
        assert_eq!(continuous_progress_percent(1, 4, 2.0), 50);
        assert_eq!(continuous_progress_percent(1, 4, -1.0), 25);
        assert_eq!(continuous_progress_percent(5, 4, 0.5), 0);
        assert_eq!(continuous_progress_percent(1, 0, 0.5), 0);
        assert_eq!(continuous_progress_percent(1, 4, f64::NAN), 25);
    }

    #[test]
    fn continuous_vertical_scroll_left_handles_base_and_connected_chapters() {
        let base_span = ContinuousSectionSpan {
            chapter_index: 0,
            start: 0.0,
            end: 1000.0,
        };
        assert_eq!(
            continuous_vertical_scroll_left(0, 0, -350, 0.0, 500.0, base_span),
            -350
        );
        assert_eq!(
            continuous_vertical_scroll_left(0, 0, 350, 0.0, 500.0, base_span),
            350
        );

        let connected_negative = ContinuousSectionSpan {
            chapter_index: 1,
            start: -200.0,
            end: 800.0,
        };
        assert_eq!(
            continuous_vertical_scroll_left(1, 0, -1400, 0.0, 500.0, connected_negative),
            -300
        );
        let connected_at_start = ContinuousSectionSpan {
            chapter_index: 1,
            start: -500.0,
            end: 400.0,
        };
        assert_eq!(
            continuous_vertical_scroll_left(1, 0, -900, 0.0, 500.0, connected_at_start),
            0
        );

        let connected_positive = ContinuousSectionSpan {
            chapter_index: 1,
            start: -500.0,
            end: 700.0,
        };
        assert_eq!(
            continuous_vertical_scroll_left(1, 0, 900, 0.0, 500.0, connected_positive),
            500
        );

        assert_eq!(
            continuous_vertical_scroll_left(1, 0, -100, f64::NAN, 500.0, connected_negative),
            0
        );
    }

    #[test]
    fn vertical_rl_progress_matches_measured_zero_to_negative_scroll_range() {
        // vertical-rl をスクロールコンテナへ適用した場合の実測:
        // 冒頭（右端）scrollLeft=0、末尾（左端）scrollLeft=-scrollable。
        assert_eq!(remaining_scroll_distance(0.0, 1000.0, 500.0), 500.0);
        assert_eq!(remaining_scroll_distance(-250.0, 1000.0, 500.0), 250.0);
        assert_eq!(remaining_scroll_distance(-500.0, 1000.0, 500.0), 0.0);
        assert!(near_scroll_end(-450.0, 1000.0, 500.0, 100.0));
        assert!(!near_scroll_end(-399.0, 1000.0, 500.0, 100.0));

        let span = ContinuousSectionSpan {
            chapter_index: 0,
            start: -500.0,
            end: 0.0,
        };
        assert_eq!(
            continuous_chapter_fraction(0.0, span.start, span.end, true),
            0.0
        );
        assert_eq!(
            continuous_chapter_fraction(-250.0, span.start, span.end, true),
            0.5
        );
        assert_eq!(
            continuous_chapter_fraction(-500.0, span.start, span.end, true),
            1.0
        );
        assert_eq!(continuous_progress_percent(0, 2, 0.5), 25);
        assert_eq!(continuous_progress_percent(1, 2, 1.0), 100);
    }
}
