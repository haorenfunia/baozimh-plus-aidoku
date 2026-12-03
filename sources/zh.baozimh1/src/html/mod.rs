use crate::{BASE_URL, covers, net::Url, text};
use aidoku::{
	Manga, MangaPageResult, MangaStatus, Page, Result, Viewer,
	alloc::{String, Vec, string::ToString as _, vec},
	error,
	imports::html::{Document, Element, ElementList},
	prelude::*,
};
use regex::Regex;

fn extract_chapter_number(title: &str) -> Option<f32> {
	// This handles cases like "第183话 180" where 180 is the actual chapter
	let re1 =
		Regex::new(r"(?:第\s*\d+(?:\.\d+)?\s*(?:话|話|章|回|卷|册|冊)\s*)(\d+(?:\.\d+)?)").ok()?;
	if let Some(captures) = re1.captures(title)
		&& let Some(num_match) = captures.get(1)
		&& let Ok(num) = num_match.as_str().parse::<f32>()
	{
		return Some(num);
	}

	// Second try: match "第X话" pattern where X is the chapter number
	let re2 = Regex::new(r"(?:第\s*)(\d+(?:\.\d+)?)\s*(?:话|話|章|回|卷|册|冊)").ok()?;
	if let Some(captures) = re2.captures(title)
		&& let Some(num_match) = captures.get(1)
		&& let Ok(num) = num_match.as_str().parse::<f32>()
	{
		return Some(num);
	}

	// Third try: match pure number at the beginning
	let re3 = Regex::new(r"^(\d+(?:\.\d+)?)").ok()?;
	if let Some(captures) = re3.captures(title)
		&& let Some(num_match) = captures.get(1)
		&& let Ok(num) = num_match.as_str().parse::<f32>()
	{
		return Some(num);
	}

	None
}

pub trait MangaPage {
	fn update_details(&self, manga: &mut Manga) -> Result<()>;
	fn manga_page_result(&self) -> Result<MangaPageResult>;
}

impl MangaPage for Document {
	fn update_details(&self, manga: &mut Manga) -> Result<()> {
		let meta_content = |key: &str| {
			["property", "name"].iter().find_map(|attr| {
				self.select_first(&format!("meta[{attr}='{key}']"))
					.and_then(|meta| meta.attr("content"))
					.map(|value| value.trim().to_string())
					.filter(|value| !value.is_empty())
			})
		};

		// Extract cover from meta tag or resize URL
		manga.cover = meta_content("og:image").or_else(|| {
			self.select_first("amp-img.comic-cover")
				.and_then(|img| img.attr("src"))
				.or_else(|| {
					self.select_first(".comics-detail amp-img")
						.and_then(|img| img.attr("src"))
				})
				.or_else(|| {
					self.select_first(".comics-detail img")
						.and_then(|img| img.attr("src"))
				})
				.map(|value| value.trim().to_string())
				.filter(|value| !value.is_empty())
		});

		if let Some(cover) = &mut manga.cover {
			*cover = covers::url(cover);
		}

		manga.title = meta_content("og:novel:book_name")
			.or_else(|| {
				self.select_first("h1.comics-detail__title")
					.and_then(|h1| h1.text())
					.map(|value| value.trim().to_string())
					.filter(|value| !value.is_empty())
			})
			.unwrap_or_default();

		let author = meta_content("og:novel:author")
			.or_else(|| {
				self.select_first(".comics-detail__author")
					.and_then(|el| el.text())
					.map(|value| value.trim().to_string())
					.filter(|value| !value.is_empty())
			})
			.unwrap_or_default();

		// Deduplicate and join artists
		let mut artists: Vec<String> = author
			.split(',')
			.map(|s| s.trim().to_string())
			.filter(|s| !s.is_empty())
			.collect();
		artists.dedup();
		let artist_str = artists.join(", ");

		manga.authors = Some(vec![artist_str]);

		// Extract description
		manga.description = meta_content("og:description")
			.or_else(|| {
				self.select_first("p.comics-detail__desc")
					.and_then(|el| el.text())
					.map(|value| value.trim().to_string())
					.filter(|value| !value.is_empty())
			})
			.map(|desc| {
				// Remove prefix if exists
				if let Some(pos) = desc.find("》全集，") {
					desc[pos + "》全集，".len()..].trim().to_string()
				} else if let Some(pos) = desc.find("》全集,") {
					desc[pos + "》全集,".len()..].trim().to_string()
				} else {
					desc
				}
			});

		// Extract categories/tags
		let tags = self
			.select("span.tag")
			.into_iter()
			.flatten()
			.skip(1) // Skip first tag (usually status)
			.filter_map(|tag| tag.text())
			.map(|t| t.trim().to_string())
			.filter(|t| !t.is_empty())
			.collect::<Vec<String>>();
		manga.tags = Some(tags);

		let tags = manga.tags.as_deref().unwrap_or(&[]);
		manga.viewer = if tags
			.iter()
			.any(|tag| tag.contains("國漫") || tag.contains("韓國"))
		{
			Viewer::Webtoon
		} else if tags.iter().any(|tag| tag.contains("日本")) {
			Viewer::RightToLeft
		} else {
			Viewer::LeftToRight
		};

		// Extract status
		let status_str = meta_content("og:novel:status")
			.or_else(|| {
				self.select_first("span.tag")
					.and_then(|tag| tag.text())
					.map(|value| value.trim().to_string())
					.filter(|value| !value.is_empty())
			})
			.unwrap_or_default();
		manga.status = match status_str.as_str() {
			"連載中" | "连载中" => MangaStatus::Ongoing,
			"已完結" | "已完结" => MangaStatus::Completed,
			_ => MangaStatus::Unknown,
		};

		manga.url = Some(Url::manga(manga.key.clone()).to_string());
		Ok(())
	}

