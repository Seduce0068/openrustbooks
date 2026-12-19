//! Pure Rust の読み取り専用 SQLite 3 Table B-Tree リーダー。
//!
//! `openrustbooks-core` は `wasm32-unknown-unknown` でもビルド・実行する必要があるため、
//! C 依存の `rusqlite` を使わず、WebNovelReader バックアップ内の `webnovel.db` から
//! テーブル行を安全に読み取る最小限のパーサを実装する。
//!
//! セキュリティ / fail-closed 制約:
//! - すべてのオフセット・ページ番号・ペイロード長を境界検証する。
//! - 循環ページ参照や極端に深い B-Tree / オーバーフロー連鎖を検出して拒否する。
//! - テキストデコードは UTF-8 / UTF-16LE / UTF-16BE に対応する。

use std::collections::{HashMap, HashSet};

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const MAX_BTREE_DEPTH: usize = 64;
const MAX_OVERFLOW_PAGES: usize = 16_384;
const MAX_ROWS_PER_TABLE: usize = 200_000;

/// SQLite 3 読み取りエラー。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SqliteReadError {
    #[error("SQLite ヘッダが不正です")]
    InvalidHeader,
    #[error("未対応または破損したページ構造です: {0}")]
    CorruptPage(String),
    #[error("ページ参照の循環または上限超過を検出しました")]
    PageLimitExceeded,
}

