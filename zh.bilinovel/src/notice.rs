//! Strip only the complete, visible compatibility notice from rendered chapter text.
use aidoku::alloc::String;
use regex::Regex;
use spin::Lazy;

// Ignore punctuation, Markdown escapes and spacing between the site's phrases.
// A bare browser name, apology or thank-you can all occur in ordinary dialogue.
static NOTICE: Lazy<Regex> = Lazy::new(|| {
    let gap = r"[\s\p{P}\p{S}]*";
    let pattern = aidoku::alloc::format!(
        r"(?i)(?:[（(]\s*0\s*0\s*[）)]{g})?抱歉{g}您(?:的)?(?:浏览器|瀏覽器)似乎(?:无法|無法)完美使用本(?:网站|網站){g}(?:为了|為了)使用完整的(?:阅读|閱讀)功能{g}(?:(?:请|請)使用{g})?chrome{g}(?:浏览器|瀏覽器){g}(?:或者|或){g}safari{g}(?:浏览器|瀏覽器)(?:{g}原生(?:浏览器|瀏覽器))?(?:{g}(?:访问|訪問){g}(?:www{g})?bilinovel{g}net)?(?:{g}(?:谢谢|謝謝))?[！!～~。〕】]*",
        g = gap
    );
    Regex::new(&pattern).expect("static compatibility notice pattern")
});

pub fn strip(text: &mut String) -> bool {
    if !text.contains("抱歉") { return false; }
    if !NOTICE.is_match(text) { return false; }
    *text = NOTICE.replace_all(text, "").into_owned();
    true
}