	fn manga_page_result(&self) -> Result<MangaPageResult> {
		let mut entries: Vec<Manga> = Vec::new();

		for item in self.try_select("div.comics-card")? {
			let url = item
				.select_first("a.comics-card__poster")
				.and_then(|a| a.attr("href"))
				.unwrap_or_default();

			let Some(key) = url
				.split('/')
				.rfind(|s| !s.is_empty())
				.map(|s| s.to_string())
			else {
				continue;
			};

			let cover = item
				.select_first("amp-img[noloading]")
				.and_then(|img| img.attr("src"))
				.map(|src| covers::url(&src));

			let title = item
				.select_first("h3")
				.and_then(|h3| h3.text())
				.unwrap_or_default();

			let artist = item
				.select_first("small")
				.and_then(|small| small.text())
				.map(|text| {
					let mut artists: Vec<String> = text
						.split(',')
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					artists.dedup();
					artists.join(", ")
				})
				.unwrap_or_default();

			let tags = item
				.select("span")
				.map(|spans| {
					spans
						.filter_map(|span| span.text())
						.filter(|t| !t.is_empty())
						.collect::<Vec<String>>()
				})
				.unwrap_or_default();

			let mut manga = Manga {
				key,
				cover,
				title,
				authors: Some(vec![artist]),
				url: Some(format!("{}{}", BASE_URL, url)),
				tags: Some(tags),
				..Default::default()
			};
			text::manga(&mut manga);
			entries.push(manga);
		}

		Ok(MangaPageResult {
			entries,
			has_next_page: false,
		})
	}
}

pub trait ChapterPage {
	fn chapters(&self, manga_id: &str) -> Result<Vec<aidoku::Chapter>>;
}

fn app_chapter_parts(onclick: &str) -> Option<(String, String, String)> {
	let re =
		Regex::new(r"send_app_msg\('call_page',\s*\['chapter',\s*'([^']+)',\s*(\d+),\s*(\d+)\]\)")
			.ok()?;
	let captures = re.captures(onclick)?;
	Some((
		captures.get(1)?.as_str().to_string(),
		captures.get(2)?.as_str().to_string(),
		captures.get(3)?.as_str().to_string(),
	))
}

fn chapter_key(href: &str) -> String {
	let section = href
		.split("section_slot=")
		.nth(1)
		.and_then(|v| v.split('&').next())
		.filter(|v| !v.is_empty());
	let chapter = href
		.split("chapter_slot=")
		.nth(1)
		.and_then(|v| v.split('&').next())
		.filter(|v| !v.is_empty());
	match (section, chapter) {
		(Some(section), Some(chapter)) => format!("{}_{}", section, chapter),
		_ => href
			.split('?')
			.next()
			.unwrap_or(href)
			.rsplit('/')
			.next()
			.unwrap_or("")
			.trim_end_matches(".html")
			.to_string(),
	}
}