/// SQLite レコードの 1 カラム値。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SqliteValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl SqliteValue {
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(v) => Some(*v),
            Self::Text(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// テーブルの 1 行（`rowid` とカラム値配列）。
#[derive(Debug, Clone)]
pub(crate) struct SqliteRow {
    pub(crate) rowid: i64,
    pub(crate) values: Vec<SqliteValue>,
}

/// `sqlite_master` から抽出したテーブル定義。
#[derive(Debug, Clone)]
pub(crate) struct SqliteTableInfo {
    pub(crate) rootpage: u32,
    pub(crate) columns: Vec<String>,
    pub(crate) integer_pk_col: Option<usize>,
}

impl SqliteTableInfo {
    /// カラム名（大文字小文字無視）のインデックスを返す。
    pub(crate) fn col_index(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
    }

    /// 行から指定カラムの整数値を取得する（`INTEGER PRIMARY KEY` 列が `NULL` の場合は `rowid` を使う）。
    pub(crate) fn get_i64(&self, row: &SqliteRow, col_name: &str) -> Option<i64> {
        let idx = self.col_index(col_name)?;
        if self.integer_pk_col == Some(idx) {
            if let Some(val) = row.values.get(idx)
                && let Some(n) = val.as_i64()
            {
                return Some(n);
            }
            return Some(row.rowid);
        }
        row.values.get(idx).and_then(SqliteValue::as_i64)
    }

    /// 行から指定カラムの文字列値を取得する。
    pub(crate) fn get_str<'a>(&self, row: &'a SqliteRow, col_name: &str) -> Option<&'a str> {
        let idx = self.col_index(col_name)?;
        row.values.get(idx).and_then(SqliteValue::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// メモリ上の SQLite 3 データベースリーダー。
pub(crate) struct SqliteDatabase<'a> {
    data: &'a [u8],
    page_size: usize,
    usable_size: usize,
    encoding: TextEncoding,
    page_count: u32,
}

impl<'a> SqliteDatabase<'a> {
    /// SQLite 3 バイト列を開いてヘッダを検証する。
    pub(crate) fn open(data: &'a [u8]) -> Result<Self, SqliteReadError> {
        if data.len() < 100 || &data[0..16] != SQLITE_MAGIC {
            return Err(SqliteReadError::InvalidHeader);
        }
        let raw_page_size = u16::from_be_bytes([data[16], data[17]]);
        let page_size = if raw_page_size == 1 {
            65_536usize
        } else {
            usize::from(raw_page_size)
        };
        if page_size < 512 || !page_size.is_power_of_two() || data.len() < page_size {
            return Err(SqliteReadError::InvalidHeader);
        }
        let reserved = usize::from(data[20]);
        if reserved >= page_size || page_size - reserved < 480 {
            return Err(SqliteReadError::InvalidHeader);
        }
        let usable_size = page_size - reserved;

        let enc_raw = u32::from_be_bytes([data[56], data[57], data[58], data[59]]);
        let encoding = match enc_raw {
            0 | 1 => TextEncoding::Utf8,
            2 => TextEncoding::Utf16Le,
            3 => TextEncoding::Utf16Be,
            _ => return Err(SqliteReadError::InvalidHeader),
        };

        let page_count =
            u32::try_from(data.len() / page_size).map_err(|_| SqliteReadError::InvalidHeader)?;
        if page_count == 0 {
            return Err(SqliteReadError::InvalidHeader);
        }

        Ok(Self {
            data,
            page_size,
            usable_size,
            encoding,
            page_count,
        })
    }

    /// `sqlite_master` から全テーブル定義を読み取る。
    pub(crate) fn list_tables(&self) -> Result<HashMap<String, SqliteTableInfo>, SqliteReadError> {
        let rows = self.scan_table_btree(1)?;
        let mut tables = HashMap::new();
        for row in rows {
            let obj_type = row.values.first().and_then(SqliteValue::as_str);
            if obj_type != Some("table") {
                continue;
            }
            let Some(name) = row.values.get(1).and_then(SqliteValue::as_str) else {
                continue;
            };
            let Some(rootpage_i64) = row.values.get(3).and_then(SqliteValue::as_i64) else {
                continue;
            };
            let Ok(rootpage) = u32::try_from(rootpage_i64) else {
                continue;
            };
            if rootpage == 0 || rootpage > self.page_count {
                continue;
            }
            let sql = row
                .values
                .get(4)
                .and_then(SqliteValue::as_str)
                .unwrap_or("");
            let (columns, integer_pk_col) = parse_create_table_columns(sql);
            tables.insert(
                name.to_ascii_lowercase(),
                SqliteTableInfo {
                    rootpage,
                    columns,
                    integer_pk_col,
                },
            );
        }
        Ok(tables)
    }

    /// 指定テーブルの全行を走査して返す。
    pub(crate) fn scan_table(
        &self,
        table: &SqliteTableInfo,
    ) -> Result<Vec<SqliteRow>, SqliteReadError> {
        self.scan_table_btree(table.rootpage)
    }

    fn page_slice(&self, page_no: u32) -> Result<&'a [u8], SqliteReadError> {
        if page_no == 0 || page_no > self.page_count {
            return Err(SqliteReadError::CorruptPage(format!(
                "invalid page number {page_no}"
            )));
        }
        let start = (page_no as usize - 1)
            .checked_mul(self.page_size)
            .ok_or(SqliteReadError::PageLimitExceeded)?;
        let end = start
            .checked_add(self.page_size)
            .ok_or(SqliteReadError::PageLimitExceeded)?;
        self.data
            .get(start..end)
            .ok_or_else(|| SqliteReadError::CorruptPage(format!("page {page_no} out of bounds")))
    }

    fn scan_table_btree(&self, rootpage: u32) -> Result<Vec<SqliteRow>, SqliteReadError> {
        let mut rows = Vec::new();
        let mut visited = HashSet::new();
        self.walk_table_page(rootpage, 0, &mut visited, &mut rows)?;
        Ok(rows)
    }

    fn walk_table_page(
        &self,
        page_no: u32,
        depth: usize,
        visited: &mut HashSet<u32>,
        rows: &mut Vec<SqliteRow>,
    ) -> Result<(), SqliteReadError> {
        if depth > MAX_BTREE_DEPTH || !visited.insert(page_no) {
            return Err(SqliteReadError::PageLimitExceeded);
        }

        let page = self.page_slice(page_no)?;
        let header_offset = if page_no == 1 { 100usize } else { 0usize };
        let header = page
            .get(header_offset..)
            .ok_or_else(|| SqliteReadError::CorruptPage("truncated page header".to_string()))?;
        if header.len() < 8 {
            return Err(SqliteReadError::CorruptPage(
                "short page header".to_string(),
            ));
        }

        let page_type = header[0];
        let cell_count = usize::from(u16::from_be_bytes([header[3], header[4]]));

        match page_type {
            0x05 => {
                // Interior Table B-Tree page
                if header.len() < 12 {
                    return Err(SqliteReadError::CorruptPage(
                        "short interior header".to_string(),
                    ));
                }
                let right_most = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
                let ptr_array_start = header_offset + 12;
                let ptr_array_end = ptr_array_start
                    .checked_add(cell_count.saturating_mul(2))
                    .ok_or(SqliteReadError::PageLimitExceeded)?;
                if ptr_array_end > self.usable_size {
                    return Err(SqliteReadError::CorruptPage(
                        "cell pointer array out of bounds".to_string(),
                    ));
                }
                for i in 0..cell_count {
                    let pos = ptr_array_start + i * 2;
                    let cell_offset = usize::from(u16::from_be_bytes([page[pos], page[pos + 1]]));
                    if cell_offset + 4 > self.usable_size {
                        return Err(SqliteReadError::CorruptPage(
                            "interior cell out of bounds".to_string(),
                        ));
                    }
                    let left_child = u32::from_be_bytes([
                        page[cell_offset],
                        page[cell_offset + 1],
                        page[cell_offset + 2],
                        page[cell_offset + 3],
                    ]);
                    self.walk_table_page(left_child, depth + 1, visited, rows)?;
                }
                self.walk_table_page(right_most, depth + 1, visited, rows)?;
            }
            0x0D => {
                // Leaf Table B-Tree page
                let ptr_array_start = header_offset + 8;
                let ptr_array_end = ptr_array_start
                    .checked_add(cell_count.saturating_mul(2))
                    .ok_or(SqliteReadError::PageLimitExceeded)?;
                if ptr_array_end > self.usable_size {
                    return Err(SqliteReadError::CorruptPage(
                        "leaf cell pointer array out of bounds".to_string(),
                    ));
                }
                for i in 0..cell_count {
                    if rows.len() >= MAX_ROWS_PER_TABLE {
                        return Err(SqliteReadError::PageLimitExceeded);
                    }
                    let pos = ptr_array_start + i * 2;
                    let cell_offset = usize::from(u16::from_be_bytes([page[pos], page[pos + 1]]));
                    if cell_offset >= self.usable_size {
                        return Err(SqliteReadError::CorruptPage(
                            "leaf cell offset out of bounds".to_string(),
                        ));
                    }
                    let row = self.read_leaf_table_cell(page, cell_offset)?;
                    rows.push(row);
                }
            }
            other => {
                return Err(SqliteReadError::CorruptPage(format!(
                    "unexpected table b-tree page type 0x{other:02x}"
                )));
            }
        }

        Ok(())
    }

    fn read_leaf_table_cell(
        &self,
        page: &'a [u8],
        cell_offset: usize,
    ) -> Result<SqliteRow, SqliteReadError> {
        let slice = page
            .get(cell_offset..self.usable_size)
            .ok_or_else(|| SqliteReadError::CorruptPage("leaf cell slice".to_string()))?;
        let (payload_len_u64, n1) = read_varint(slice)?;
        let (rowid_u64, n2) = read_varint(
            slice
                .get(n1..)
                .ok_or_else(|| SqliteReadError::CorruptPage("leaf cell rowid".to_string()))?,
        )?;
        let payload_len =
            usize::try_from(payload_len_u64).map_err(|_| SqliteReadError::PageLimitExceeded)?;
        let rowid = rowid_u64 as i64;
        let payload_start = n1 + n2;

        // SQLite 3 Leaf Table B-Tree オーバーフロー計算式:
        // X = U - 35, M = ((U - 12) * 32 / 255) - 23
        let u = self.usable_size;
        let x = u - 35;
        let payload_bytes: std::borrow::Cow<'a, [u8]> = if payload_len <= x {
            let end = payload_start
                .checked_add(payload_len)
                .ok_or(SqliteReadError::PageLimitExceeded)?;
            let local = slice.get(payload_start..end).ok_or_else(|| {
                SqliteReadError::CorruptPage("local payload truncated".to_string())
            })?;
            std::borrow::Cow::Borrowed(local)
        } else {
            let m = ((u - 12) * 32 / 255) - 23;
            let k = m + ((payload_len - m) % (u - 4));
            let local_len = if k <= x { k } else { m };
            let local_end = payload_start
                .checked_add(local_len)
                .ok_or(SqliteReadError::PageLimitExceeded)?;
            let ovfl_end = local_end
                .checked_add(4)
                .ok_or(SqliteReadError::PageLimitExceeded)?;
            let local = slice.get(payload_start..local_end).ok_or_else(|| {
                SqliteReadError::CorruptPage("overflow local truncated".to_string())
            })?;
            let ovfl_ptr_bytes = slice.get(local_end..ovfl_end).ok_or_else(|| {
                SqliteReadError::CorruptPage("overflow pointer truncated".to_string())
            })?;
            let mut next_page = u32::from_be_bytes([
                ovfl_ptr_bytes[0],
                ovfl_ptr_bytes[1],
                ovfl_ptr_bytes[2],
                ovfl_ptr_bytes[3],
            ]);

            let mut full = Vec::with_capacity(payload_len);
            full.extend_from_slice(local);

            let mut visited_ovfl = HashSet::new();
            let mut steps = 0usize;
            while full.len() < payload_len {
                if next_page == 0 || steps >= MAX_OVERFLOW_PAGES || !visited_ovfl.insert(next_page)
                {
                    return Err(SqliteReadError::PageLimitExceeded);
                }
                steps += 1;
                let ovfl_page = self.page_slice(next_page)?;
                let ovfl_usable = &ovfl_page[..self.usable_size];
                next_page = u32::from_be_bytes([
                    ovfl_usable[0],
                    ovfl_usable[1],
                    ovfl_usable[2],
                    ovfl_usable[3],
                ]);
                let remain = payload_len - full.len();
                let chunk_len = remain.min(self.usable_size - 4);
                full.extend_from_slice(&ovfl_usable[4..4 + chunk_len]);
            }
            std::borrow::Cow::Owned(full)
        };

        let values = self.decode_record(&payload_bytes)?;
        Ok(SqliteRow { rowid, values })
    }

    fn decode_record(&self, payload: &[u8]) -> Result<Vec<SqliteValue>, SqliteReadError> {
        let (header_len_u64, mut hdr_pos) = read_varint(payload)?;
        let header_len =
            usize::try_from(header_len_u64).map_err(|_| SqliteReadError::PageLimitExceeded)?;
        if header_len < hdr_pos || header_len > payload.len() {
            return Err(SqliteReadError::CorruptPage(
                "record header length out of bounds".to_string(),
            ));
        }

        let mut serial_types = Vec::new();
        while hdr_pos < header_len {
            let (st, n) = read_varint(&payload[hdr_pos..header_len])?;
            hdr_pos += n;
            serial_types.push(st);
        }

        let mut body_pos = header_len;
        let mut values = Vec::with_capacity(serial_types.len());
        for st in serial_types {
            let value = match st {
                0 => SqliteValue::Null,
                1 => {
                    let b = take_bytes(payload, &mut body_pos, 1)?;
                    SqliteValue::Integer(i64::from(b[0] as i8))
                }
                2 => {
                    let b = take_bytes(payload, &mut body_pos, 2)?;
                    SqliteValue::Integer(i64::from(i16::from_be_bytes([b[0], b[1]])))
                }
                3 => {
                    let b = take_bytes(payload, &mut body_pos, 3)?;
                    let sign = if (b[0] & 0x80) != 0 { 0xFF } else { 0x00 };
                    SqliteValue::Integer(i64::from(i32::from_be_bytes([sign, b[0], b[1], b[2]])))
                }
                4 => {
                    let b = take_bytes(payload, &mut body_pos, 4)?;
                    SqliteValue::Integer(i64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])))
                }
                5 => {
                    let b = take_bytes(payload, &mut body_pos, 6)?;
                    let sign = if (b[0] & 0x80) != 0 { 0xFF } else { 0x00 };
                    SqliteValue::Integer(i64::from_be_bytes([
                        sign, sign, b[0], b[1], b[2], b[3], b[4], b[5],
                    ]))
                }
                6 => {
                    let b = take_bytes(payload, &mut body_pos, 8)?;
                    SqliteValue::Integer(i64::from_be_bytes([
                        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
                    ]))
                }
                7 => {
                    let b = take_bytes(payload, &mut body_pos, 8)?;
                    SqliteValue::Real(f64::from_be_bytes([
                        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
                    ]))
                }
                8 => SqliteValue::Integer(0),
                9 => SqliteValue::Integer(1),
                10 | 11 => {
                    return Err(SqliteReadError::CorruptPage(format!(
                        "reserved serial type {st}"
                    )));
                }
                n if n % 2 == 0 => {
                    let len = usize::try_from((n - 12) / 2)
                        .map_err(|_| SqliteReadError::PageLimitExceeded)?;
                    let b = take_bytes(payload, &mut body_pos, len)?;
                    SqliteValue::Blob(b.to_vec())
                }
                n => {
                    let len = usize::try_from((n - 13) / 2)
                        .map_err(|_| SqliteReadError::PageLimitExceeded)?;
                    let b = take_bytes(payload, &mut body_pos, len)?;
                    SqliteValue::Text(decode_text(b, self.encoding))
                }
            };
            values.push(value);
        }

        Ok(values)
    }
}

