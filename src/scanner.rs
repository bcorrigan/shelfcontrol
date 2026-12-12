use epub::doc::{EpubDoc, MetadataItem};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::fs::File;

use crate::excerpt;
use crate::progress::{ProgressReporter, StageSummary, DEFAULT_LOG_EVERY};
use crate::sqlite::Sqlite;
use crate::BookWriter;
use crate::{AuthorCount, BookMetadata, PublisherCount, TagCount};
use std::io::Write;
use std::path::Path;
use std::process;
use std::time::{Duration, Instant};
use walkdir::{DirEntry, WalkDir};

const SCAN_BATCH_SIZE: usize = 1000;
const TANTIVY_COMMIT_EVERY: usize = 10_000;

fn is_hidden(entry: &DirEntry) -> bool {
	entry.file_name().to_str().map(|s| s.starts_with(".")).unwrap_or(false)
}

//TODO move these params to struct & pass struct instead
//TODO Could this be more intelligently parallelised across different devices?
// Scanning is IO bound unless on an nvme ssd or something. Therefore if dir A is on /dev/sdb and dir B is on /mnt/synology,
// scanning across both devices in parrallel can better utilise CPU and get speed ups?
pub fn scan_dirs(
	dirs: Vec<String>,
	coverdir: String,
	use_coverdir: bool,
	mut writer: Box<dyn BookWriter + Send + Sync>,
	sqlite_writer: Sqlite,
) -> Result<StageSummary, Box<dyn std::error::Error>> {
	for directory in &dirs {
		if !Path::new(&directory).exists() {
			eprintln!("Directory {} does not exist.", &directory);
			process::exit(3);
		}
	}

	let mut total_books: u64 = 0;

	for dir in &dirs {
		for entry in WalkDir::new(&dir).into_iter().filter_entry(|e| !is_hidden(e)) {
			match entry {
				Ok(l) => {
					if l.file_type().is_file() && l.path().display().to_string().ends_with(".epub") {
						total_books += 1;
					}
				}
				Err(_) => process::exit(1),
			}
		}
	}

	println!("{} books to be scanned.", &total_books);

	//TODO make this a bookkeeping struct
	let mut tags = HashMap::new();
	let mut creator_counts = HashMap::new();
	let mut publisher_counts = HashMap::new();
	let seen_bookids = std::sync::RwLock::new(HashSet::new());
	let mut wrote: u64 = 0;
	let mut fallback_excerpts: u64 = 0;
	let mut uncommitted: usize = 0;
	let errored = std::sync::Mutex::new(0u64);
	let mut processed: u64 = 0;
	let scan_start = Instant::now();
	let mut progress = ProgressReporter::new("scan", "parse", total_books as usize, DEFAULT_LOG_EVERY);
	let mut book_batch = Vec::with_capacity(SCAN_BATCH_SIZE);

	for dir in &dirs {
		let walker = WalkDir::new(&dir).into_iter();
		for entry in walker.filter_entry(|e| !is_hidden(e)) {
			match entry {
				Ok(l) => {
					if l.file_type().is_file() && l.path().display().to_string().ends_with(".epub") {
						book_batch.push(l.path().display().to_string());

						processed += 1;

						if book_batch.len() >= SCAN_BATCH_SIZE || processed >= total_books {
							let parse_start = Instant::now();
							let bms: Vec<BookMetadata> = book_batch
								.par_iter()
								.map(|book_path| match parse_epub(book_path, use_coverdir, &coverdir) {
									Ok(bm) => {
										if !seen_bookids.read().unwrap().contains(&bm.id) {
											seen_bookids.write().unwrap().insert(bm.id);
											Some(bm)
										} else {
											None
										}
									}
									Err(err) => {
										eprintln!("Error with {}: {:?}", book_path, err);
										let mut error_lock = errored.lock().unwrap();
										*error_lock += 1;
										None
									}
								})
								.flatten()
								.collect();
							let parse_elapsed = parse_start.elapsed();

							wrote += bms.len() as u64;
							fallback_excerpts += bms.iter().filter(|b| b.excerpt.is_some()).count() as u64;
							uncommitted += bms.len();

							if let Err(e) = writer.write_epubs(&bms) {
								eprintln!("Error writing batch:{}", e);
							} else {
								for bm in &bms {
									bm.add_tags(&mut tags);
									BookMetadata::add_counts(&bm.creator, &mut creator_counts);
									BookMetadata::add_counts(&bm.publisher, &mut publisher_counts);
								}
								if uncommitted >= TANTIVY_COMMIT_EVERY || processed >= total_books {
									writer.commit()?;
									uncommitted = 0;
								}
							}

							let note = format!("wrote {}, excerpts {}", wrote, fallback_excerpts);
							progress.record(processed as usize, parse_elapsed, Some(&note));

							book_batch.clear();
						}
					}
				}
				Err(e) => {
					eprintln!("Unrecoverable error while scanning books:{}", e);
					process::exit(1);
				}
			}
		}
	}

	let error_count = *errored.lock().unwrap();
	report_final(total_books, wrote, error_count, fallback_excerpts, scan_start.elapsed());

	println!(
		"Writing counts to sqlite - {} creators, {} publishers, {} tags",
		creator_counts.len(),
		publisher_counts.len(),
		tags.len()
	);
	sqlite_writer.make_db()?;
	sqlite_writer.write_counts::<AuthorCount>(creator_counts)?;
	sqlite_writer.write_counts::<PublisherCount>(publisher_counts)?;
	sqlite_writer.write_counts::<TagCount>(tags)?;

	println!("Scan complete.");
	println!("Index created and garbage collected");

	Ok(progress.finish(wrote as usize))
}

