use super::view_model::{AppViewModel, UiAction, UiError};
use crate::state::Screen;
use crate::web_novel::{NovelUrlError, WebNovelSessionError};

const BASE: &str = "https://example.invalid/novel/001/";
const EP1: &str = "https://example.invalid/novel/001/1";
const EP2: &str = "https://example.invalid/novel/001/2";
const EP3: &str = "https://example.invalid/novel/001/3";

fn toc_html(episodes: &[(&str, &str)]) -> String {
    let links = episodes
        .iter()
        .map(|(href, title)| format!("<li><a href=\"{href}\">{title}</a></li>"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<!DOCTYPE html><html><body>
<h1 class="p-novel__title">合成作品</h1>
<div class="p-novel__author">作者：合成著者</div>
<div class="p-eplist">{links}</div>
</body></html>"#
    )
}

fn episode_html(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html><body>
<h1 class="p-novel__title">{title}</h1>
<div class="p-novel__body"><p>{body}</p></div>
</body></html>"#
    )
}

fn model_with_two_episodes() -> AppViewModel {
    AppViewModel::with_local_novel_pages(vec![
        (
            BASE.to_string(),
            toc_html(&[("/novel/001/1", "第一話"), ("/novel/001/2", "第二話")]),
        ),
        (
            EP1.to_string(),
            episode_html("第一話", "第一話の合成本文です。"),
        ),
        (
            EP2.to_string(),
            episode_html("第二話", "第二話の合成本文です。"),
        ),
    ])
    .expect("local fixture pages")
}

#[test]
fn url_input_registration_updates_snapshot_and_rejects_invalid_input() {
    let mut model = model_with_two_episodes();
    model
        .dispatch(UiAction::SetWebNovelUrlInput(BASE.to_string()))
        .expect("set input");
    assert_eq!(model.snapshot().bookshelf.web_novel.url_input, BASE);
    assert_eq!(model.web_novel_input(), BASE);

    model
        .dispatch(UiAction::UpdateWebNovel {
            url: BASE.to_string(),
        })
        .expect_err("update before registration fails");
    assert!(model.snapshot().error_message.is_some());

    model
        .dispatch(UiAction::RegisterWebNovelFromInput)
        .expect("register from input");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.screen, Screen::Bookshelf);
    assert_eq!(snapshot.bookshelf.total_books, 1);
    assert_eq!(snapshot.bookshelf.books[0].title, "合成作品");
    assert_eq!(snapshot.bookshelf.books[0].authors, "合成著者");
    assert_eq!(snapshot.bookshelf.books[0].chapter_count, 2);
    assert_eq!(
        snapshot.bookshelf.web_novel.last_registered_id.as_deref(),
        Some(format!("web-novel:{BASE}").as_str())
    );
    assert_eq!(snapshot.bookshelf.web_novel.last_shared_url, None);
    assert!(snapshot.status_message.is_some());

    let before = model.snapshot().bookshelf.total_books;
    for invalid in [
        "http://example.invalid/novel/001/",
        "https://127.0.0.1/novel/001/",
        "https://novel.pixiv.net/12345",
        "URL を含まない共有テキスト",
    ] {
        let error = model
            .dispatch(UiAction::RegisterWebNovel {
                url: invalid.to_string(),
            })
            .expect_err("invalid URL must fail closed");
        assert!(matches!(
            error,
            UiError::WebNovelUrl(NovelUrlError::NoHttpUrl | NovelUrlError::Rejected(_))
        ));
        assert!(model.snapshot().error_message.is_some());
    }
    assert_eq!(model.snapshot().bookshelf.total_books, before);
}

#[test]
fn shared_text_trigger_registers_extracts_url_and_updates_existing_entry() {
    let mut model = model_with_two_episodes();
    model
        .dispatch(UiAction::ReceiveSharedText {
            text: "合成タイトル\n「https://example.invalid/novel/001/）」".to_string(),
        })
        .expect("shared text triggers registration");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.bookshelf.total_books, 1);
    assert_eq!(
        snapshot.bookshelf.web_novel.last_shared_url.as_deref(),
        Some(BASE)
    );
    assert_eq!(snapshot.bookshelf.web_novel.url_input, BASE);
    let book_id = snapshot.bookshelf.books[0].id.clone();
    assert_eq!(book_id, format!("web-novel:{BASE}"));

    model
        .add_local_novel_page(
            BASE,
            toc_html(&[
                ("/novel/001/1", "第一話"),
                ("/novel/001/2", "第二話"),
                ("/novel/001/3", "第三話"),
            ]),
        )
        .expect("updated toc");
    model
        .add_local_novel_page(EP3, episode_html("第三話", "第三話の合成本文です。"))
        .expect("third episode");
    model
        .dispatch(UiAction::UpdateWebNovel {
            url: BASE.to_string(),
        })
        .expect("diff update");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.bookshelf.total_books, 1);
    assert_eq!(snapshot.bookshelf.books[0].chapter_count, 3);
    assert_eq!(
        snapshot.bookshelf.web_novel.last_updated_id.as_deref(),
        Some(format!("web-novel:{BASE}").as_str())
    );
    assert!(
        snapshot
            .status_message
            .as_deref()
            .is_some_and(|message| message.contains("1 話追加"))
    );

    model
        .add_local_novel_page(
            BASE,
            toc_html(&[
                ("/novel/001/1", "第一話"),
                ("/novel/001/2", "第二話"),
                ("/novel/001/3", "第三話"),
                ("/novel/001/4", "第四話"),
            ]),
        )
        .expect("fourth toc");
    model
        .add_local_novel_page(
            "https://example.invalid/novel/001/4",
            episode_html("第四話", "第四話の合成本文です。"),
        )
        .expect("fourth episode");
    model
        .dispatch(UiAction::ReceiveSharedText {
            text: BASE.to_string(),
        })
        .expect("resharing registered URL triggers diff update");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.bookshelf.total_books, 1);
    assert_eq!(snapshot.bookshelf.books[0].chapter_count, 4);
    assert_eq!(
        snapshot.bookshelf.web_novel.last_updated_id.as_deref(),
        Some(book_id.as_str())
    );
}

#[test]
fn shared_text_rejects_blank_and_invalid_scheme_without_registering() {
    let mut model = model_with_two_episodes();
    for invalid in [
        "   ",
        "ftp://example.invalid/novel/001/",
        "javascript:alert(1)",
    ] {
        assert!(
            model
                .dispatch(UiAction::ReceiveSharedText {
                    text: invalid.to_string(),
                })
                .is_err()
        );
        assert!(model.snapshot().error_message.is_some());
        assert_eq!(model.snapshot().bookshelf.total_books, 0);
    }
}

#[test]
fn duplicate_url_registration_fails_with_already_registered() {
    let mut model = model_with_two_episodes();
    model
        .dispatch(UiAction::RegisterWebNovel {
            url: BASE.to_string(),
        })
        .expect("initial registration");
    let before = model.snapshot().bookshelf.total_books;
    assert!(matches!(
        model.dispatch(UiAction::RegisterWebNovel {
            url: BASE.to_string(),
        }),
        Err(UiError::WebNovel(WebNovelSessionError::AlreadyRegistered(
            _
        )))
    ));
    assert_eq!(model.snapshot().bookshelf.total_books, before);
}
