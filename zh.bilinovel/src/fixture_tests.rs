use aidoku::alloc::String;
const URL: &str = "https://www.bilinovel.com/novel/2858/175519.html";
fn read_fragment(html: &str) -> aidoku::Result<String> {
    super::html::extract_fragment(html, super::restore::parse_chapter_id(html), None, URL)
}
use aidoku_test::aidoku_test;
const NOTICE: &str = include_str!("../fixtures/notice.html");

#[aidoku_test]
fn screenshot_notice_is_not_a_chapter() {
    assert!(matches!(read_fragment(NOTICE), Err(aidoku::AidokuError::Message(m)) if m.contains("兼容提示")));
}
#[aidoku_test]
fn recover_body_on_both_sides() {
    let html = NOTICE.replace("<p>抱歉", "<p>序幕。</p><p>抱歉").replace("</div>", "<p>新的旅程。</p></div>");
    let text = read_fragment(&html).unwrap();
    assert_eq!(text.split_whitespace().collect::<aidoku::alloc::Vec<_>>(), ["序幕。", "新的旅程。"]);
}
#[aidoku_test]
fn keep_browser_names_in_dialogue() {
    let text = read_fragment("<div id='acontent'><p>抱歉，你用 Chrome 浏览器还是 Safari 浏览器？</p></div>").unwrap();
    assert_eq!(text, "抱歉，你用 Chrome 浏览器还是 Safari 浏览器？");
}
#[aidoku_test]
fn ignore_notice_in_script() {
    let html = aidoku::alloc::format!("<script>{NOTICE}</script><div id='acontent'><p>真实正文。</p></div>");
    assert_eq!(read_fragment(&html).unwrap(), "真实正文。");
}

#[aidoku_test]
fn notice_with_links_and_emoticon() {
    let html = NOTICE.replace("<p>抱歉", "<p>（0 0）</p><p>抱歉").replace("Chrome浏览器", "<a href='https://example.org'>Chrome浏览器</a>");
    assert!(matches!(read_fragment(&html), Err(aidoku::AidokuError::Message(m)) if m.contains("兼容提示")));
}

#[aidoku_test]
fn chapter_175519_keeps_partial_final_paragraph_and_reader_url() {
    let html = include_str!("../fixtures/chapter-175519.html");
    assert_eq!(super::restore::parse_chapter_id(html), Some(175519));
    assert!(super::html::chapterlog_src(html).unwrap().contains("chapterlog.js?v="));
    let text = read_fragment(html).unwrap();
    assert!(text.starts_with("承蒙大家关照"));
    assert!(text.contains("写这段真的……"));
    assert!(!text.contains("內容加載失敗"));
    assert!(text.contains("部分正文") && text.contains(URL));
}

#[aidoku_test]
fn chapterlog_restores_only_paragraph_slots() {
    let html = "<script src='/themes/js/chapterlog.js'></script><div id='acontent'><p>甲</p><p>丙</p><img src='https://example.org/i.jpg'><p>丁</p><p>乙</p></div>";
    // With a zero LCG state, Fisher-Yates maps the three tail slots to 2,3,1.
    let params = super::restore::ShuffleParams { fixed_length: 1, seed_multiplier: 1, seed_offset: 0, a: 1, c: 0, modulus: 2 };
    let text = super::html::extract_fragment(html, Some(2), Some(&params), URL).unwrap();
    assert_eq!(text, "甲\n\n乙\n\n![](<https://example.org/i.jpg>)\n\n丙\n\n丁");
}

#[aidoku_test]
fn marker_only_is_empty_but_intervening_dialogue_is_preserved() {
    let marker = super::html::FAILURE_MARKERS[0];
    assert!(read_fragment(&aidoku::alloc::format!("<div id='acontent'><p>{marker}</p></div>")).is_err());
    let html = aidoku::alloc::format!("<div id='acontent'><p>屏幕说{marker}</p><p>然后呢？</p></div>");
    assert!(read_fragment(&html).unwrap().contains(marker));
}

#[aidoku_test]
fn current_script_restores_chapter_175519_tail() {
    let params = super::restore::parse_params(include_str!("../fixtures/chapterlog-infix.txt")).unwrap();
    assert_eq!(params.fixed_length, 20);
    assert_eq!(&super::restore::restore_indices(28, 175519, &params)[20..], &[22,26,20,23,21,27,25,24]);
}
