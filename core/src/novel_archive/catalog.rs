use super::{MAX_CATALOG_CSV_BYTES, NovelArchiveError, NovelCatalogRow};

/// カタログ CSV の想定ヘッダ列名。
const EXPECTED_CSV_HEADERS: [&str; 5] = ["タイトル", "URL", "フォルダ", "ページ数", "未読件数"];

/// RFC 4180 互換の簡易 CSV レコードパーサ（BOM 除去・CRLF/LF・引用符・`""` エスケープ対応）。
fn parse_csv_records(input: &str) -> Vec<(usize, Vec<String>)> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut records = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut line_no: usize = 1;
    let mut row_start_line: usize = 1;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    let _ = chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                if ch == '\n' {
                    line_no += 1;
                }
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    if !(row.len() == 1 && row[0].is_empty()) {
                        records.push((row_start_line, std::mem::take(&mut row)));
                    } else {
                        row.clear();
                    }
                    line_no += 1;
                    row_start_line = line_no;
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    if !(row.len() == 1 && row[0].is_empty()) {
                        records.push((row_start_line, std::mem::take(&mut row)));
                    } else {
                        row.clear();
                    }
                    line_no += 1;
                    row_start_line = line_no;
                }
                _ => field.push(ch),
            }
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if !(row.len() == 1 && row[0].is_empty()) {
            records.push((row_start_line, row));
        }
    }

    records
}

/// カタログ CSV 文字列を解析して `NovelCatalogRow` 一覧を返す。
pub fn parse_novel_catalog_csv(input: &str) -> Result<Vec<NovelCatalogRow>, NovelArchiveError> {
    if input.len() > MAX_CATALOG_CSV_BYTES {
        return Err(NovelArchiveError::CsvTooLarge {
            max: MAX_CATALOG_CSV_BYTES,
        });
    }
    let records = parse_csv_records(input);
    let Some((_header_line, header)) = records.first() else {
        return Err(NovelArchiveError::EmptyCsv);
    };

    let trimmed_headers: Vec<&str> = header.iter().map(|s| s.trim()).collect();
    if trimmed_headers.as_slice() != EXPECTED_CSV_HEADERS {
        return Err(NovelArchiveError::InvalidHeader(trimmed_headers.join(",")));
    }

    let mut rows = Vec::with_capacity(records.len().saturating_sub(1));
    for (line, cols) in records.into_iter().skip(1) {
        if cols.len() != EXPECTED_CSV_HEADERS.len() {
            return Err(NovelArchiveError::InvalidColumnCount {
                line,
                count: cols.len(),
            });
        }
        let title = cols[0].trim().to_string();
        let url = cols[1].trim().to_string();
        let folder = cols[2].trim().to_string();
        let page_str = cols[3].trim();
        let unread_str = cols[4].trim();

        let page_count = page_str
            .parse::<u32>()
            .map_err(|_| NovelArchiveError::InvalidNumber {
                line,
                column: "ページ数",
                value: page_str.to_string(),
            })?;
        let unread_count =
            unread_str
                .parse::<u32>()
                .map_err(|_| NovelArchiveError::InvalidNumber {
                    line,
                    column: "未読件数",
                    value: unread_str.to_string(),
                })?;

        rows.push(NovelCatalogRow {
            title,
            url,
            folder,
            page_count,
            unread_count,
        });
    }

    Ok(rows)
}