fn parse_epub(book_loc: &str, use_coverdir: bool, coverdir: &str) -> Result<BookMetadata, Box<dyn Error>> {
	let mut doc = EpubDoc::new(&book_loc)?;
	let metadata = fs::metadata(&book_loc)?;
	let modtime = metadata.modified().unwrap_or(std::time::UNIX_EPOCH).into();

	let cover_img = if use_coverdir { doc.get_cover() } else { None };

	let cover_mime = match doc.get_cover_id() {
		Some(cover_id) => doc.get_resource_mime(&cover_id),
		None => None,
	};

	let file = match Path::new(&book_loc).canonicalize() {
		Ok(f) => f.display().to_string(),
		Err(e) => {
			eprintln!("Could not canonicalize {}", &e);
			return Err(Box::new(e));
		}
	};

	let description = get_first_fd("description", &doc.metadata);
	let fallback_excerpt = if excerpt::needs_fallback_excerpt(description.as_deref()) {
		excerpt::extract_fallback_excerpt(&mut doc)
	} else {
		None
	};

	let mut bm = BookMetadata {
		id: 0i64,
		title: get_first_fd("title", &doc.metadata),
		description,
		publisher: get_first_fd("publisher", &doc.metadata),
		creator: get_first_fd("creator", &doc.metadata).map(unmangle_creator),
		subject: get_all_fd("subject", &doc.metadata),
		file,
		filesize: metadata.len() as i64,
		modtime,
		pubdate: get_first_fd("date", &doc.metadata),
		moddate: get_first_fd("date", &doc.metadata),
		cover_mime,
		excerpt: fallback_excerpt,
		auto_tags: None,
	};

	bm.id = bm.hash_md();

	if use_coverdir {
		match cover_img {
			Some(cover) => {
				let mut file = File::create(format!("{}/{}", coverdir, &bm.id)).or_else(|e| {
					eprintln!("Could not create cover file for {}", &book_loc);
					Err(e)
				})?;
				file.write_all(&cover.0).or_else(|e| {
					eprintln!("Error writing to cover dir for {}", &book_loc);
					Err(e)
				})?;
			}
			None => println!("No cover for {}", &bm.file),
		}
	}

	Ok(bm)
}

fn get_first_fd(mdfield: &str, md: &[MetadataItem]) -> Option<String> {
	md.iter().find(|item| item.property == mdfield).map(|item| item.value.clone())
}

fn get_all_fd(mdfield: &str, md: &[MetadataItem]) -> Option<Vec<String>> {
	let vals: Vec<String> = md
		.iter()
		.filter(|item| item.property == mdfield)
		.map(|item| item.value.clone())
		.collect();
	if vals.is_empty() {
		None
	} else {
		Some(vals)
	}
}

//Attempt to unmangle author names to be consistent
fn unmangle_creator(creator: String) -> String {
	let unspaced_creator = creator.split_whitespace().collect::<Vec<_>>().join(" ");
	if unspaced_creator.matches(',').count() == 1 {
		let parts: Vec<&str> = unspaced_creator.split(',').collect();
		return format!("{} {}", parts[1].trim(), parts[0].trim());
	}
	unspaced_creator
}

#[test]
fn test_unmangle() {
	let lovecraft = "H.P. Lovecraft".to_string();
	assert_eq!(lovecraft, unmangle_creator(lovecraft.clone()));
	assert_eq!(lovecraft, unmangle_creator("Lovecraft, H.P.".to_string()));
	assert_eq!(lovecraft, unmangle_creator("Lovecraft,  H.P. ".to_string()));
	assert_eq!(lovecraft, unmangle_creator("H.P.  Lovecraft".to_string()));
	assert_eq!(lovecraft, unmangle_creator("H.P. \t  Lovecraft".to_string()));
	assert_eq!(lovecraft, unmangle_creator(" H.P.\t \tLovecraft ".to_string()));
}

fn report_final(total_books: u64, wrote: u64, errored_books: u64, fallback_excerpts: u64, elapsed: Duration) {
	let secs = elapsed.as_secs_f64().max(1e-6);
	let actual_bps = wrote as f64 / secs;
	let processed_bps = total_books as f64 / secs;
	let avg_ms = if total_books > 0 {
		(secs * 1000.0) / total_books as f64
	} else {
		0.0
	};
	println!(
		"Scan finished: written {} ({:.1} books/s), processed {} ({:.1} books/s, avg {:.2} ms/book), excerpts {}, errored {}, duplicates {}, duration {:.2}s",
		wrote,
		actual_bps,
		total_books,
		processed_bps,
		avg_ms,
		fallback_excerpts,
		errored_books,
		total_books.saturating_sub(wrote).saturating_sub(errored_books),
		secs
	);
}
