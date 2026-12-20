use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::epub::EpubBook;
use crate::web_novel::WritingDirection;

use super::episode_zip::extract_episode_body_skipping_toc;
use super::json_backup::archive_limits_for_backup_max_bytes;
use super::*;

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, data) in entries {
            writer.start_file(*name, options).expect("start_file");
            writer.write_all(data).expect("write_all");
        }
        writer.finish().expect("finish");
    }
    cursor.into_inner()
}

#[test]
fn parse_novel_catalog_csv_handles_bom_crlf_and_quotes() {
    let csv = "\u{feff}タイトル,URL,フォルダ,ページ数,未読件数\r\n\"作品, \"\"壱\"\"\",https://example.com/1,お気に入り,12,3\r\n作品弐,https://example.com/2,,5,0\r\n";
    let rows = parse_novel_catalog_csv(csv).expect("valid csv");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].title, "作品, \"壱\"");
    assert_eq!(rows[0].folder, "お気に入り");
    assert_eq!(rows[0].page_count, 12);
    assert_eq!(rows[0].unread_count, 3);
    assert_eq!(rows[1].folder, "");
    assert_eq!(rows[1].page_count, 5);
}

#[test]
fn parse_novel_catalog_csv_rejects_bad_header_and_number() {
    let bad_header = "title,url,folder,pages,unread\n";
    assert!(matches!(
        parse_novel_catalog_csv(bad_header),
        Err(NovelArchiveError::InvalidHeader(_))
    ));

    let bad_num = "タイトル,URL,フォルダ,ページ数,未読件数\nA,https://example.com,F,abc,0\n";
    assert!(matches!(
        parse_novel_catalog_csv(bad_num),
        Err(NovelArchiveError::InvalidNumber {
            line: 2,
            column: "ページ数",
            ..
        })
    ));
}

#[test]
fn extract_episode_body_from_html_uses_configured_metadata_element() {
    let html = r#"<html><body><div id="novel_metadata">{"content":"一行目\n二行目"}</div><p>fallback</p></body></html>"#;
    assert_eq!(
        extract_episode_body_from_html(html, Some("novel_metadata")),
        "一行目\n二行目"
    );
    let fallback = extract_episode_body_from_html(html, None);
    assert!(fallback.contains("fallback"));
}

#[test]
fn extract_episode_body_from_html_falls_back_to_html_text() {
    let html = r#"<html><body><script>alert(1)</script><p>本文テスト</p></body></html>"#;
    let body = extract_episode_body_from_html(html, Some("novel_metadata"));
    assert!(body.contains("本文テスト"));
    assert!(!body.contains("alert"));
}

#[test]
fn extract_episode_body_from_html_prefers_known_body_container() {
    let html = r#"<html><body>
<header><nav>小説検索 ログイン</nav></header>
<div class="p-novel__body"><p>合成本文</p></div>
<footer>共通フッター</footer>
</body></html>"#;
    let via_archive = extract_episode_body_from_html(html, Some("novel_metadata"));
    assert_eq!(via_archive, "合成本文");
    let via_skip_toc = extract_episode_body_skipping_toc(html, Some("novel_metadata"));
    assert_eq!(via_skip_toc.as_deref(), Some("合成本文"));
}

#[test]
fn extract_episode_body_from_html_strips_page_chrome_in_fallback() {
    let html = r#"<html><body>
<header><nav>小説検索 ログイン</nav></header>
<aside>広告</aside>
<main><p>合成エピソード本文</p></main>
<form><button>検索送信</button></form>
<noscript>JavaScript を有効に</noscript>
<footer>共通フッター</footer>
</body></html>"#;
    let via_archive = extract_episode_body_from_html(html, Some("novel_metadata"));
    assert_eq!(via_archive, "合成エピソード本文");
    let via_skip_toc = extract_episode_body_skipping_toc(html, Some("novel_metadata"));
    assert_eq!(via_skip_toc.as_deref(), Some("合成エピソード本文"));
    assert!(!via_archive.contains("小説検索"));
    assert!(!via_archive.contains("共通フッター"));
}

