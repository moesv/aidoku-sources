//! Parsers for bilinovel pages, as extension traits on the Aidoku HTML
//! types, plus the shuffled chapter content extractor.

use crate::markdown::paragraph_to_markdown;
use crate::net::Url;
use aidoku::{
	Chapter, Manga, MangaPageResult, MangaStatus, Result,
	alloc::{String, Vec, collections::VecDeque, string::ToString},
	imports::html::{Document, Element, ElementList},
	prelude::*,
};
use regex::Regex;
use spin::Lazy;

// Compile the regexes once instead of per page to keep chapter loads
// fast on interpreted runtimes.
static FRAGMENT_POSITION_RE: Lazy<Regex> = Lazy::new(|| {
	#[expect(clippy::unwrap_used)]
	Regex::new(r#"<h1 id="atitle">[^<]*（(\d+)/(\d+)）</h1>"#).unwrap()
});
/// Text the server appends to the tail decoy paragraph. Never part of the
/// real chapter; strip it wherever it survives the restore.
pub const FAILURE_MARKERS: &[&str] = &[
	"（內容加載失敗！請刷新或更換瀏覽器）",
	"（内容加载失败！请刷新或更换浏览器）",
];

trait TrySelect {
	fn try_select<S: AsRef<str>>(&self, css_query: S) -> Result<ElementList>;
	fn try_select_first<S: AsRef<str>>(&self, css_query: S) -> Result<Element>;
}

impl TrySelect for Document {
	fn try_select<S: AsRef<str>>(&self, css_query: S) -> Result<ElementList> {
		self.select(&css_query)
			.ok_or_else(|| error!("No element found for selector: `{}`", css_query.as_ref()))
	}

	fn try_select_first<S: AsRef<str>>(&self, css_query: S) -> Result<Element> {
		self.select_first(&css_query)
			.ok_or_else(|| error!("No element found for selector: `{}`", css_query.as_ref()))
	}
}

pub trait MangaPage {
	fn update_details(&self, manga: &mut Manga) -> Result<()>;
	/// Parse a book list page (wenku filter, rankings and search results
	/// all use `li.book-li > a.book-layout` items).
	fn manga_page_result(&self) -> Result<MangaPageResult>;
}

impl MangaPage for Document {
	fn update_details(&self, manga: &mut Manga) -> Result<()> {
		// Removed/age-gated works render an error panel instead of book info.
		if let Some(err_el) = self.select_first(".aui-ver-form") {
			let msg = err_el.text().unwrap_or_default().trim().to_string();
			if !msg.is_empty() {
				manga.description = Some(msg);
				return Ok(());
			}
		}

		manga.title = self
			.try_select_first(".book-cell h1.book-title")?
			.text()
			.unwrap_or_default();
		manga.cover = self
			.select_first(".book-layout img")
			.and_then(|img| img.attr("src").or_else(|| img.attr("data-src")));
		manga.description = self
			.select_first("#bookSummary content")
			.and_then(|el| el.text())
			.map(|text| text.trim().to_string())
			.filter(|text| !text.is_empty());

		let authors: Vec<String> = self
			.select(".authorname a")
			.map(|els| els.filter_map(|a| a.text()).collect())
			.unwrap_or_default();
		manga.authors = (!authors.is_empty()).then_some(authors);
		let artists: Vec<String> = self
			.select(".illname a")
			.map(|els| els.filter_map(|a| a.text()).collect())
			.unwrap_or_default();
		manga.artists = (!artists.is_empty()).then_some(artists);

		let mut tags: Vec<String> = self
			.select(".tag-small-group .tag-small a")
			.map(|els| els.filter_map(|a| a.text()).collect())
			.unwrap_or_default();
		// The publisher (文库) is shown as a standalone orange tag.
		if let Some(publisher) = self
			.select_first(".tag-small.orange")
			.and_then(|el| el.text())
			&& !tags.iter().any(|tag| tag == &publisher)
		{
			tags.push(publisher);
		}
		manga.tags = (!tags.is_empty()).then_some(tags);

		// e.g. <meta property="og:novel:status" content="完结" />
		manga.status = self
			.select_first("meta[property=\"og:novel:status\"]")
			.and_then(|el| el.attr("content"))
			.map(|status| {
				if status.contains("完结") {
					MangaStatus::Completed
				} else if status.contains("连载") {
					MangaStatus::Ongoing
				} else {
					MangaStatus::Unknown
				}
			})
			.unwrap_or(MangaStatus::Unknown);

		manga.url = Some(Url::manga(&manga.key).to_string());
		Ok(())
	}

	fn manga_page_result(&self) -> Result<MangaPageResult> {
		let mut entries: Vec<Manga> = Vec::new();

		if let Some(items) = self.select("li.book-li a.book-layout") {
			for item in items {
				if let Some(manga) = parse_book_item(&item) {
					entries.push(manga);
				}
			}
		}

		let has_next_page = self
			.select_first("#pagelink")
			.and_then(|pagelink| {
				let current = pagelink.select_first("strong").and_then(|s| s.text());
				let last = pagelink.select_first(".last").and_then(|l| l.text());
				match (current, last) {
					(Some(current), Some(last)) => Some(current != last),
					_ => pagelink
						.select_first(".next")
						.and_then(|n| n.attr("href"))
						.map(|href| href != "#"),
				}
			})
			.unwrap_or(false);

		Ok(MangaPageResult {
			entries,
			has_next_page,
		})
	}
}

pub trait ChapterPage {
	/// Parse the catalog (`/novel/{id}/catalog`) into a newest-first chapter
	/// list, as Aidoku expects. Volumes map to `volume_number`; chapter
	/// numbers are sequential since titles like "Life.1" or "后记" do not
	/// reliably contain one.
	fn chapters(&self) -> Result<Vec<Chapter>>;
}

impl ChapterPage for Document {
	fn chapters(&self) -> Result<Vec<Chapter>> {
		let items = self.try_select(".volume-chapters li")?;

		// The book title prefixes every volume name; stripping it leaves a
		// short label ("1 旧校舍的恶魔") prefixed onto each chapter title.
		let book = self.select_first("h1").and_then(|el| el.text());

		let mut chapters: VecDeque<Chapter> = VecDeque::new();
		let mut volume_index = 0i32;
		let mut volume_id: Option<String> = None;
		let mut volume_label = String::new();
		let mut index_in_volume = 0usize;
		// Cover of the volume a chapter belongs to (from `li.volume-cover`).
		let mut volume_cover: Option<String> = None;

		for item in items {
			let class_name = item.class_name().unwrap_or_default();
			if class_name.contains("chapter-bar") {
				volume_index += 1;
				index_in_volume = 0;
				volume_cover = None;
				let bar = item.select_first("a");
				volume_id = bar
					.as_ref()
					.and_then(|a| a.attr("href"))
					.and_then(|href| extract_volume_id(&href));
				let name = bar.and_then(|a| a.text());
				volume_label = match name {
					Some(name) => {
						match book
							.as_deref()
							.and_then(|book| name.strip_prefix(book).map(str::trim))
						{
							Some(rest) if !rest.is_empty() => rest.to_string(),
							_ => name.trim().to_string(),
						}
					}
					None => String::new(),
				};
				continue;
			}
			if class_name.contains("volume-cover") {
				volume_cover = item
					.select_first("a img")
					.and_then(|img| img.attr("data-src").or_else(|| img.attr("src")))
					.filter(|src| !src.contains("book-cover-no"));
				continue;
			}
			if !class_name.contains("jsChapter") {
				continue;
			}

			let link = match item.select_first("a[href]") {
				Some(link) => link,
				None => continue,
			};
			let Some(href) = link.attr("href") else {
				continue;
			};
			let title = link
				.select_first(".chapter-index")
				.and_then(|el| el.text())
				.or_else(|| link.text());
			// The site marks locked chapters with a heart in the title
			let locked = title.as_deref().is_some_and(|title| title.contains('❤'));

			let (key, url) = if href.starts_with("/novel/") {
				let key = extract_id(&href);
				if key.is_empty() {
					continue;
				}
				(key, Some(format!("https://www.bilinovel.com{}", href)))
			} else {
				// The catalogue has placeholder `javascript:cid(N)` entries
				// for some chapters; the volume page lists their real links.
				// The key encodes volume id and the chapter's index within
				// the volume, resolved when the chapter is opened.
				match volume_id.as_deref() {
					Some(volume) => (format!("v{volume}-{index_in_volume}"), None),
					None => continue,
				}
			};
			index_in_volume += 1;

			let title = match title {
				Some(title) if !volume_label.is_empty() => {
					Some(format!("【{volume_label}】{title}"))
				}
				title => title,
			};

			// The catalogue is oldest-first; Aidoku expects newest first.
			chapters.push_front(Chapter {
				key,
				title,
				volume_number: (volume_index > 0).then_some(volume_index as f32),
				url,
				thumbnail: volume_cover.clone(),
				locked,
				..Default::default()
			});
		}

		// Chapter numbers run in catalogue (reading) order: the oldest
		// chapter is 1, so number from the end of the newest-first deque.
		let total = chapters.len();
		for (position, chapter) in chapters.iter_mut().enumerate() {
			chapter.chapter_number = Some((total - position) as f32);
		}
		Ok(chapters.into_iter().collect())
	}
}

/// The numeric id of a volume page href (`/novel/2/vol_418.html` → `418`).
fn extract_volume_id(href: &str) -> Option<String> {
	let name = href.rsplit('/').next()?;
	let name = name.strip_prefix("vol_")?.strip_suffix(".html")?;
	name.bytes()
		.all(|b| b.is_ascii_digit())
		.then(|| name.to_string())
}

/// A `v{volume}-{index}` placeholder key → (volume, index). `volume`
/// strictly slices the passed key.
pub fn parse_placeholder_key(key: &str) -> Option<(&str, usize)> {
	let (volume, index) = key.strip_prefix('v')?.split_once('-')?;
	Some((volume, index.parse().ok()?))
}

/// Parse visible body paragraphs from the original response only.
/// Pages requiring site JavaScript for ordering belong in the site's reader.
pub fn chapterlog_src(html: &str) -> Option<String> {
    let doc = aidoku::imports::html::Html::parse(html.as_bytes()).ok()?;
    doc.select_first("script[src*=chapterlog]")?.attr("src")
}

pub fn extract_fragment(html: &str, chapter_id: Option<i64>, params: Option<&crate::restore::ShuffleParams>, url: &str) -> Result<String> {
    let doc = aidoku::imports::html::Html::parse(html.as_bytes())?;
    let content = doc.select_first("#acontent").ok_or_else(|| error!("原站未返回可读正文"))?;
    let mut parts = Vec::new();
    let mut visible = Vec::new();
    let mut slots = Vec::new();
    for child in content.children() {
        if crate::markdown::invisible(&child) { continue; }
        if matches!(child.tag_name().as_deref(), Some("p" | "div" | "section" | "blockquote")) {
            let mut plain = String::new();
            // Simple prose is common on real chapters. SwiftSoup can supply
            // the complete text directly without materializing individual nodes.
            if child.children().next().is_none() {
                plain = child.text().unwrap_or_default();
            } else {
                crate::markdown::visible_text(&child, &mut plain);
            }
            // When links or emphasis wrap a notice, their Markdown syntax must
            // not interrupt detection. Keep rich formatting on normal pages.
            if child.tag_name().as_deref() == Some("p") && !plain.trim().is_empty() { slots.push(parts.len()); }
            let markdown = if child.children().next().is_none() {
                use aidoku::helpers::string::PlainText;
                plain.escape_markdown().to_string()
            } else { paragraph_to_markdown(&child) };
            visible.push(plain);
            parts.push(markdown);
        } else if child.tag_name().as_deref() == Some("img") {
            if let Some(url) = child.attr("data-src").or_else(|| child.attr("src"))
                && url.starts_with("https://") && !url.contains(['<','>','\n']) {
                let image = format!("![](<{url}>)");
                visible.push(image.clone());
                parts.push(image);
            }
        }
    }
    // The response can stop mid-paragraph. Only consume a marker at the
    // end of the last visible block, before replaying the permutation.
    let mut truncated = false;
    if let Some(i) = visible.iter().rposition(|s| !s.trim().is_empty()) {
        for marker in FAILURE_MARKERS {
            if let Some(prefix) = visible[i].trim_end().strip_suffix(marker) {
                let clean = prefix.trim_end().to_string();
                parts[i] = parts[i].trim_end().strip_suffix(marker).unwrap_or(&clean).trim_end().to_string();
                visible[i] = clean;
                truncated = true;
                break;
            }
        }
    }
    // Only direct paragraphs move. Images and other blocks keep their positions.
    if let (Some(id), Some(params)) = (chapter_id, params) {
        let original: Vec<_> = slots.iter().map(|&i| (core::mem::take(&mut parts[i]), core::mem::take(&mut visible[i]))).collect();
        for ((text, plain), dest) in original.into_iter().zip(crate::restore::restore_indices(slots.len(), id, params)) {
            parts[slots[dest]] = text;
            visible[slots[dest]] = plain;
        }
    }
    let mut text = parts.join("\n\n");
    let mut plain = visible.join("\n\n");
    let notice = crate::notice::strip(&mut plain);
    if notice { text = plain; }
    if text.trim().is_empty() {
        bail!("{}", if notice { "原站只返回了浏览器兼容提示" } else { "原站未返回可读正文" });
    }
    if truncated {
        text = format!("{}\n\n原站仅返回了部分正文。[打开章节原网页]({url})", text.trim());
    }
    Ok(text.trim().to_string())
}

/// The id of the chapter at `index` on a volume page. A volume page lists
/// its chapters in a `.module-content` block (unlike the catalogue's
/// `.volume-chapters`), so select `li.jsChapter` directly.
pub fn volume_chapter(document: &Document, index: usize) -> Option<String> {
	let href = document
		.select("li.jsChapter a[href]")?
		.get(index)?
		.attr("href")?;
	if !href.starts_with("/novel/") {
		return None;
	}
	let key = extract_id(&href);
	(!key.is_empty()).then_some(key)
}

/// Parse the `（page/total）` suffix of a fragment title, e.g.
/// `Life.1 不当人类。（3/7）`. Every fragment from the second page on
/// carries it, which lets a single probe learn the total page count;
/// fragments beyond the last render an out-of-range marker like `（8/7）`.
pub fn fragment_position(page_html: &str) -> Option<(i32, i32)> {
	let caps = FRAGMENT_POSITION_RE.captures(page_html)?;
	let page = caps.get(1)?.as_str().parse().ok()?;
	let total = caps.get(2)?.as_str().parse().ok()?;
	Some((page, total))
}

/// Extract the novel id from a `/novel/{id}...` href, dropping any `.html`
/// suffix and intra-chapter `_page` fragment. Shared with the home page
/// module.
pub(crate) fn extract_id(href: &str) -> String {
	href.rsplit('/')
		.next()
		.unwrap_or("")
		.trim_end_matches(".html")
		.split('_')
		.next()
		.unwrap_or("")
		.to_string()
}

/// Parse one `li.book-li > a.book-layout` item into a series entry. Shared
/// with the home page module.
pub(crate) fn parse_book_item(item: &Element) -> Option<Manga> {
	let href = item.attr("href")?;
	if !href.starts_with("/novel/") {
		return None;
	}
	let key = extract_id(&href);
	let cover = item
		.select_first(".book-cover img")
		.and_then(|img| img.attr("data-src").or_else(|| img.attr("src")));
	let title = item
		.select_first(".book-title")
		.and_then(|el| el.text())
		.unwrap_or_default();

	if key.is_empty() || title.is_empty() {
		return None;
	}
	Some(Manga {
		key,
		cover,
		title,
		..Default::default()
	})
}
