use super::NovelChapter;

/// XML / HTML 特殊文字をエスケープする。
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_kanji(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3005 | 0x3007
    )
}

/// 青空文庫形式のルビ（`｜漢字《かんじ》` または `漢字《かんじ》`）を
/// 安全に HTML `<ruby>` タグへ変換する（入力は必ず XML エスケープする）。
pub fn convert_aozora_ruby_to_html(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;

    while i < chars.len() {
        // 明示区切り: `｜親文字《ルビ》`
        if (chars[i] == '｜' || chars[i] == '|')
            && let Some(open) = chars[i + 1..].iter().position(|&c| c == '《')
        {
            let open_idx = i + 1 + open;
            if let Some(close) = chars[open_idx + 1..].iter().position(|&c| c == '》') {
                let close_idx = open_idx + 1 + close;
                let base: String = chars[i + 1..open_idx].iter().collect();
                let ruby: String = chars[open_idx + 1..close_idx].iter().collect();
                if !base.is_empty() && !ruby.is_empty() {
                    out.push_str("<ruby>");
                    out.push_str(&escape_xml(&base));
                    out.push_str("<rt>");
                    out.push_str(&escape_xml(&ruby));
                    out.push_str("</rt></ruby>");
                    i = close_idx + 1;
                    continue;
                }
            }
        }

        // 暗黙区切り: 連続する漢字の直後の `《ルビ》`
        if is_kanji(chars[i]) {
            let mut end = i;
            while end < chars.len() && is_kanji(chars[end]) {
                end += 1;
            }
            if end < chars.len()
                && chars[end] == '《'
                && let Some(close) = chars[end + 1..].iter().position(|&c| c == '》')
            {
                let close_idx = end + 1 + close;
                let base: String = chars[i..end].iter().collect();
                let ruby: String = chars[end + 1..close_idx].iter().collect();
                if !ruby.is_empty() {
                    out.push_str("<ruby>");
                    out.push_str(&escape_xml(&base));
                    out.push_str("<rt>");
                    out.push_str(&escape_xml(&ruby));
                    out.push_str("</rt></ruby>");
                    i = close_idx + 1;
                    continue;
                }
            }
            for &ch in &chars[i..end] {
                push_escaped_char(&mut out, ch);
            }
            i = end;
            continue;
        }

        push_escaped_char(&mut out, chars[i]);
        i += 1;
    }

    out
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(ch),
    }
}

const KANJI_NUMERALS: &[char] = &[
    '一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '百', '千',
];

/// 小説本文の 1 行が見出し行なら、その章タイトルを返す。
///
/// 認識する形式は `第[0-9一二三四五六七八九十百千]+章`、Markdown の `# ` / `## `、
/// `プロローグ` / `エピローグ` 行。空の見出しは `None` を返す。
fn detect_chapter_heading(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("## ") {
        let title = rest.trim();
        return if title.is_empty() {
            None
        } else {
            Some(title.to_string())
        };
    }
    if let Some(rest) = trimmed.strip_prefix("# ") {
        let title = rest.trim();
        return if title.is_empty() {
            None
        } else {
            Some(title.to_string())
        };
    }
    if let Some(rest) = trimmed.strip_prefix('第') {
        let mut count = 0;
        let mut end = 0;
        for (idx, ch) in rest.char_indices() {
            if ch.is_ascii_digit() || KANJI_NUMERALS.contains(&ch) {
                count += 1;
                end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        if count > 0 && rest[end..].starts_with('章') {
            let after = &rest[end + '章'.len_utf8()..];
            if after.is_empty()
                || matches!(
                    after.chars().next(),
                    Some(' ' | '　' | ':' | '：' | '-' | '―' | '・' | '（' | '(')
                )
            {
                return Some(trimmed.to_string());
            }
        }
    }
    for keyword in ["プロローグ", "エピローグ"] {
        if let Some(rest) = trimmed.strip_prefix(keyword) {
            let rest = rest.trim();
            if rest.is_empty()
                || matches!(
                    rest.chars().next(),
                    Some(' ' | '　' | ':' | '：' | '-' | '―')
                )
            {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn trim_blank_lines(lines: &[&str]) -> String {
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |idx| idx + 1);
    lines[start..end]
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 小説本文を章見出しで複数章へ自動分割する純粋関数。
///
/// 見出しが 1 つも無い入力は `fallback_title` の 1 章として返す。空・空白のみの
/// 入力は空ベクタを返し、呼び出し側で `EmptyChapters` として扱えるようにする。
pub fn split_novel_chapters(body: &str, fallback_title: &str) -> Vec<NovelChapter> {
    if body.trim().is_empty() {
        return Vec::new();
    }
    let fallback = fallback_title.trim();
    let fallback = if fallback.is_empty() {
        "本文"
    } else {
        fallback
    };

    let mut chapters = Vec::new();
    let mut current_title: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed == "#" || trimmed == "##" {
            continue;
        }
        if let Some(title) = detect_chapter_heading(trimmed) {
            let has_content = current_lines.iter().any(|line| !line.trim().is_empty());
            if current_title.is_some() || has_content {
                chapters.push(NovelChapter {
                    title: current_title.take().unwrap_or_else(|| fallback.to_string()),
                    body_text: trim_blank_lines(&current_lines),
                });
            }
            current_title = Some(title);
            current_lines.clear();
        } else {
            current_lines.push(raw_line.trim_end());
        }
    }

    let has_content = current_lines.iter().any(|line| !line.trim().is_empty());
    if current_title.is_some() || has_content {
        chapters.push(NovelChapter {
            title: current_title.take().unwrap_or_else(|| fallback.to_string()),
            body_text: trim_blank_lines(&current_lines),
        });
    }

    if chapters.is_empty() {
        chapters.push(NovelChapter {
            title: fallback.to_string(),
            body_text: body.trim().to_string(),
        });
    }
    chapters
}