#[test]
fn extract_nested_episode_zip_unwraps_nested_zip_and_sorts() {
    let inner2 = make_zip(&[(
        "2",
        r#"<html><body><div id="novel_metadata">{"content":"第二話本文"}</div></body></html>"#
            .as_bytes(),
    )]);
    let inner1 = make_zip(&[(
        "1",
        r#"<html><body><p>第一話本文</p></body></html>"#.as_bytes(),
    )]);
    let outer = make_zip(&[("/2", &inner2), ("/1", &inner1)]);

    let episodes = extract_nested_episode_zip(
        &outer,
        &ArchiveImportLimits::default(),
        Some("novel_metadata"),
    )
    .expect("extract");
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].0, 1);
    assert!(episodes[0].1.contains("第一話本文"));
    assert_eq!(episodes[1].0, 2);
    assert_eq!(episodes[1].1, "第二話本文");
}

#[test]
fn extract_nested_episode_zip_skips_toc_page_entries() {
    let toc_with_markers = r#"<html><body>
        <div class="p-eplist">
            <a href="/work/1/">第1話</a>
            <a href="/work/2/">第2話</a>
        </div>
    </body></html>"#;
    let toc_with_timestamps = r#"<html><body>
        <p>(改：2026/01/01 10:00)</p>
        <p>(改：2026/01/02 11:00)</p>
    </body></html>"#;
    let real_episode = r#"<html><body><div id="novel_metadata">{"content":"合成した本文テキスト"}</div></body></html>"#;
    let inner0 = make_zip(&[("0", toc_with_markers.as_bytes())]);
    let inner1 = make_zip(&[("1", real_episode.as_bytes())]);
    let inner3 = make_zip(&[("3", toc_with_timestamps.as_bytes())]);
    let outer = make_zip(&[("/0", &inner0), ("/1", &inner1), ("/3", &inner3)]);

    let episodes = extract_nested_episode_zip(
        &outer,
        &ArchiveImportLimits::default(),
        Some("novel_metadata"),
    )
    .expect("extract");
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0].0, 1);
    assert_eq!(episodes[0].1, "合成した本文テキスト");
}

#[test]
fn extract_nested_episode_zip_rejects_path_traversal_and_limits() {
    let traversal = make_zip(&[("../evil", b"x")]);
    assert!(matches!(
        extract_nested_episode_zip(&traversal, &ArchiveImportLimits::default(), None),
        Err(NovelArchiveError::UnsafePath(_))
    ));

    let big = make_zip(&[("1", b"0123456789abcdef")]);
    let tiny_limits = ArchiveImportLimits {
        max_entries: 10,
        max_entry_bytes: 4,
        max_total_bytes: 100,
    };
    assert!(matches!(
        extract_nested_episode_zip(&big, &tiny_limits, None),
        Err(NovelArchiveError::EntryTooLarge { .. })
    ));
}

#[test]
fn build_archive_epub3_bytes_roundtrips_with_epub_book() {
    let episodes = vec![
        (1, "｜吾輩《わがはい》は猫である。".to_string()),
        (2, "名前はまだ無い。".to_string()),
    ];
    let epub = build_archive_epub3_bytes(
        "テスト作品",
        "著者",
        Some("https://example.com/novel/1"),
        &episodes,
        WritingDirection::VerticalRtl,
    )
    .expect("build epub3");
    let book = EpubBook::open_owned(epub).expect("reopen epub3");
    assert_eq!(book.metadata().title.as_deref(), Some("テスト作品"));
    assert_eq!(book.chapters().len(), 2);
    let ch0 = book.chapter_html(0).expect("ch0");
    assert!(ch0.contains("<ruby>吾輩<rt>わがはい</rt></ruby>"));
}