fn take_bytes<'a>(buf: &'a [u8], pos: &mut usize, len: usize) -> Result<&'a [u8], SqliteReadError> {
    let end = pos
        .checked_add(len)
        .ok_or(SqliteReadError::PageLimitExceeded)?;
    let slice = buf
        .get(*pos..end)
        .ok_or_else(|| SqliteReadError::CorruptPage("record value out of bounds".to_string()))?;
    *pos = end;
    Ok(slice)
}

fn read_varint(buf: &[u8]) -> Result<(u64, usize), SqliteReadError> {
    if buf.is_empty() {
        return Err(SqliteReadError::CorruptPage("empty varint".to_string()));
    }
    let mut val = 0u64;
    for (i, &byte) in buf.iter().take(9).enumerate() {
        if i == 8 {
            val = (val << 8) | u64::from(byte);
            return Ok((val, 9));
        }
        val = (val << 7) | u64::from(byte & 0x7F);
        if (byte & 0x80) == 0 {
            return Ok((val, i + 1));
        }
    }
    Err(SqliteReadError::CorruptPage("truncated varint".to_string()))
}

fn decode_text(bytes: &[u8], encoding: TextEncoding) -> String {
    match encoding {
        TextEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        TextEncoding::Utf16Le => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        TextEncoding::Utf16Be => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
    }
}

