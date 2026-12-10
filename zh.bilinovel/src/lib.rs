#![no_std]

mod home;
mod html;
mod markdown;
mod net;
mod notice;
mod restore;
#[cfg(test)]
mod fixture_tests;
mod tags;

use aidoku::{
	Chapter, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider, Listing,
	ListingProvider, Manga, MangaPageResult, Page, PageContent, Result, Source,
	alloc::{String, Vec, string::ToString, vec},
	imports::net::Request,
	imports::std::send_partial_result,
	prelude::*,
};

use html::{ChapterPage as _, MangaPage as _};
use net::Url;

pub const BASE_URL: &str = "https://www.bilinovel.com";
/// Chapters are split into paginated fragments; cap the page count so a
/// malformed chapter cannot fetch forever.
const MAX_CHAPTER_PAGES: i32 = 50;
struct Bilinovel;

impl Source for Bilinovel {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let url = Url::from_query_or_filters(query.as_deref(), page, filters)?;
		let document = url.request()?.html()?;
		document.manga_page_result()
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		if needs_details {
			let document = Url::manga(&manga.key).request()?.html()?;
			document.update_details(&mut manga)?;
			if needs_chapters {
				send_partial_result(&manga);
			}
		}

		if needs_chapters {
			let document = Url::catalog(&manga.key).request()?.html()?;
			manga.chapters = Some(document.chapters()?);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
        // Aidoku reads the chapter twice when switching to its text controller.
        // Keep one successful result for that handoff. Consume it so a later
        // deliberate reopen still refreshes a partial upstream response.
        let cached = {
            let mut slot = HANDOFF.lock();
            if slot.as_ref().is_some_and(|(m, c, _)| m == &manga.key && c == &chapter.key) {
                slot.take().map(|(_, _, text)| text)
            } else { None }
        };
        let text = match cached {
            Some(text) => text,
            None => {
                let text = load_chapter(&manga, &chapter)?;
                if text.trim().is_empty() { bail!("原站未返回可读正文"); }
                if text.len() <= 2 * 1024 * 1024 {
                    *HANDOFF.lock() = Some((manga.key, chapter.key, text.clone()));
                }
                text
            }
        };
        Ok(vec![Page { content: PageContent::text(text), ..Default::default() }])
	}
}

static HANDOFF: spin::Mutex<Option<(String, String, String)>> = spin::Mutex::new(None);

fn load_chapter(manga: &Manga, chapter: &Chapter) -> Result<String> {
		// The catalogue lists some chapters as placeholder keys
		// (`v{volume}-{index}`); the volume page has their real links.
		let chapter_key = match html::parse_placeholder_key(&chapter.key) {
			Some((volume, index)) => {
				let document = Url::volume(&manga.key, volume).request()?.html()?;
				html::volume_chapter(&document, index).ok_or_else(|| {
					error!("no chapter {index} on volume {volume} of {}", manga.key)
				})?
			}
			None => chapter.key.clone(),
		};

        let url = Url::chapter(&manga.key, &chapter_key).to_string();
        let mut fragments = Vec::new();
        let mut current = url.clone();
        let mut chapter_id = None;
        let mut params = None;
        for page in 1..=MAX_CHAPTER_PAGES {
            let response = Request::get(&current)?.send()?;
            if !(200..300).contains(&response.status_code()) {
                bail!("原站返回 HTTP {}。请打开章节原网页 {}", response.status_code(), url);
            }
            let html = response.get_string()?;
            if page == 1 {
                chapter_id = restore::parse_chapter_id(&html);
                params = html::chapterlog_src(&html).and_then(restore::shuffle_params);
            }
            let text = html::extract_fragment(&html, chapter_id, params.as_ref(), &url).map_err(|err| match err { aidoku::AidokuError::Message(m) => error!("{m}。请打开章节原网页 {url}"), other => other })?;
            fragments.push(text);
            let next = Url::chapter_page(&manga.key, &chapter_key, page + 1).to_string();
            let relative = next.strip_prefix(BASE_URL).unwrap_or(&next);
            let doc = aidoku::imports::html::Html::parse(html.as_bytes())?;
            let linked = doc.select("a[href]").into_iter().flatten().any(|a| a.attr("href").is_some_and(|s| s == relative || s == next || Some(s.as_str()) == relative.rsplit('/').next()));
            let more = html::fragment_position(&html).is_some_and(|(n, total)| n == page && n < total);
            if !linked && !more { break; }
            if page == MAX_CHAPTER_PAGES { bail!("章节过长，请打开原网页 {url}"); }
            current = next;
        }
        return Ok(fragments.join("\n\n"));
}

impl ListingProvider for Bilinovel {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let url = match listing.id.as_str() {
			"latest" => Url::wenku("lastupdate", page),
			"new" => Url::wenku("postdate", page),
			"popular" => Url::top("monthvisit", page),
			"completed" => Url::topfull("weekvote", page),
			_ => bail!("Unknown listing: {}", listing.id),
		};
		let document = url.request()?.html()?;
		document.manga_page_result()
	}
}

impl ImageRequestProvider for Bilinovel {
	fn get_image_request(
		&self,
		url: String,
		_context: Option<aidoku::PageContext>,
	) -> Result<Request> {
		Ok(Request::get(url)?)
	}
}

impl DeepLinkHandler for Bilinovel {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let path = url
			.split(['?', '#'])
			.next()
			.unwrap_or(&url)
			.rsplit("bilinovel.com")
			.next()
			.unwrap_or("")
			.trim_start_matches('/');

		let mut parts = path.splitn(3, '/');
		if parts.next() != Some("novel") {
			return Ok(None);
		}

		let Some(second) = parts.next() else {
			return Ok(None);
		};
		let manga_key = second.trim_end_matches(".html");
		if manga_key.is_empty() || !manga_key.chars().all(|c| c.is_ascii_digit()) {
			return Ok(None);
		}

		match parts.next() {
			// /novel/{id}.html, /novel/{id} or /novel/{id}/catalog
			None | Some("catalog") => Ok(Some(DeepLinkResult::Manga {
				key: manga_key.into(),
			})),
			// /novel/{id}/{chapter}_{n}.html or /novel/{id}/{chapter}.html
			Some(chapter_part) => {
				let key = chapter_part
					.trim_end_matches(".html")
					.split('_')
					.next()
					.unwrap_or("")
					.to_string();
				if key.is_empty() || !key.chars().all(|c| c.is_ascii_digit()) {
					return Ok(None);
				}
				Ok(Some(DeepLinkResult::Chapter {
					manga_key: manga_key.into(),
					key,
				}))
			}
		}
	}
}

register_source!(
	Bilinovel,
	ListingProvider,
	Home,
	ImageRequestProvider,
	DeepLinkHandler
);