#[test]
fn parse_novel_catalog_csv_rejects_oversized_input() {
    let mut oversized = String::from("タイトル,URL,フォルダ,ページ数,未読件数\n");
    oversized.push_str(&"a".repeat(MAX_CATALOG_CSV_BYTES));
    assert!(matches!(
        parse_novel_catalog_csv(&oversized),
        Err(NovelArchiveError::CsvTooLarge {
            max: MAX_CATALOG_CSV_BYTES
        })
    ));
}

#[test]
fn extract_nested_episode_zip_rejects_duplicate_episode_keys() {
    let dup = make_zip(&[
        ("1", b"<html><body><p>first</p></body></html>"),
        ("/1", b"<html><body><p>second</p></body></html>"),
    ]);
    assert!(matches!(
        extract_nested_episode_zip(&dup, &ArchiveImportLimits::default(), None),
        Err(NovelArchiveError::DuplicateEpisode { episode: 1 })
    ));
}

#[test]
fn import_web_novel_backup_json_parses_novels_and_reports_partial_failures() {
    let raw = r#"{
        "novels": [
            {
                "title": "星屑の旅路",
                "author": "山田太郎",
                "url": "https://example.com/star",
                "folder": "SF",
                "tags": ["長編", "SF"],
                "favorite": true,
                "progressPercent": 42,
                "chapters": [
                    { "title": "プロローグ", "body": "｜宇宙《そら》への旅が始まった。" },
                    { "title": "第一章", "body": "船は静かに出航した。" }
                ]
            },
            {
                "title": "   ",
                "author": "無効"
            }
        ]
    }"#;
    let report = import_web_novel_backup_json(raw, true).expect("parse backup json");
    assert_eq!(report.books.len(), 1);
    assert_eq!(report.failed_count, 1);
    let book = &report.books[0];
    assert_eq!(book.title, "星屑の旅路");
    assert_eq!(book.author, "山田太郎");
    assert_eq!(book.tags, vec!["長編".to_string(), "SF".to_string()]);
    assert!(book.favorite);
    assert_eq!(book.progress_percent, 42);
    assert_eq!(book.chapter_count, 2);
    let epub = book.epub_bytes.as_ref().expect("epub generated");
    let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
    assert_eq!(reopened.chapters().len(), 2);
}

#[test]
fn import_web_novel_backup_json_rejects_oversized_or_invalid_root() {
    assert!(matches!(
        import_web_novel_backup_json("not json", false),
        Err(NovelArchiveError::InvalidJson(_))
    ));
    assert!(matches!(
        import_web_novel_backup_json("{}", false),
        Err(NovelArchiveError::InvalidJson(_))
    ));
}

#[test]
fn import_web_novel_backup_zip_handles_nested_episodes_and_json_and_csv() {
    let inner1 = make_zip(&[(
        "1",
        r#"<html><body><div id="novel_metadata">{"content":"第一話本文"}</div></body></html>"#
            .as_bytes(),
    )]);
    let ep_zip = make_zip(&[("/1", &inner1)]);
    let report = import_web_novel_backup_zip(&ep_zip, "バックアップ作品", false)
        .expect("zip episode import");
    assert_eq!(report.books.len(), 1);
    assert_eq!(report.books[0].title, "バックアップ作品");
    assert!(report.books[0].epub_bytes.is_some());

    let json_zip = make_zip(&[(
        "backup.json",
        r#"[{"title":"JSON作品","author":"著者A","chapters":[{"title":"1","body":"本文"}]}]"#
            .as_bytes(),
    )]);
    let json_report =
        import_web_novel_backup_zip(&json_zip, "ignored", false).expect("zip json import");
    assert_eq!(json_report.books.len(), 1);
    assert_eq!(json_report.books[0].title, "JSON作品");
    assert!(json_report.books[0].epub_bytes.is_some());

    let csv_zip = make_zip(&[(
        "catalog.csv",
        "タイトル,URL,フォルダ,ページ数,未読件数\nCSV作品,https://example.com/c,異世界,10,2\n"
            .as_bytes(),
    )]);
    let csv_report =
        import_web_novel_backup_zip(&csv_zip, "ignored", false).expect("zip csv import");
    assert_eq!(csv_report.books.len(), 1);
    assert_eq!(csv_report.books[0].title, "CSV作品");
    assert_eq!(csv_report.books[0].tags, vec!["異世界".to_string()]);
    assert_eq!(csv_report.books[0].progress_percent, 80);
}

