use std::io::{Read, Seek};
use std::path::Path;

use epub::doc::EpubDoc;

/// Minimum number of plain-text characters a metadata description must have
/// before we consider it sufficient and skip reading book chapters.
pub const MIN_DESCRIPTION_CHARS: usize = 80;

/// Target number of words to collect for a fallback text excerpt.
pub const TARGET_EXCERPT_WORDS: usize = 500;

/// Hard upper bound on excerpt character length.
pub const MAX_EXCERPT_CHARS: usize = 3200;

/// Minimum plain-text characters for a spine item to count as substantive body text.
const MIN_CHAPTER_CHARS: usize = 200;

/// Safety cap on how many spine items to inspect when looking for opening text.
const MAX_SPINE_ITEMS_TO_INSPECT: usize = 30;

/// Filename / idref substrings strongly indicative of front-matter rather than book body.
const FRONT_MATTER_NAME_PATTERNS: &[&str] = &[
	"cover",
	"titlepage",
	"title-page",
	"title_page",
	"halftitle",
	"half-title",
	"half_title",
	"copyright",
	"colophon",
	"imprint",
	"imprimatur",
	"toc",
	"contents",
	"nav",
	"dedication",
	"epigraph",
	"acknowledg",
	"frontmatter",
	"front-matter",
	"front_matter",
	"alsoby",
	"also-by",
	"also_by",
	"praise",
	"blurbs",
	"about-the-author",
	"about_the_author",
	"aboutauthor",
	"credits",
	"legal",
	"license",
	"uncopyright",
	"list-of-",
	"list_of_",
	"newsletter",
	"teaser",
];

/// Boilerplate text markers common on copyright / colophon / license pages.
const BOILERPLATE_TEXT_MARKERS: &[&str] = &[
	"all rights reserved",
	"library of congress",
	"project gutenberg license",
	"standard ebooks",
	"this ebook is for the use of",
	"no part of this publication may be reproduced",
	"first published in",
	"isbn ",
	"isbn:",
	"copyright ©",
	"copyright (c)",
	"table of contents",
];

/// Returns true if the given raw (possibly HTML) description is missing or too short
/// to be useful for semantic embedding / tagging.
pub fn needs_fallback_excerpt(description: Option<&str>) -> bool {
	match description {
		None => true,
		Some(raw) => strip_html_to_text(raw).chars().count() < MIN_DESCRIPTION_CHARS,
	}
}

/// Extract a clean plain-text opening excerpt (~500 words) from the first substantive
/// body chapter(s) of an EPUB, skipping covers, title pages, TOCs, and copyright notices.
pub fn extract_fallback_excerpt<R: Read + Seek>(doc: &mut EpubDoc<R>) -> Option<String> {
	let spine_items: Vec<(String, bool)> = doc
		.spine
		.iter()
		.take(MAX_SPINE_ITEMS_TO_INSPECT)
		.map(|item| (item.idref.clone(), item.linear))
		.collect();

	let mut collected_words: Vec<String> = Vec::with_capacity(TARGET_EXCERPT_WORDS + 32);
	let mut collected_chars: usize = 0;
	let mut best_fallback: Option<String> = None;

	for (idref, linear) in spine_items {
		if !linear {
			continue;
		}

		let (path, mime, properties) = match doc.resources.get(&idref) {
			Some(res) => (res.path.clone(), res.mime.clone(), res.properties.clone()),
			None => continue,
		};

		if !is_html_mime(&mime) {
			continue;
		}

		if properties
			.as_deref()
			.is_some_and(|p| p.split_whitespace().any(|tok| tok.eq_ignore_ascii_case("nav")))
		{
			continue;
		}

		let name_looks_front_matter = is_front_matter_name(&idref, &path);

		let raw_html = match doc.get_resource_str(&idref) {
			Some((content, _)) => content,
			None => continue,
		};

		let text = strip_html_to_text(&raw_html);
		if text.is_empty() {
			continue;
		}

		// Track longest non-empty item as a last-resort fallback if every spine item
		// gets rejected by front-matter heuristics.
		if best_fallback.as_ref().is_none_or(|b| text.len() > b.len()) {
			best_fallback = Some(text.clone());
		}

		if name_looks_front_matter {
			continue;
		}

		if text.chars().count() < MIN_CHAPTER_CHARS {
			continue;
		}

		if looks_like_boilerplate(&text) {
			continue;
		}

		for word in text.split_whitespace() {
			if collected_words.len() >= TARGET_EXCERPT_WORDS
				|| collected_chars + word.len() + 1 > MAX_EXCERPT_CHARS
			{
				break;
			}
			collected_chars += word.len() + usize::from(!collected_words.is_empty());
			collected_words.push(word.to_string());
		}

		if collected_words.len() >= TARGET_EXCERPT_WORDS || collected_chars >= MAX_EXCERPT_CHARS {
			break;
		}
	}

	if !collected_words.is_empty() {
		return Some(finalize_excerpt(&collected_words.join(" ")));
	}

	best_fallback.map(|text| {
		let truncated: String = text
			.split_whitespace()
			.take(TARGET_EXCERPT_WORDS)
			.collect::<Vec<_>>()
			.join(" ");
		finalize_excerpt(&truncated)
	})
}

