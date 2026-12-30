
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_PORT: u16 = 8099;
const DEFAULT_DEBUG_PORT: u16 = 9222;
const TARGET_SELECT_TIMEOUT: f64 = 8.0;
const CDP_RECV_TIMEOUT: f64 = 10.0;
const CLS_THRESHOLD: f64 = 0.1;
const MAX_DIAGNOSTIC_EVENTS: usize = 500;
const MAX_REQUEST_URLS: usize = 500;
const READER_CONTENT: &str = "document.querySelector('.reader-content')";

const DIAGNOSTIC_EVENTS: [&str; 6] = [
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    "Log.entryAdded",
    "Network.loadingFailed",
    "Page.domContentEventFired",
    "Page.loadEventFired",
];

const BOOT_PROBE: &str = r#"
(() => {
  window.__orbBoot = { errors: [], events: [] };
  const note = (kind, text) => {
    const boot = window.__orbBoot;
    if (!boot || !Array.isArray(boot.events) || boot.events.length >= 50) return;
    boot.events.push(kind + ': ' + String(text));
  };
  window.addEventListener('error', (e) => {
    if (window.__orbBoot && window.__orbBoot.errors.length < 50) {
      window.__orbBoot.errors.push(String(e.message));
    }
    note('pageerror', e.message);
  });
  window.addEventListener('unhandledrejection', (e) => {
    if (window.__orbBoot && window.__orbBoot.errors.length < 50) {
      window.__orbBoot.errors.push(String(e.reason));
    }
    note('unhandledrejection', e.reason);
  });
  window.addEventListener('TrunkApplicationStarted', () => note('trunk', 'started'));
  document.addEventListener('DOMContentLoaded', () => note('dom', 'DOMContentLoaded'));
})()
"#;

const CLS_PROBE: &str = r#"
(() => {
  window.__orbCls = 0;
  window.__orbClsEntries = 0;
  window.__orbClsReady = false;
  try {
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (entry.hadRecentInput) continue;
        window.__orbCls += entry.value;
        window.__orbClsEntries += 1;
      }
    }).observe({type: 'layout-shift', buffered: true});
    window.__orbClsReady = true;
  } catch (e) {
    window.__orbClsError = String(e);
  }
})()
"#;

const BOOT_STATE: &str = r#"(() => {
  const boot = window.__orbBoot || {};
  return {
    url: location.href,
    readyState: document.readyState,
    bodyChildren: document.body ? document.body.children.length : -1,
    hasReader: document.querySelector('.reader-container') !== null,
    rustStartedAt: window.__orbRustStartedAt ?? null,
    rustMountedAt: window.__orbRustMountedAt ?? null,
    errors: boot.errors || [],
    events: boot.events || [],
    bodySnippet: document.body ? document.body.innerHTML.slice(0, 300) : ''
  };
})()"#;

type Res<T> = Result<T, String>;

impl Json {
    fn owned(s: String) -> Json {
        Json::Str(s)
    }

    fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }

    fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Json::as_str)
    }

    fn get_i64(&self, key: &str, default: i64) -> i64 {
        self.get(key).and_then(Json::as_i64).unwrap_or(default)
    }

    fn get_f64(&self, key: &str, default: f64) -> f64 {
        self.get(key).and_then(Json::as_f64).unwrap_or(default)
    }

    fn get_bool(&self, key: &str, default: bool) -> bool {
        self.get(key).and_then(Json::as_bool).unwrap_or(default)
    }
}

fn sleep_secs(secs: f64) {
    if secs > 0.0 {
        thread::sleep(Duration::from_secs_f64(secs));
    }
}

fn deadline_after(timeout: f64) -> Instant {
    Instant::now() + Duration::from_secs_f64(timeout.max(0.0))
}

fn format_float(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

fn python_list_repr(items: &[String]) -> String {
    let rendered: Vec<String> = items.iter().map(|s| py_repr_str(s)).collect();
    format!("[{}]", rendered.join(", "))
}

fn tall_png_py(width: usize, height: usize) -> Vec<u8> {
    tall_png(width, height)
}

fn build_sample(path: &Path) -> Res<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("サンプル出力先を作成できません: {}: {}", parent.display(), e))?;
    }
    let tall = tall_png_py(3000, 4000);
    let entries: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/nav.xhtml", NAV.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
        ("OEBPS/images/pic.png", &PNG_BYTES),
        ("OEBPS/images/tall.png", &tall),
        ("OEBPS/images/evil.svg", EVIL_SVG.as_bytes()),
    ];
    let bytes = build_zip(&entries);
    fs::write(path, bytes)
        .map_err(|e| format!("サンプル EPUB を書き込めません: {}: {}", path.display(), e))
}

fn build_zip_owned(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    build_zip(&refs)
}

fn write_zip_owned(path: &Path, entries: &[(String, Vec<u8>)]) -> Res<()> {
    let bytes = build_zip_owned(entries);
    fs::write(path, bytes)
        .map_err(|e| format!("ZIP を書き込めません: {}: {}", path.display(), e))
}