#[test]
fn import_web_novel_backup_json_with_limit_enforces_custom_and_unlimited_modes() {
    let raw = r#"[{"title":"上限テスト","author":"著者","chapters":[{"title":"1","body":"本文テスト"}]}]"#;
    let exact_len = raw.len();

    let ok = import_web_novel_backup_json_with_limit(raw, false, Some(exact_len))
        .expect("exact limit should succeed");
    assert_eq!(ok.books.len(), 1);
    assert_eq!(ok.books[0].title, "上限テスト");

    assert!(matches!(
        import_web_novel_backup_json_with_limit(raw, false, Some(exact_len - 1)),
        Err(NovelArchiveError::JsonTooLarge { max }) if max == exact_len - 1
    ));

    let unlimited = import_web_novel_backup_json_with_limit(raw, false, None)
        .expect("unlimited mode should succeed");
    assert_eq!(unlimited.books.len(), 1);
}

#[test]
fn import_web_novel_backup_zip_with_limit_enforces_custom_unlimited_and_safety() {
    let zip_bytes = make_zip(&[(
        "backup.json",
        r#"[{"title":"ZIP上限テスト","author":"著者","chapters":[{"title":"1","body":"本文"}]}]"#
            .as_bytes(),
    )]);
    let exact_len = zip_bytes.len();

    let ok = import_web_novel_backup_zip_with_limit(&zip_bytes, "fallback", false, Some(exact_len))
        .expect("exact zip limit should succeed");
    assert_eq!(ok.books.len(), 1);
    assert_eq!(ok.books[0].title, "ZIP上限テスト");

    assert!(matches!(
        import_web_novel_backup_zip_with_limit(
            &zip_bytes,
            "fallback",
            false,
            Some(exact_len - 1),
        ),
        Err(NovelArchiveError::ZipTooLarge { max }) if max == exact_len - 1
    ));

    let unlimited = import_web_novel_backup_zip_with_limit(&zip_bytes, "fallback", false, None)
        .expect("unlimited zip should succeed");
    assert_eq!(unlimited.books.len(), 1);

    let traversal = make_zip(&[("../evil.json", b"[]")]);
    assert!(matches!(
        import_web_novel_backup_zip_with_limit(&traversal, "fallback", false, None),
        Err(NovelArchiveError::UnsafePath(_))
    ));
}

#[test]
fn archive_limits_for_backup_max_bytes_scales_expansion_limits() {
    let default = ArchiveImportLimits::default();
    let scaled_256 = archive_limits_for_backup_max_bytes(Some(256 * 1024 * 1024));
    assert_eq!(scaled_256.max_entries, default.max_entries);
    assert_eq!(scaled_256.max_total_bytes, 1024 * 1024 * 1024);
    assert_eq!(scaled_256.max_entry_bytes, 1024 * 1024 * 1024);

    let small = archive_limits_for_backup_max_bytes(Some(1024));
    assert_eq!(small.max_total_bytes, default.max_total_bytes);
    assert_eq!(small.max_entry_bytes, default.max_entry_bytes);

    let unlimited = archive_limits_for_backup_max_bytes(None);
    assert_eq!(unlimited.max_entries, default.max_entries);
    assert_eq!(unlimited.max_total_bytes, u64::MAX);
    assert_eq!(unlimited.max_entry_bytes, u64::MAX);
}