fn is_html_mime(mime: &str) -> bool {
	let lower = mime.to_ascii_lowercase();
	lower.contains("html") || lower.contains("xml") && !lower.contains("svg") && !lower.contains("ncx")
}

fn is_front_matter_name(idref: &str, path: &Path) -> bool {
	let id_lower = idref.to_ascii_lowercase();
	let stem_lower = path
		.file_stem()
		.and_then(|s| s.to_str())
		.unwrap_or("")
		.to_ascii_lowercase();

	FRONT_MATTER_NAME_PATTERNS
		.iter()
		.any(|pat| id_lower.contains(pat) || stem_lower.contains(pat))
}

fn looks_like_boilerplate(text: &str) -> bool {
	// Long chapters (> 4,000 chars) are almost never pure copyright/colophon pages,
	// even if they mention a publisher or Standard Ebooks header at the top.
	if text.len() > 4000 {
		return false;
	}

	let prefix: String = text.chars().take(1200).collect::<String>().to_ascii_lowercase();
	let marker_hits = BOILERPLATE_TEXT_MARKERS
		.iter()
		.filter(|&&m| prefix.contains(m))
		.count();

	marker_hits >= 1 && text.len() < 2500 || marker_hits >= 2
}

/// Truncate cleanly at a sentence boundary near the end when possible,
/// enforcing `MAX_EXCERPT_CHARS`.
fn finalize_excerpt(raw: &str) -> String {
	let mut s = if raw.chars().count() > MAX_EXCERPT_CHARS {
		let cut = raw
			.char_indices()
			.nth(MAX_EXCERPT_CHARS)
			.map(|(idx, _)| idx)
			.unwrap_or(raw.len());
		let slice = &raw[..cut];
		match slice.rfind(char::is_whitespace) {
			Some(ws) => slice[..ws].trim(),
			None => slice.trim(),
		}
		.to_string()
	} else {
		raw.trim().to_string()
	};

	// If we have a substantial excerpt, try to end on a sentence boundary within the last 25%.
	let min_sentence_pos = s.floor_char_boundary((s.len() * 3) / 4);
	if s.len() > 300 {
		if let Some(pos) = s[min_sentence_pos..].rfind(['.', '!', '?']) {
			let end = min_sentence_pos + pos + 1;
			if end < s.len() {
				let next_char = s[end..].chars().next();
				if next_char.is_none_or(|c| c.is_whitespace() || c == '"' || c == '\u{201D}' || c == '\'') {
					let include_closing = match next_char {
						Some(c @ ('"' | '\u{201D}' | '\'')) => end + c.len_utf8(),
						_ => end,
					};
					s.truncate(include_closing);
				}
			}
		}
	}

	s
}

