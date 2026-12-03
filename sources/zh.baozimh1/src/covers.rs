use aidoku::{
	alloc::{String, string::ToString as _},
	prelude::*,
};

pub fn url(raw: &str) -> String {
	let raw = raw.trim();
	// Do not apply manga-link domain aliases to independent image CDN hosts.
	let url = if raw.starts_with("https://") || raw.starts_with("http://") {
		raw.to_string()
	} else if raw.starts_with("//") {
		format!("https:{}", raw)
	} else if raw.starts_with('/') {
		format!("{}{}", crate::BASE_URL, raw)
	} else {
		format!("{}/{}", crate::BASE_URL, raw)
	};

	if is_cover(&url) {
		let path = url.split(['?', '#']).next().unwrap_or(&url);
		let path = path
			.trim_start_matches("https://static-tw.baozimh.com")
			.trim_start_matches("https://static.baozimh.com");
		// The original object is a WebP response mislabeled as JPEG. Use the
		// site's own thumbnail endpoint, which returns a standard JPEG image.
		format!("https://static-tw.baozimh.com{}?w=285&h=375&q=100", path)
	} else {
		url
	}
}

pub fn is_cover(url: &str) -> bool {
	url.starts_with("https://static-tw.baozimh.com/cover/")
		|| url.starts_with("https://static.baozimh.com/cover/")
}

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn covers_use_the_site_jpeg_thumbnail_for_fast_and_reliable_decoding() {
		let original = "https://static-tw.baozimh.com/cover/example.jpg?w=285&h=375&q=100";
		assert_eq!(
			url("//static-tw.baozimh.com/cover/example.jpg?w=285&h=375&q=100"),
			original
		);
		assert_eq!(url(original), original);
		assert_eq!(url(&url(original)), original);
		assert_eq!(
			url("https://static-tw.baozimh.com/cover/example.jpg"),
			original
		);
		assert_eq!(
			url("https://static.baozimh.com/cover/example.jpg"),
			original
		);
		assert_eq!(
			url("/cover/second.jpg"),
			"https://www.twmanga.com/cover/second.jpg"
		);
	}

	#[aidoku_test]
	fn unrelated_images_and_reader_urls_keep_their_parameters() {
		for original in [
			"https://cdn.example/cover/example.jpg?token=123",
			"https://s1.baozimh.com/scomic/example/0.jpg?token=123",
			"https://static-tw.baozimh.com/scomic/example/0.jpg?w=800",
		] {
			assert!(!is_cover(original));
			assert_eq!(url(original), original);
		}
	}
}