fn encode_sqlite_varint(mut v: u64, out: &mut Vec<u8>) {
    if v < 0x80 {
        out.push(v as u8);
        return;
    }
    let mut chunks = Vec::new();
    while v > 0 {
        chunks.push((v & 0x7F) as u8);
        v >>= 7;
    }
    for i in (0..chunks.len()).rev() {
        let mut b = chunks[i];
        if i != 0 {
            b |= 0x80;
        }
        out.push(b);
    }
}

enum TestSqlVal<'a> {
    Null,
    Int(i64),
    Text(&'a str),
}

fn encode_sqlite_record(vals: &[TestSqlVal<'_>]) -> Vec<u8> {
    let mut header = Vec::new();
    let mut body = Vec::new();
    for val in vals {
        match val {
            TestSqlVal::Null => encode_sqlite_varint(0, &mut header),
            TestSqlVal::Int(0) => encode_sqlite_varint(8, &mut header),
            TestSqlVal::Int(1) => encode_sqlite_varint(9, &mut header),
            TestSqlVal::Int(n) => {
                encode_sqlite_varint(6, &mut header);
                body.extend_from_slice(&n.to_be_bytes());
            }
            TestSqlVal::Text(s) => {
                let b = s.as_bytes();
                encode_sqlite_varint((b.len() as u64) * 2 + 13, &mut header);
                body.extend_from_slice(b);
            }
        }
    }
    let mut full_header_len = header.len() + 1;
    let mut len_buf = Vec::new();
    encode_sqlite_varint(full_header_len as u64, &mut len_buf);
    if len_buf.len() > 1 {
        full_header_len = header.len() + len_buf.len();
        len_buf.clear();
        encode_sqlite_varint(full_header_len as u64, &mut len_buf);
    }
    let mut record = len_buf;
    record.extend_from_slice(&header);
    record.extend_from_slice(&body);
    record
}

fn build_leaf_table_page(
    page_size: usize,
    header_offset: usize,
    rows: &[(i64, Vec<u8>)],
) -> Vec<u8> {
    let mut page = vec![0u8; page_size];
    let mut cell_content_area = page_size;
    let mut cell_ptrs = Vec::with_capacity(rows.len());

    for (rowid, record) in rows {
        let mut cell = Vec::new();
        encode_sqlite_varint(record.len() as u64, &mut cell);
        encode_sqlite_varint(*rowid as u64, &mut cell);
        cell.extend_from_slice(record);
        cell_content_area -= cell.len();
        page[cell_content_area..cell_content_area + cell.len()].copy_from_slice(&cell);
        cell_ptrs.push(cell_content_area as u16);
    }

    page[header_offset] = 0x0D;
    let count_bytes = (rows.len() as u16).to_be_bytes();
    page[header_offset + 3..header_offset + 5].copy_from_slice(&count_bytes);
    let content_bytes = (cell_content_area as u16).to_be_bytes();
    page[header_offset + 5..header_offset + 7].copy_from_slice(&content_bytes);

    let ptr_start = header_offset + 8;
    for (idx, ptr) in cell_ptrs.iter().enumerate() {
        page[ptr_start + idx * 2..ptr_start + idx * 2 + 2].copy_from_slice(&ptr.to_be_bytes());
    }
    page
}

fn build_test_webnovel_db(
    targets: &[(i64, Vec<TestSqlVal<'_>>)],
    episodes: &[(i64, Vec<TestSqlVal<'_>>)],
) -> Vec<u8> {
    let page_size = 4096usize;
    let fetch_target_sql = "CREATE TABLE fetch_target (_id integer primary key autoincrement not null, url text not null, title text, group_name text, unread int default 0, user_name text, tags text)";
    let episode_sql = "CREATE TABLE episode (_id integer primary key autoincrement not null, fetch_target_id integer not null, no integer, title text, edit_title text, is_read int, is_visible int default 1, order_no integer)";

    let master_rows = vec![
        (
            1,
            encode_sqlite_record(&[
                TestSqlVal::Text("table"),
                TestSqlVal::Text("fetch_target"),
                TestSqlVal::Text("fetch_target"),
                TestSqlVal::Int(2),
                TestSqlVal::Text(fetch_target_sql),
            ]),
        ),
        (
            2,
            encode_sqlite_record(&[
                TestSqlVal::Text("table"),
                TestSqlVal::Text("episode"),
                TestSqlVal::Text("episode"),
                TestSqlVal::Int(3),
                TestSqlVal::Text(episode_sql),
            ]),
        ),
    ];

    let mut page1 = build_leaf_table_page(page_size, 100, &master_rows);
    page1[0..16].copy_from_slice(b"SQLite format 3\0");
    page1[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());
    page1[18] = 1;
    page1[19] = 1;
    page1[21] = 64;
    page1[22] = 32;
    page1[23] = 32;
    page1[28..32].copy_from_slice(&3u32.to_be_bytes());
    page1[56..60].copy_from_slice(&1u32.to_be_bytes());

    let target_records: Vec<(i64, Vec<u8>)> = targets
        .iter()
        .map(|(id, cols)| (*id, encode_sqlite_record(cols)))
        .collect();
    let page2 = build_leaf_table_page(page_size, 0, &target_records);

    let episode_records: Vec<(i64, Vec<u8>)> = episodes
        .iter()
        .map(|(id, cols)| (*id, encode_sqlite_record(cols)))
        .collect();
    let page3 = build_leaf_table_page(page_size, 0, &episode_records);

    let mut db = Vec::with_capacity(page_size * 3);
    db.extend_from_slice(&page1);
    db.extend_from_slice(&page2);
    db.extend_from_slice(&page3);
    db
}

#[test]
fn import_web_novel_backup_zip_supports_real_webnovelreader_layout_and_skips_completion_marker() {
    let db = build_test_webnovel_db(
        &[
            (
                10,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Text("https://example.invalid/novels/moonlight"),
                    TestSqlVal::Text("架空の月光紀行"),
                    TestSqlVal::Text("ファンタジー"),
                    TestSqlVal::Int(1),
                    TestSqlVal::Text("架空著者"),
                    TestSqlVal::Text("長編, 旅"),
                ],
            ),
            (
                20,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Text("http://insecure.example.invalid/novels/draft"),
                    TestSqlVal::Text("未取得テスト作品"),
                    TestSqlVal::Text("メモ"),
                    TestSqlVal::Int(0),
                    TestSqlVal::Null,
                    TestSqlVal::Null,
                ],
            ),
        ],
        &[
            (
                101,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Int(10),
                    TestSqlVal::Int(1),
                    TestSqlVal::Text("序章・旅立ち"),
                    TestSqlVal::Null,
                    TestSqlVal::Int(1),
                    TestSqlVal::Int(1),
                    TestSqlVal::Null,
                ],
            ),
            (
                102,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Int(10),
                    TestSqlVal::Int(2),
                    TestSqlVal::Text("元のタイトル"),
                    TestSqlVal::Text("改題・銀の街"),
                    TestSqlVal::Int(0),
                    TestSqlVal::Int(1),
                    TestSqlVal::Null,
                ],
            ),
            (
                103,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Int(10),
                    TestSqlVal::Int(3),
                    TestSqlVal::Text("非表示エピソード"),
                    TestSqlVal::Null,
                    TestSqlVal::Int(0),
                    TestSqlVal::Int(0),
                    TestSqlVal::Null,
                ],
            ),
        ],
    );

    let inner_ep1 = make_zip(&[(
        "101",
        "<html><body><p>静かな夜に旅が始まった。</p></body></html>".as_bytes(),
    )]);
    let inner_ep2 = make_zip(&[(
        "102",
        "<html><body><p>銀色の塔が遠くに見えた。</p></body></html>".as_bytes(),
    )]);
    let all_zip_10 = make_zip(&[("/101", &inner_ep1), ("/102", &inner_ep2)]);

    let backup_zip = make_zip(&[
        (
            "__webnovel__/completion-start.json",
            br#"{"proofVersion":1,"runId":"test-run-001"}"#,
        ),
        ("info", b"2"),
        ("webnovel.db", &db),
        ("ep_data/10/all.zip", &all_zip_10),
    ]);

    let report =
        import_web_novel_backup_zip(&backup_zip, "fallback", true).expect("real backup zip");
    assert_eq!(report.failed_count, 0);
    assert!(report.errors.is_empty());
    assert_eq!(report.books.len(), 2);

    let book1 = &report.books[0];
    assert_eq!(book1.title, "架空の月光紀行");
    assert_eq!(book1.author, "架空著者");
    assert_eq!(
        book1.source_url.as_deref(),
        Some("https://example.invalid/novels/moonlight")
    );
    assert_eq!(book1.stable_source_key.as_deref(), Some("db:10"));
    assert_eq!(
        book1.tags,
        vec![
            "ファンタジー".to_string(),
            "長編".to_string(),
            "旅".to_string()
        ]
    );
    assert_eq!(book1.progress_percent, 50);
    assert_eq!(book1.chapter_count, 2);

    let epub = book1.epub_bytes.as_ref().expect("epub generated");
    let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
    assert_eq!(reopened.chapters().len(), 2);
    let ch0 = reopened.chapter_html(0).unwrap();
    let ch1 = reopened.chapter_html(1).unwrap();
    assert!(ch0.contains("序章・旅立ち"));
    assert!(ch0.contains("静かな夜に旅が始まった。"));
    assert!(ch1.contains("改題・銀の街"));
    assert!(ch1.contains("銀色の塔が遠くに見えた。"));

    let book2 = &report.books[1];
    assert_eq!(book2.title, "未取得テスト作品");
    assert_eq!(book2.source_url, None);
    assert_eq!(book2.stable_source_key.as_deref(), Some("db:20"));
    assert_eq!(book2.chapter_count, 0);
    assert!(book2.epub_bytes.is_none());
}