/// Fast single-pass HTML/XHTML to normalized plain-text converter.
/// Drops `<head>`, `<style>`, `<script>`, `<title>`, comments, and processing instructions,
/// inserts spaces around block tags, decodes common entities, and collapses whitespace.
pub fn strip_html_to_text(input: &str) -> String {
	let bytes = input.as_bytes();
	let len = bytes.len();
	let mut i = 0;
	let mut out = String::with_capacity(len.min(8192));
	let mut skip_tag: Option<&'static str> = None;

	while i < len {
		if bytes[i] == b'<' {
			// HTML comment <!-- ... -->
			if input[i..].starts_with("<!--") {
				if let Some(end) = input[i + 4..].find("-->") {
					i += 4 + end + 3;
					continue;
				} else {
					break;
				}
			}

			// Find end of tag '>'
			let tag_end = match input[i + 1..].find('>') {
				Some(rel) => i + 1 + rel,
				None => break,
			};

			let tag_inner = input[i + 1..tag_end].trim();
			i = tag_end + 1;

			if tag_inner.is_empty() || tag_inner.starts_with('?') || tag_inner.starts_with('!') {
				continue;
			}

			let is_closing = tag_inner.starts_with('/');
			let is_self_closing = tag_inner.ends_with('/');
			let name_part = tag_inner
				.trim_start_matches('/')
				.split(|c: char| c.is_whitespace() || c == '/')
				.next()
				.unwrap_or("");
			let tag_lower = name_part.to_ascii_lowercase();

			if let Some(active_skip) = skip_tag {
				if is_closing && tag_lower == active_skip {
					skip_tag = None;
				}
				continue;
			}

			if !is_closing && !is_self_closing {
				match tag_lower.as_str() {
					"head" => {
						skip_tag = Some("head");
						continue;
					}
					"style" => {
						skip_tag = Some("style");
						continue;
					}
					"script" => {
						skip_tag = Some("script");
						continue;
					}
					"title" => {
						skip_tag = Some("title");
						continue;
					}
					_ => {}
				}
			}

			if is_block_tag(&tag_lower) && !out.ends_with(' ') && !out.is_empty() {
				out.push(' ');
			}
		} else {
			// Consume text until next '<'
			let next_lt = input[i..].find('<').map(|rel| i + rel).unwrap_or(len);
			if skip_tag.is_none() {
				decode_entities_and_append(&input[i..next_lt], &mut out);
			}
			i = next_lt;
		}
	}

	out.trim().to_string()
}

fn is_block_tag(tag: &str) -> bool {
	matches!(
		tag,
		"p" | "div"
			| "br" | "hr"
			| "li" | "ul"
			| "ol" | "dl"
			| "dt" | "dd"
			| "h1" | "h2"
			| "h3" | "h4"
			| "h5" | "h6"
			| "tr" | "td"
			| "th" | "table"
			| "blockquote"
			| "section"
			| "article"
			| "header"
			| "footer"
			| "aside"
			| "figcaption"
			| "pre"
	)
}

fn decode_entities_and_append(segment: &str, out: &mut String) {
	let mut rest = segment;
	while !rest.is_empty() {
		if let Some(amp_idx) = rest.find('&') {
			append_collapsed_ws(&rest[..amp_idx], out);
			rest = &rest[amp_idx..];

			let entity_window = rest.floor_char_boundary(rest.len().min(12));
			if let Some(semi_idx) = rest[..entity_window].find(';') {
				let entity = &rest[1..semi_idx];
				if let Some(decoded) = decode_entity(entity) {
					append_collapsed_ws(&decoded, out);
					rest = &rest[semi_idx + 1..];
					continue;
				}
			}
			// Not a valid entity, emit literal '&'
			out.push('&');
			rest = &rest[1..];
		} else {
			append_collapsed_ws(rest, out);
			break;
		}
	}
}

fn append_collapsed_ws(text: &str, out: &mut String) {
	for ch in text.chars() {
		if ch.is_whitespace() || ch == '\u{00A0}' {
			if !out.ends_with(' ') && !out.is_empty() {
				out.push(' ');
			}
		} else {
			out.push(ch);
		}
	}
}

