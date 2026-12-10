use super::html::read_fragment;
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