#[test]
fn import_web_novel_backup_zip_skips_toc_page_in_ep_data_and_hidden_extra_entries() {
    let db = build_test_webnovel_db(
        &[(
            30,
            vec![
                TestSqlVal::Null,
                TestSqlVal::Text("https://example.invalid/novels/synthetic-target"),
                TestSqlVal::Text("合成バックアップ作品"),
                TestSqlVal::Null,
                TestSqlVal::Int(1),
                TestSqlVal::Text("合成著者"),
                TestSqlVal::Null,
            ],
        )],
        &[
            (
                301,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Int(30),
                    TestSqlVal::Int(1),
                    TestSqlVal::Text("第1話 本文"),
                    TestSqlVal::Null,
                    TestSqlVal::Int(1),
                    TestSqlVal::Int(1),
                    TestSqlVal::Null,
                ],
            ),
            (
                302,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Int(30),
                    TestSqlVal::Int(2),
                    TestSqlVal::Text("非表示の余剰話"),
                    TestSqlVal::Null,
                    TestSqlVal::Int(0),
                    TestSqlVal::Int(0),
                    TestSqlVal::Null,
                ],
            ),
        ],
    );

    let toc_html = r#"<html><body><div class="p-eplist">
        <a href="/novels/30/1/">第1話 本文</a>
        <a href="/novels/30/2/">第2話 本文</a>
    </div></body></html>"#;
    let toc_timestamps = r#"<html><body>
        <p>(改：2026/02/01 09:00)</p>
        <p>(改：2026/02/02 09:00)</p>
    </body></html>"#;
    let real_episode = r#"<html><body><div id="novel_metadata">{"content":"第1話の本文だけが入る"}</div></body></html>"#;
    let inner0 = make_zip(&[("0", toc_html.as_bytes())]);
    let inner301 = make_zip(&[("301", real_episode.as_bytes())]);
    let inner302 = make_zip(&[("302", toc_timestamps.as_bytes())]);
    let all_zip = make_zip(&[("/0", &inner0), ("/301", &inner301), ("/302", &inner302)]);
    let backup_zip = make_zip(&[("webnovel.db", &db), ("ep_data/30/all.zip", &all_zip)]);

    let report =
        import_web_novel_backup_zip(&backup_zip, "fallback", false).expect("backup import");
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.books.len(), 1);
    let book = &report.books[0];
    assert_eq!(book.chapter_count, 1);
    let epub = book.epub_bytes.as_ref().expect("epub generated");
    let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
    assert_eq!(reopened.chapters().len(), 1);
    let chapter_html = reopened.chapter_html(0).unwrap();
    assert!(chapter_html.contains("第1話の本文だけが入る"));
    assert!(!chapter_html.contains("p-eplist"));
    assert!(!chapter_html.contains("改："));
}