/// `CREATE TABLE ... (col1 ..., col2 ...)` からカラム名一覧と `INTEGER PRIMARY KEY` 列の位置を抽出する。
fn parse_create_table_columns(sql: &str) -> (Vec<String>, Option<usize>) {
    let Some(open_paren) = sql.find('(') else {
        return (Vec::new(), None);
    };
    let Some(close_paren) = sql.rfind(')') else {
        return (Vec::new(), None);
    };
    if close_paren <= open_paren {
        return (Vec::new(), None);
    }
    let body = &sql[open_paren + 1..close_paren];

    // 括弧のネストと引用符を考慮してトップレベルのカンマで分割する。
    let mut defs = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i];
        match ch {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'(' if !in_single && !in_double => depth += 1,
            b')' if !in_single && !in_double => depth = depth.saturating_sub(1),
            b',' if !in_single && !in_double && depth == 0 => {
                defs.push(body[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < body.len() {
        defs.push(body[start..].trim());
    }

    let mut columns = Vec::new();
    let mut integer_pk_col = None;

    for def in defs {
        if def.is_empty() {
            continue;
        }
        let upper = def.to_ascii_uppercase();
        let trimmed_upper = upper.trim_start();
        if trimmed_upper.starts_with("PRIMARY KEY")
            || trimmed_upper.starts_with("FOREIGN KEY")
            || trimmed_upper.starts_with("UNIQUE")
            || trimmed_upper.starts_with("CHECK")
            || trimmed_upper.starts_with("CONSTRAINT")
        {
            continue;
        }
        let col_name = extract_column_ident(def);
        if col_name.is_empty() {
            continue;
        }
        let idx = columns.len();
        if upper.contains("INTEGER") && upper.contains("PRIMARY KEY") {
            integer_pk_col = Some(idx);
        }
        columns.push(col_name);
    }

    (columns, integer_pk_col)
}

fn extract_column_ident(def: &str) -> String {
    let trimmed = def.trim_start();
    if let Some(rest) = trimmed.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return rest[..end].to_string();
    }
    if let Some(rest) = trimmed.strip_prefix('`')
        && let Some(end) = rest.find('`')
    {
        return rest[..end].to_string();
    }
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        return rest[..end].to_string();
    }
    trimmed
        .split(|c: char| c.is_ascii_whitespace() || c == '(' || c == ',')
        .next()
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_create_table_columns_extracts_names_and_integer_pk() {
        let sql = "CREATE TABLE episode ( _id integer primary key autoincrement not null,fetch_target_id integer not null,no integer,url text COLLATE nocase,title text, order_no integer)";
        let (cols, pk) = parse_create_table_columns(sql);
        assert_eq!(
            cols,
            vec!["_id", "fetch_target_id", "no", "url", "title", "order_no"]
        );
        assert_eq!(pk, Some(0));
    }

    #[test]
    fn read_varint_decodes_single_and_multibyte_values() {
        assert_eq!(read_varint(&[0x00]).unwrap(), (0, 1));
        assert_eq!(read_varint(&[0x7f]).unwrap(), (127, 1));
        assert_eq!(read_varint(&[0x81, 0x00]).unwrap(), (128, 2));
        assert_eq!(read_varint(&[0x81, 0x7f]).unwrap(), (255, 2));
    }

    #[test]
    fn sqlite_database_rejects_invalid_magic_and_truncated_input() {
        assert!(matches!(
            SqliteDatabase::open(b"not sqlite"),
            Err(SqliteReadError::InvalidHeader)
        ));
    }
}