fn build_sample_epub2() -> Vec<u8> {
    let entries: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF2.as_bytes()),
        ("OEBPS/toc.ncx", NCX.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1_EPUB2.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2_EPUB2.as_bytes()),
    ];
    build_zip(&entries)
}

fn build_sample_continuous(chapter_count: usize) -> Vec<u8> {
    let mut manifest_items = vec![
        "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>"
            .to_string(),
    ];
    let mut spine_items: Vec<String> = Vec::new();
    let mut toc_items: Vec<String> = Vec::new();
    let mut chapters: Vec<(String, String)> = Vec::new();
    for index in 0..chapter_count {
        let num = index + 1;
        let href = format!("ch{}.xhtml", index);
        let title = format!("Continuous Chapter {}", num);
        manifest_items.push(format!(
            "<item id=\"ch{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
            index, href
        ));
        spine_items.push(format!("<itemref idref=\"ch{}\"/>", index));
        toc_items.push(format!("<li><a href=\"{}\">{}</a></li>", href, title));
        let paragraphs = (0..45)
            .map(|p| {
                format!(
                    "<p>Continuous paragraph {}-{} — 縦書きと連続スクロールの十分な長さを確保する本文サンプルです。</p>",
                    num, p
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>{title}</title></head>\n<body>\n<h1 id=\"top\">{title}</h1>\n<p>Continuous chapter {num} body.</p>\n{paragraphs}\n</body>\n</html>\n",
            title = title,
            num = num,
            paragraphs = paragraphs
        );
        chapters.push((format!("OEBPS/{}", href), xhtml));
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:title>Continuous Sample Book</dc:title>\n    <dc:language>ja</dc:language>\n    <dc:identifier id=\"pub-id\">urn:uuid:00000000-0000-0000-0000-000000000003</dc:identifier>\n    <meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\n  </metadata>\n  <manifest>\n    {}\n  </manifest>\n  <spine>\n    {}\n  </spine>\n</package>\n",
        manifest_items.join("\n    "),
        spine_items.join("\n    ")
    );
    let nav = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>Contents</title></head>\n<body><nav epub:type=\"toc\"><ol>\n{}\n</ol></nav></body></html>\n",
        toc_items.join("\n")
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER.as_bytes().to_vec(),
        ),
        ("OEBPS/content.opf".to_string(), opf.into_bytes()),
        ("OEBPS/nav.xhtml".to_string(), nav.into_bytes()),
    ];
    for (path, body) in chapters {
        entries.push((path, body.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    build_zip(&refs)
}

fn build_sample_regression() -> Vec<u8> {
    let mut manifest_items = vec![
        "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>"
            .to_string(),
    ];
    let mut spine_items: Vec<String> = Vec::new();
    let mut toc_items: Vec<String> = Vec::new();
    let mut chapters: Vec<(String, String)> = Vec::new();
    for index in 0..30 {
        let num = index + 1;
        let href = format!("ch{}.xhtml", index);
        let title = format!("合成回帰検証 第{}章", num);
        manifest_items.push(format!(
            "<item id=\"ch{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
            index, href
        ));
        spine_items.push(format!("<itemref idref=\"ch{}\"/>", index));
        toc_items.push(format!("<li><a href=\"{}\">{}</a></li>", href, title));
        let body = if index == 0 {
            let mut paragraphs = Vec::new();
            for i in 1..=60 {
                let marker = format!("PARA-{:03}", i);
                paragraphs.push(format!(
                    "<p class=\"para\" id=\"p-{:03}\"><span id=\"marker-{:03}\">{}</span> 合成回帰検証用の段落{}です。横画面での本文高さと実スクロール到達性、縦書きの冒頭表示・縦ホイール・横スワイプの挙動を確認するための完全に架空の本文を意図的に長めに配置しています。</p>",
                    i, i, marker, i
                ));
            }
            paragraphs.join("\n")
        } else {
            (1..=10)
                .map(|p| {
                    format!(
                        "<p>合成回帰検証 第{}章の段落{}。目次スクロール検証用の十分な長さの架空本文です。</p>",
                        num, p
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>{title}</title></head>\n<body>\n<h1 id=\"top\">{title}</h1>\n{body}\n</body>\n</html>\n",
            title = title,
            body = body
        );
        chapters.push((format!("OEBPS/{}", href), xhtml));
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:title>合成回帰検証用作品</dc:title>\n    <dc:language>ja</dc:language>\n    <dc:identifier id=\"pub-id\">urn:uuid:00000000-0000-0000-0000-000000000004</dc:identifier>\n    <meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\n  </metadata>\n  <manifest>\n    {}\n  </manifest>\n  <spine>\n    {}\n  </spine>\n</package>\n",
        manifest_items.join("\n    "),
        spine_items.join("\n    ")
    );
    let nav = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>Contents</title></head>\n<body><nav epub:type=\"toc\"><ol>\n{}\n</ol></nav></body></html>\n",
        toc_items.join("\n")
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER.as_bytes().to_vec(),
        ),
        ("OEBPS/content.opf".to_string(), opf.into_bytes()),
        ("OEBPS/nav.xhtml".to_string(), nav.into_bytes()),
    ];
    for (path, body) in chapters {
        entries.push((path, body.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    build_zip(&refs)
}