#[test]
fn json_backup_stable_source_keys_prefer_explicit_ids_and_keep_same_url_items_distinct() {
    let raw = r#"[
        {"id":"n-1","title":"架空作品A","url":"https://example.invalid/shared"},
        {"id":"n-2","title":"架空作品B","url":"https://example.invalid/shared"}
    ]"#;
    let report = import_web_novel_backup_json(raw, false).expect("parse backup json");
    assert_eq!(report.books.len(), 2);
    assert_eq!(
        report.books[0].stable_source_key.as_deref(),
        Some("json:n-1")
    );
    assert_eq!(
        report.books[1].stable_source_key.as_deref(),
        Some("json:n-2")
    );

    let url_only = r#"[{"title":"架空作品C","url":"https://example.invalid/shared"}]"#;
    let first = import_web_novel_backup_json(url_only, false).expect("url stable key");
    let second = import_web_novel_backup_json(url_only, false).expect("url stable key repeat");
    assert_eq!(
        first.books[0].stable_source_key.as_deref(),
        Some("url:https://example.invalid/shared")
    );
    assert_eq!(
        first.books[0].stable_source_key,
        second.books[0].stable_source_key
    );

    let url_less = r#"[{"title":"架空作品D","author":"架空著者"}]"#;
    let url_less_report =
        import_web_novel_backup_json(url_less, false).expect("url-less stable key");
    assert_eq!(
        url_less_report.books[0].stable_source_key.as_deref(),
        Some("json:title:架空作品D|架空著者")
    );
}