fn comic_id_from_href(href: &str) -> Option<String> {
	href.split("comic_id=")
		.nth(1)
		.and_then(|v| v.split('&').next())
		.filter(|v| !v.is_empty())
		.map(|v| v.to_string())
}

impl ChapterPage for Document {
	fn chapters(&self, manga_id: &str) -> Result<Vec<aidoku::Chapter>> {
		let full_list_title = self.select(".section-title").and_then(|items| {
			items
				.filter_map(|el| el.text().map(|t| (el, t)))
				.find(|(_, t)| t.contains("章节目录") || t.contains("章節目錄"))
				.map(|(el, _)| el)
		});

		let raw_items: Vec<Element> = if let Some(ref title_el) = full_list_title {
			title_el
				.parent()
				.and_then(|parent| {
					parent.select(
						"div.pure-g[id] a.comics-chapters__item, div.pure-g[id] div.comics-chapters",
					)
				})
				.into_iter()
				.flatten()
				.collect()
		} else {
			self.select("a.comics-chapters__item, div.comics-chapters")
				.into_iter()
				.flatten()
				.collect()
		};

		let mut chapters: Vec<aidoku::Chapter> = Vec::new();
		let mut index = 0.0;

		for item in &raw_items {
			index += 1.0;
			let url = item.attr("href").unwrap_or_default();
			let onclick = item
				.attr("onclick")
				.or_else(|| {
					item.select_first("[onclick]")
						.and_then(|el| el.attr("onclick"))
				})
				.unwrap_or_default();
			let (key, chapter_url) = if !url.is_empty() {
				let key = chapter_key(&url);
				let comic_id = comic_id_from_href(&url).unwrap_or_else(|| manga_id.to_string());
				let chapter_url = if key.is_empty() {
					String::new()
				} else {
					Url::chapter(comic_id, key.clone()).to_string()
				};
				(key, chapter_url)
			} else if let Some((slug, section, chapter)) = app_chapter_parts(&onclick) {
				let key = format!("{}_{}", section, chapter);
				let chapter_url = Url::chapter(slug, key.clone()).to_string();
				(key, chapter_url)
			} else {
				(String::new(), String::new())
			};

			let title = text::simplified(&item.text().unwrap_or_default());

			let chapter_or_volume = extract_chapter_number(&title).unwrap_or(index);
			let (ch, vo) = if title.trim().ends_with('卷') {
				(-1.0, chapter_or_volume)
			} else {
				(chapter_or_volume, -1.0)
			};

			let scanlator = if vo > -1.0 {
				"单行本".to_string()
			} else {
				"默认".to_string()
			};

			if key.is_empty() {
				continue;
			}

			chapters.push(aidoku::Chapter {
				key,
				title: Some(title),
				volume_number: (vo >= 0.0).then_some(vo),
				chapter_number: (ch >= 0.0).then_some(ch),
				url: (!chapter_url.is_empty()).then_some(chapter_url),
				scanlators: Some(vec![scanlator]),
				..Default::default()
			});
		}

		if full_list_title.is_some() {
			chapters.reverse();
		}

		if chapters.is_empty() {
			bail!("No chapters found");
		}

		Ok(chapters)
	}
}

pub trait PageList {
	fn pages(&self) -> Result<Vec<Page>>;
}

impl PageList for Document {
	fn pages(&self) -> Result<Vec<Page>> {
		let items = self.try_select(
			".comic-contain img, .comic-article img, .chapter-img img, .comic-page img, img.comic-contain__item",
		)?;

		let pages = items
			.filter_map(|item| {
				let url = item
					.attr("data-src")
					.or_else(|| item.attr("src"))
					.unwrap_or_default();
				if url.is_empty() {
					None
				} else if !url.contains("/scomic/") && !url.contains("comic") {
					None
				} else {
					Some(Page {
						content: aidoku::PageContent::url(url),
						..Default::default()
					})
				}
			})
			.collect();

		Ok(pages)
	}
}