fn decode_entity(entity: &str) -> Option<String> {
	match entity {
		"amp" => Some("&".to_string()),
		"lt" => Some("<".to_string()),
		"gt" => Some(">".to_string()),
		"quot" => Some("\"".to_string()),
		"apos" => Some("'".to_string()),
		"nbsp" => Some(" ".to_string()),
		"mdash" => Some("\u{2014}".to_string()),
		"ndash" => Some("\u{2013}".to_string()),
		"hellip" => Some("\u{2026}".to_string()),
		"lsquo" => Some("\u{2018}".to_string()),
		"rsquo" => Some("\u{2019}".to_string()),
		"ldquo" => Some("\u{201C}".to_string()),
		"rdquo" => Some("\u{201D}".to_string()),
		_ if entity.starts_with("#x") || entity.starts_with("#X") => {
			u32::from_str_radix(&entity[2..], 16)
				.ok()
				.and_then(char::from_u32)
				.map(|c| c.to_string())
		}
		_ if entity.starts_with('#') => entity[1..]
			.parse::<u32>()
			.ok()
			.and_then(char::from_u32)
			.map(|c| c.to_string()),
		_ => None,
	}
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	#[test]
	fn test_strip_html_drops_head_style_and_preserves_spacing() {
		let html = r#"<?xml version="1.0" encoding="utf-8"?>
			<html>
				<head>
					<title>Ignored Title</title>
					<style>body { color: red; }</style>
				</head>
				<body>
					<!-- comment to drop -->
					<h1>Chapter One</h1>
					<p>It was a bright cold day in April,&nbsp;and the clocks were striking thirteen.</p>
					<p>Winston Smith&mdash;chin nuzzled into his breast&mdash;slipped quickly through the glass doors &amp; paused.</p>
				</body>
			</html>"#;

		let text = strip_html_to_text(html);
		assert!(!text.contains("Ignored Title"));
		assert!(!text.contains("color: red"));
		assert!(!text.contains("comment to drop"));
		assert_eq!(
			text,
			"Chapter One It was a bright cold day in April, and the clocks were striking thirteen. Winston Smith\u{2014}chin nuzzled into his breast\u{2014}slipped quickly through the glass doors & paused."
		);
	}

	#[test]
	fn test_needs_fallback_excerpt() {
		assert!(needs_fallback_excerpt(None));
		assert!(needs_fallback_excerpt(Some("")));
		assert!(needs_fallback_excerpt(Some("<p>   <br/> </p>")));
		assert!(needs_fallback_excerpt(Some("Short blurb.")));
		assert!(!needs_fallback_excerpt(Some(
			"<p>This is a reasonably detailed publisher blurb that explains the setting, characters, and central conflict of the novel.</p>"
		)));
	}

	/// Build a minimal valid uncompressed (STORE) ZIP archive in memory for testing `EpubDoc::from_reader`.
	pub(crate) fn build_test_epub(chapters: &[(&str, &str, &str)]) -> Vec<u8> {
		let mut manifest_items = String::new();
		let mut spine_items = String::new();
		for (id, filename, _) in chapters {
			manifest_items.push_str(&format!(
				"    <item id=\"{id}\" href=\"{filename}\" media-type=\"application/xhtml+xml\"/>\n"
			));
			spine_items.push_str(&format!("    <itemref idref=\"{id}\"/>\n"));
		}

		let opf = format!(
			r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">test-book-1</dc:identifier>
    <dc:title>Test Novel</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
{manifest_items}  </manifest>
  <spine>
{spine_items}  </spine>
</package>"#
		);

		let container_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

		let mut files: Vec<(String, Vec<u8>)> = vec![
			("mimetype".to_string(), b"application/epub+zip".to_vec()),
			("META-INF/container.xml".to_string(), container_xml.as_bytes().to_vec()),
			("OEBPS/content.opf".to_string(), opf.as_bytes().to_vec()),
		];
		for (_, filename, html) in chapters {
			files.push((format!("OEBPS/{filename}"), html.as_bytes().to_vec()));
		}

		make_stored_zip(&files)
	}

	fn make_stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
		let mut out = Vec::new();
		let mut central_dir = Vec::new();

		for (name, data) in entries {
			let offset = out.len() as u32;
			let crc = crc32(data);
			let size = data.len() as u32;
			let name_bytes = name.as_bytes();
			let name_len = name_bytes.len() as u16;

			// Local file header
			out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
			out.extend_from_slice(&20u16.to_le_bytes()); // version needed
			out.extend_from_slice(&0u16.to_le_bytes()); // flags
			out.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
			out.extend_from_slice(&0u16.to_le_bytes()); // mod time
			out.extend_from_slice(&0u16.to_le_bytes()); // mod date
			out.extend_from_slice(&crc.to_le_bytes());
			out.extend_from_slice(&size.to_le_bytes());
			out.extend_from_slice(&size.to_le_bytes());
			out.extend_from_slice(&name_len.to_le_bytes());
			out.extend_from_slice(&0u16.to_le_bytes()); // extra len
			out.extend_from_slice(name_bytes);
			out.extend_from_slice(data);

			// Central directory header
			central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
			central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
			central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod date
			central_dir.extend_from_slice(&crc.to_le_bytes());
			central_dir.extend_from_slice(&size.to_le_bytes());
			central_dir.extend_from_slice(&size.to_le_bytes());
			central_dir.extend_from_slice(&name_len.to_le_bytes());
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
			central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
			central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
			central_dir.extend_from_slice(&offset.to_le_bytes());
			central_dir.extend_from_slice(name_bytes);
		}

		let cd_offset = out.len() as u32;
		let cd_size = central_dir.len() as u32;
		out.extend_from_slice(&central_dir);

		// End of central directory record
		out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
		out.extend_from_slice(&0u16.to_le_bytes()); // disk num
		out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
		out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
		out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
		out.extend_from_slice(&cd_size.to_le_bytes());
		out.extend_from_slice(&cd_offset.to_le_bytes());
		out.extend_from_slice(&0u16.to_le_bytes()); // comment len
		out
	}

	fn crc32(data: &[u8]) -> u32 {
		let mut crc = 0xFFFF_FFFFu32;
		for &b in data {
			crc ^= u32::from(b);
			for _ in 0..8 {
				if (crc & 1) != 0 {
					crc = (crc >> 1) ^ 0xEDB8_8320;
				} else {
					crc >>= 1;
				}
			}
		}
		!crc
	}

	#[test]
	fn test_extract_fallback_excerpt_skips_front_matter_and_truncates_cleanly() {
		let ch1_para = "The orbital elevator groaned as the first contact beacon pulsed across the Kuiper Belt. Dr. Elena Vance watched the telemetry cascade across three darkened monitors, trying to decide whether the signal was an invitation or a warning. ";
		let ch1_body = ch1_para.repeat(8); // ~312 words
		let ch2_para = "Six hours later, the diplomatic shuttle docked at Lagrange Station amidst rumours of a rogue singularity emerging inside the outer relay network. ";
		let ch2_body = ch2_para.repeat(12); // ~264 words

		let epub_bytes = build_test_epub(&[
			(
				"titlepage",
				"titlepage.xhtml",
				"<html><body><h1>Test Novel</h1><p>By Some Author</p></body></html>",
			),
			(
				"split_000",
				"index_split_000.xhtml",
				"<html><body><p>Copyright © 2026 Example Press. All rights reserved. ISBN: 978-0-00-000000-0. No part of this publication may be reproduced without permission.</p></body></html>",
			),
			(
				"ch1",
				"chapter1.xhtml",
				&format!("<html><head><title>Ch 1</title><style>p{{margin:0}}</style></head><body><h2>Chapter 1</h2><p>{ch1_body}</p></body></html>"),
			),
			(
				"ch2",
				"chapter2.xhtml",
				&format!("<html><body><h2>Chapter 2</h2><p>{ch2_body}</p></body></html>"),
			),
		]);

		let mut doc = EpubDoc::from_reader(std::io::Cursor::new(epub_bytes)).expect("synthetic epub should parse");
		let excerpt = extract_fallback_excerpt(&mut doc).expect("should extract excerpt from chapters");

		assert!(!excerpt.contains("All rights reserved"));
		assert!(!excerpt.contains("Copyright"));
		assert!(!excerpt.contains("margin:0"));
		assert!(excerpt.contains("first contact beacon"));
		assert!(excerpt.contains("Lagrange Station"));
		assert!(excerpt.ends_with('.'));

		let word_count = excerpt.split_whitespace().count();
		assert!(
			word_count >= 350 && word_count <= TARGET_EXCERPT_WORDS,
			"expected ~350..=500 words, got {}",
			word_count
		);
	}

	#[test]
	fn test_utf8_char_boundary_safety() {
		// Regression test: multi-byte UTF-8 punctuation right at the 12-byte entity window
		// and right at the 75% sentence-truncation boundary must never panic.
		let tricky = "<p>Tom &amp; Jerry & \u{201C}quoted\u{201D} & abcdefghi\u{2013}end & 1234567890\u{2026}done.</p>";
		let stripped = strip_html_to_text(tricky);
		assert!(stripped.contains("Tom & Jerry"));

		let long_utf8 = "She whispered, \u{201C}Don\u{2019}t look back\u{2014}never look back.\u{201D} ".repeat(40);
		let finalized = finalize_excerpt(&long_utf8);
		assert!(!finalized.is_empty());
	}

	#[test]
	fn test_stripped_fixture_epubs_return_none_gracefully() {
		// Fixture EPUBs in test/library only contain metadata + cover + nav toc (no body chapters).
		let mut doc =
			EpubDoc::new("test/library/charles-darwin_the-origin-of-species.epub").expect("fixture should open");
		assert!(extract_fallback_excerpt(&mut doc).is_none());
	}
}