#[test]
fn import_web_novel_backup_zip_falls_back_to_ep_data_without_db() {
    let inner = make_zip(&[(
        "1",
        "<html><body><p>DBなしフォールバック本文</p></body></html>".as_bytes(),
    )]);
    let all_zip = make_zip(&[("/1", &inner)]);
    let backup_zip = make_zip(&[
        (
            "__webnovel__/completion-start.json",
            br#"{"proofVersion":1}"#,
        ),
        ("ep_data/42/all.zip", &all_zip),
    ]);

    let report =
        import_web_novel_backup_zip(&backup_zip, "アーカイブ", false).expect("ep_data fallback");
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.books.len(), 1);
    assert_eq!(report.books[0].title, "アーカイブ (42)");
    assert_eq!(
        report.books[0].stable_source_key.as_deref(),
        Some("ep_data:42")
    );
    assert!(report.books[0].epub_bytes.is_some());
}

#[test]
fn import_web_novel_backup_zip_rejects_corrupt_webnovel_db() {
    let backup_zip = make_zip(&[
        (
            "__webnovel__/completion-start.json",
            br#"{"proofVersion":1}"#,
        ),
        ("webnovel.db", b"corrupt database bytes"),
    ]);
    assert!(matches!(
        import_web_novel_backup_zip(&backup_zip, "fallback", false),
        Err(NovelArchiveError::InvalidDatabase(_))
    ));
}