trait TrySelect {
	fn try_select<S: AsRef<str>>(&self, css_query: S) -> Result<ElementList>;
}

impl TrySelect for Document {
	fn try_select<S: AsRef<str>>(&self, css_query: S) -> Result<ElementList> {
		self.select(&css_query)
			.ok_or_else(|| error!("No element found for selector: `{}`", css_query.as_ref()))
	}
}

impl TrySelect for Element {
	fn try_select<S: AsRef<str>>(&self, css_query: S) -> Result<ElementList> {
		self.select(&css_query)
			.ok_or_else(|| error!("No element found for selector: `{}`", css_query.as_ref()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku::imports::html::Html;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn latest_chapter_keeps_its_key_after_an_update() {
		let before = Html::parse(
			r#"<a class="comics-chapters__item" href="/comic/chapter/example/0_136.html">136</a>"#,
		)
		.unwrap()
		.chapters("example")
		.unwrap();
		let after = Html::parse(
			r#"<a class="comics-chapters__item" href="/comic/chapter/example/0_137.html">137</a>
			<a class="comics-chapters__item" href="/comic/chapter/example/0_136.html">136</a>"#,
		)
		.unwrap()
		.chapters("example")
		.unwrap();

		assert_eq!(before[0].key, "0_136");
		assert_eq!(after[0].key, "0_137");
		assert_eq!(before[0].key, after[1].key);
	}

	#[aidoku_test]
	fn full_directory_uses_stable_keys_after_reversing() {
		let chapters = Html::parse(
			r#"<section><h2 class="section-title">章节目录</h2>
			<div class="pure-g" id="chapters">
			<a class="comics-chapters__item" href="?comic_id=example&section_slot=0&chapter_slot=136">136</a>
			<a class="comics-chapters__item" href="?comic_id=example&section_slot=0&chapter_slot=137">137</a>
			</div></section>"#,
		)
		.unwrap()
		.chapters("example")
		.unwrap();

		assert_eq!(chapters[0].key, "0_137");
		assert_eq!(chapters[1].key, "0_136");
	}

	#[aidoku_test]
	fn app_chapter_keys_are_stable() {
		let chapters = Html::parse(
			r#"<div class="comics-chapters" onclick="send_app_msg('call_page', ['chapter', 'example', 1, 137])">137</div>"#,
		)
		.unwrap()
		.chapters("example")
		.unwrap();

		assert_eq!(chapters[0].key, "1_137");
	}

	#[aidoku_test]
	fn chapter_titles_convert_without_changing_keys_urls_or_numbers() {
		let chapters = Html::parse(
			r#"<a class="comics-chapters__item" href="/comic/chapter/example/0_136.html">第136話 星劍與乾坤</a>"#,
		)
		.unwrap()
		.chapters("example")
		.unwrap();
		assert_eq!(chapters[0].key, "0_136");
		assert_eq!(chapters[0].title.as_deref(), Some("第136话 星剑与乾坤"));
		assert_eq!(chapters[0].chapter_number, Some(136.0));
		assert_eq!(
			chapters[0].url.as_deref(),
			Some("https://www.twmanga.com/comic/chapter/example/0_136.html")
		);
	}

	#[aidoku_test]
	fn search_results_convert_text_and_use_original_covers() {
		let results = Html::parse(include_str!("../../tests/fixtures/homepage.html"))
			.unwrap()
			.manga_page_result()
			.unwrap();
		let manga = &results.entries[0];
		assert_eq!(manga.key, "example");
		assert_eq!(manga.title, "测试 & 漫画");
		assert_eq!(
			manga.cover.as_deref(),
			Some("https://static-tw.baozimh.com/cover/example.jpg?w=285&h=375&q=100")
		);
	}

	#[aidoku_test]
	fn update_details_supports_og_property_meta_and_html_fallbacks() {
		let doc = Html::parse(
			r#"<div>
				<meta property="og:image" content="https://static-tw.baozimh.com/cover/test.jpg">
				<meta property="og:novel:book_name" content="測試漫畫">
				<meta property="og:novel:author" content="作者A, 作者B">
				<meta property="og:description" content="《測試漫畫》285話,《測試漫畫》全集,這是簡介內容">
				<meta property="og:novel:status" content="連載中">
				<span class="tag">連載中</span>
				<span class="tag">國漫</span>
				<span class="tag">奇幻</span>
			</div>"#,
		)
		.unwrap();
		let mut manga = Manga {
			key: "test_key".into(),
			..Default::default()
		};
		doc.update_details(&mut manga).unwrap();
		assert_eq!(manga.title, "測試漫畫");
		assert_eq!(
			manga.cover.as_deref(),
			Some("https://static-tw.baozimh.com/cover/test.jpg?w=285&h=375&q=100")
		);
		assert_eq!(manga.authors, Some(vec!["作者A, 作者B".into()]));
		assert_eq!(manga.description.as_deref(), Some("這是簡介內容"));
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.viewer, Viewer::Webtoon);

		let fallback_doc = Html::parse(
			r#"<div class="comics-detail">
				<amp-img src="https://static-tw.baozimh.com/cover/fallback.jpg?w=285&amp;h=375&amp;q=100"></amp-img>
				<h1 class="comics-detail__title"> 後備標題 </h1>
				<div class="comics-detail__author"> 後備作者 </div>
				<span class="tag">已完結</span>
				<span class="tag">日本</span>
				<p class="comics-detail__desc"> 後備簡介 </p>
			</div>"#,
		)
		.unwrap();
		let mut fallback_manga = Manga {
			key: "fallback_key".into(),
			..Default::default()
		};
		fallback_doc.update_details(&mut fallback_manga).unwrap();
		assert_eq!(fallback_manga.title, "後備標題");
		assert_eq!(
			fallback_manga.cover.as_deref(),
			Some("https://static-tw.baozimh.com/cover/fallback.jpg?w=285&h=375&q=100")
		);
		assert_eq!(fallback_manga.authors, Some(vec!["後備作者".into()]));
		assert_eq!(fallback_manga.description.as_deref(), Some("後備簡介"));
		assert_eq!(fallback_manga.status, MangaStatus::Completed);
		assert_eq!(fallback_manga.viewer, Viewer::RightToLeft);
	}

	#[aidoku_test]
	fn update_details_supports_legacy_name_meta_tags() {
		let doc = Html::parse(
			r#"<div>
				<meta name="og:image" content="https://static-tw.baozimh.com/cover/legacy.jpg">
				<meta name="og:novel:book_name" content="舊格式漫畫">
				<meta name="og:novel:author" content="舊作者">
				<meta name="og:description" content="舊格式簡介">
				<meta name="og:novel:status" content="已完結">
			</div>"#,
		)
		.unwrap();
		let mut manga = Manga {
			key: "legacy_key".into(),
			..Default::default()
		};
		doc.update_details(&mut manga).unwrap();
		assert_eq!(manga.title, "舊格式漫畫");
		assert_eq!(
			manga.cover.as_deref(),
			Some("https://static-tw.baozimh.com/cover/legacy.jpg?w=285&h=375&q=100")
		);
		assert_eq!(manga.authors, Some(vec!["舊作者".into()]));
		assert_eq!(manga.description.as_deref(), Some("舊格式簡介"));
		assert_eq!(manga.status, MangaStatus::Completed);
	}

	#[aidoku_test]
	fn update_details_keeps_title_and_cover_when_tags_are_missing() {
		let doc = Html::parse(
			r#"<div class="comics-detail">
				<meta property="og:image" content="https://static-tw.baozimh.com/cover/notags.jpg">
				<meta property="og:novel:book_name" content="無標籤漫畫">
				<h1 class="comics-detail__title">無標籤漫畫</h1>
			</div>"#,
		)
		.unwrap();
		let mut manga = Manga {
			key: "no_tags".into(),
			..Default::default()
		};
		doc.update_details(&mut manga).unwrap();
		assert_eq!(manga.title, "無標籤漫畫");
		assert_eq!(
			manga.cover.as_deref(),
			Some("https://static-tw.baozimh.com/cover/notags.jpg?w=285&h=375&q=100")
		);
		assert_eq!(manga.tags, Some(vec![]));
		assert_eq!(manga.status, MangaStatus::Unknown);
	}
}
