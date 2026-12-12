use clap::{Parser, Subcommand};
use serde::Serialize;
use server::Server;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::error::Error;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;
use time::OffsetDateTime;

use crate::sqlite::Sqlite;

mod error;
mod excerpt;
mod graph;
mod progress;
mod scanner;
mod search;
mod search_result;
mod server;
mod sqlite;
mod tagger;
mod test;
mod ttvy;
mod vectors;

//to embed resources use rust-embed or include_str

#[derive(Debug, Serialize)]
pub struct BookMetadata {
	#[serde(with = "string")]
	id: i64,
	title: Option<String>,
	description: Option<String>,
	publisher: Option<String>,
	creator: Option<String>,
	subject: Option<Vec<String>>, //aka tags
	#[serde(skip)]
	file: String,
	filesize: i64,
	modtime: OffsetDateTime,
	pubdate: Option<String>,
	moddate: Option<String>,
	cover_mime: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	excerpt: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	auto_tags: Option<Vec<String>>,
}
#[derive(Debug, Serialize)]
pub struct AuthorCount {
	creator: String,
	count: u32,
}

#[derive(Debug, Serialize)]
pub struct PublisherCount {
	publisher: String,
	count: u32,
}

#[derive(Debug, Serialize)]
pub struct TagCount {
	tag: String,
	count: u32,
}

#[derive(Debug, Serialize)]
pub struct AutoTagCount {
	tag: String,
	count: u32,
}

//A navigation category (primarily for opds)
#[derive(Debug, Serialize)]
pub struct OpdsCategory {
	id: i64,
	moddate: String,
	title: String,
	url: String,
	icon: Option<String>,
}

impl OpdsCategory {
	fn new(title: String, url: String) -> OpdsCategory {
		OpdsCategory {
			id: 1,
			moddate: "2021-01-21T10:56:30+01:00".to_string(),
			title: title,
			url: url,
			icon: None,
		}
	}
}

//Javascript can't cope with i64 so we use this for ID field to translate to string
//lifted from https://github.com/serde-rs/json/issues/329
mod string {
	use std::fmt::Display;

	use serde::Serializer;

	pub fn serialize<T, S>(value: &T, serializer: S) -> Result<S::Ok, S::Error>
	where
		T: Display,
		S: Serializer,
	{
		serializer.collect_str(value)
	}
}

#[test]
fn test_unmangle_tags() {
	let mut testbm = BookMetadata {
		id: 0,
		title: None,
		description: None,
		publisher: None,
		creator: None,
		subject: Some(vec!["Contemporary romance fiction; contemporary romance; contemporary women’s fiction; romance; Small Town & Rural; Women’s Fiction; Opposites attract".to_string()]), //aka tags
		file: "test_file".to_string(),
		filesize: 0,
		modtime: OffsetDateTime::now_utc(),
		pubdate: None,
		moddate: None,
		cover_mime: None,
		excerpt: None,
		auto_tags: None,
	};

	let mut tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);

	assert_eq!(7, tagmap.len());

	testbm.subject = Some(vec!["West (AK; CA; CO; HI; ID; MT; NV; UT; WY)".to_string()]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(1, tagmap.len());

	testbm.subject = Some(vec!["Drew; Nancy (Fictitious Character)".to_string()]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(1, tagmap.len());

	testbm.subject = Some(vec![
		"FIC027020  FICTION / Romance / Contemporary; FIC044000  FICTION / Contemporary Women".to_string(),
	]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(4, tagmap.len());

	testbm.subject = Some(vec![
		"Fiction / Action & Adventure, Fiction / Fantasy / Epic, Fiction / Fantasy / Historical, Fiction / War & Military".to_string(),
	]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(6, tagmap.len());

	testbm.subject = Some(vec!["Billionaire Romance; Romantic Heroes Royalty & Aristocrats; Romantic Themes Workplace; New Adult & College Romance; City Life Fiction; Contemporary British Fiction; Coming of Age Fiction; Avery Flynn; Entangled Publishing; Royal Bastard; Royalty Romance; Earl; Romantic Comedy; RomCom; Contemporary Romance; Loudmouth by Avery Flynn; Awkweird by Avery Flynn; Parental Guidance by Avery Flynn; Opposites attract romance; Boss/Employee Romance; Forbidden Romance; Fish out of Water Romance; Instantly Royal; Amara; Stand Alone Romance; Series Romance".to_string()]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(26, tagmap.len());

	testbm.subject = Some(vec!["Juvenile Fiction / Action & Adventure / General, Juvenile Fiction / Fantasy & Magic, Juvenile Fiction / Science Fiction, Juvenile Fiction / Monsters".to_string()]);
	tagmap = HashMap::new();
	testbm.add_tags(&mut tagmap);
	assert_eq!(6, tagmap.len());
}

impl BookMetadata {
	pub fn add_tags(&self, tags: &mut HashMap<String, u32>) {
		//add any known tags
		if self.subject.is_some() {
			for subject in self.subject.as_ref().unwrap() {
				let subjectlc = subject.to_ascii_lowercase();
				let subjectlc = subjectlc.trim();
				let semi_count = subjectlc.matches(";").count();
				let comma_count = subjectlc.matches(",").count();
				let slash_count = subjectlc.matches("/").count();

				if semi_count > comma_count && semi_count > slash_count {
					self.split_tags(tags, ";", subjectlc);
					continue;
				} else if comma_count > semi_count && comma_count > slash_count {
					self.split_tags(tags, ",", subjectlc);
					continue;
				} else if slash_count > comma_count && slash_count > semi_count {
					self.split_tags(tags, "/", subjectlc);
					continue;
				} else {
					tags.insert(subjectlc.to_string(), tags.get(subjectlc).unwrap_or(&0) + 1);
					continue;
				}
			}
		}
	}

	fn split_tags(&self, tags: &mut HashMap<String, u32>, delimiter: &str, subject: &str) {
		for tag_candidate in subject.split(delimiter) {
			if (tag_candidate.contains(delimiter) && !tag_candidate.contains(")"))
				|| (!tag_candidate.contains("(") && tag_candidate.contains(")"))
				|| tag_candidate.contains("fictitious character")
			{
				tags.insert(subject.to_string(), tags.get(subject).unwrap_or(&0) + 1);
				return;
			}
		}
		for tag_candidate in subject.split(delimiter) {
			let tag_candidate = tag_candidate.trim();
			tags.insert(tag_candidate.to_string(), tags.get(tag_candidate).unwrap_or(&0) + 1);
		}
	}

	pub fn add_counts(val: &Option<String>, counts: &mut HashMap<String, u32>) {
		if let Some(cat) = val {
			counts.insert(cat.to_string(), counts.get(cat).unwrap_or(&0) + 1);
		}
	}

	pub fn hash_md(&self) -> i64 {
		let mut s = DefaultHasher::new();
		self.hash(&mut s);
		s.finish() as i64
	}

	/// Returns sorted, deduplicated, cleaned subject tags for this book.
	pub fn cleaned_tags(&self) -> Vec<String> {
		let mut tags = HashMap::new();
		self.add_tags(&mut tags);
		let mut list: Vec<String> = tags.into_keys().filter(|t| !t.is_empty()).collect();
		list.sort();
		list
	}

	/// Build the canonical plain-text representation of this book for semantic
	/// embedding and fine-grained classification, falling back to `excerpt`
	/// when `description` is absent or too short.
	pub fn canonical_embedding_text(&self) -> String {
		let mut parts: Vec<String> = Vec::with_capacity(4);

		if let Some(title) = self.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
			parts.push(format!("Title: {}", title));
		}
		if let Some(creator) = self.creator.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
			parts.push(format!("Author: {}", creator));
		}

		let tags = self.cleaned_tags();
		if !tags.is_empty() {
			parts.push(format!("Subjects: {}", tags.join(", ")));
		}

		let clean_desc = self
			.description
			.as_deref()
			.map(excerpt::strip_html_to_text)
			.filter(|s| !s.is_empty());

		match (clean_desc, self.excerpt.as_deref().map(str::trim).filter(|s| !s.is_empty())) {
			(Some(desc), _) if desc.chars().count() >= excerpt::MIN_DESCRIPTION_CHARS => {
				parts.push(format!("Description: {}", desc));
			}
			(Some(desc), Some(ex)) => {
				parts.push(format!("Description: {} Excerpt: {}", desc, ex));
			}
			(None, Some(ex)) => {
				parts.push(format!("Excerpt: {}", ex));
			}
			(Some(desc), None) => {
				parts.push(format!("Description: {}", desc));
			}
			(None, None) => {}
		}

		parts.join("\n")
	}
}

impl Hash for BookMetadata {
	fn hash<H>(&self, state: &mut H)
	where
		H: Hasher,
	{
		(
			&self.title,
			&self.description,
			&self.publisher,
			&self.creator,
			&self.subject,
			&self.filesize,
		)
			.hash(state);
	}
}

pub trait BookWriter {
	fn write_epubs(&mut self, bms: &Vec<BookMetadata>) -> Result<(), Box<dyn Error>>;
	fn commit(&mut self) -> Result<(), Box<dyn Error>>;
}
/// A fast OPDS server and epub indexer
#[derive(Parser, Debug)]
#[command(version, about, long_about = None, after_help = vectors::EMBEDDING_MODELS_HELP)]
struct Cli {
	/// Where the index is
	#[arg(short, long, default_value = ".shelfcontrol")]
	dbFile: String,

	/// If scanning, store covers here. If serving, get covers here. By default, server will extract from epub files directly at some performance cost.
	#[arg(short, long)]
	coverdir: Option<String>,

	/// Optional cache directory for downloaded local ML models (defaults to fastembed cache).
	#[arg(long)]
	model_cache: Option<PathBuf>,

	#[command(subcommand)]
	command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
	/// start an OPDS server
	Serve {
		/// Which port to listen on
		#[arg(short, long, default_value_t = 8080)]
		port: u16,

		/// Hostname to bind to
		#[arg(short, long, default_value = "localhost")]
		host: String,

		/// Disable loading the vector index even if present
		#[arg(long, default_value_t = false)]
		no_vectors: bool,
	},

	/// Run the indexer
	#[command(after_help = vectors::EMBEDDING_MODELS_HELP)]
	Index {
		/// Which directories to scan for books. Multiple directories can be specified.
		#[arg(short, long, default_value = ".", num_args=1.., value_parser)]
		dir: Vec<String>,

		/// Also generate local vector embeddings (usearch) after scanning
		#[arg(long, default_value_t = false)]
		embed: bool,

		/// Embedding model alias or fastembed model code (e.g. bge-small, bge-base, nomic, arctic-s, minilm)
		#[arg(long, default_value = vectors::DEFAULT_EMBED_MODEL)]
		embed_model: String,

		/// Number of books per embedding micro-batch
		#[arg(long, default_value_t = vectors::DEFAULT_BATCH_SIZE)]
		batch_size: usize,

		/// Maximum token length per book for embedding (256 is ~2.5x faster than 512)
		#[arg(long, default_value_t = vectors::DEFAULT_MAX_LENGTH)]
		max_length: usize,

		/// Number of parallel ONNX embedding worker sessions (0 = auto)
		#[arg(long, default_value_t = 0)]
		workers: usize,

		/// Vector quantization in usearch (f16, i8, f32, bf16)
		#[arg(long, default_value = "f16")]
		quantization: String,

		/// Also assign fine-grained auto-tags (implies --embed)
		#[arg(long, default_value_t = false)]
		tag: bool,

		/// Optional custom taxonomy TOML file (defaults to bundled fine-grained taxonomy)
		#[arg(long)]
		taxonomy: Option<PathBuf>,

		/// Use Tier 2 single-pass cross-encoder verification for higher tag precision
		#[arg(long, default_value_t = false)]
		precise_tags: bool,

		/// Maximum number of fine-grained auto-tags per book
		#[arg(long, default_value_t = 5)]
		max_tags: usize,

		/// Also build the embedded book similarity & discovery graph (implies --embed)
		#[arg(long, default_value_t = false)]
		graph: bool,
	},

	/// Build or rebuild local vector embeddings (usearch) for an existing index
	#[command(after_help = vectors::EMBEDDING_MODELS_HELP)]
	Embed {
		/// Embedding model alias or fastembed model code (e.g. bge-small, bge-base, nomic, arctic-s, minilm)
		#[arg(long, default_value = vectors::DEFAULT_EMBED_MODEL)]
		embed_model: String,

		/// Number of books per embedding micro-batch
		#[arg(long, default_value_t = vectors::DEFAULT_BATCH_SIZE)]
		batch_size: usize,

		/// Maximum token length per book for embedding (256 is ~2.5x faster than 512)
		#[arg(long, default_value_t = vectors::DEFAULT_MAX_LENGTH)]
		max_length: usize,

		/// Number of parallel ONNX embedding worker sessions (0 = auto)
		#[arg(long, default_value_t = 0)]
		workers: usize,

		/// Vector quantization in usearch (f16, i8, f32, bf16)
		#[arg(long, default_value = "f16")]
		quantization: String,

		/// Resume from an existing vectors.usearch, skipping already-embedded books
		#[arg(long, default_value_t = false)]
		resume: bool,

		/// Save an atomic checkpoint every N newly embedded books (0 disables mid-run checkpoints)
		#[arg(long, default_value_t = vectors::DEFAULT_CHECKPOINT_EVERY)]
		checkpoint_every: usize,
	},

	/// Assign or reassign fine-grained auto-tags over an existing embedded index
	Tag {
		/// Optional custom taxonomy TOML file (defaults to bundled fine-grained taxonomy)
		#[arg(long)]
		taxonomy: Option<PathBuf>,

		/// Use Tier 2 single-pass cross-encoder verification for higher tag precision
		#[arg(long, default_value_t = false)]
		precise_tags: bool,

		/// Maximum number of fine-grained auto-tags per book
		#[arg(long, default_value_t = 5)]
		max_tags: usize,

		/// Minimum cosine similarity floor for Tier 1 tagging
		#[arg(long, default_value_t = 0.58)]
		min_similarity: f32,
	},

	/// Build or rebuild the book similarity, author similarity, and tag co-occurrence graph in SQLite
	Graph {
		/// Number of nearest semantic book neighbours to store per book
		#[arg(long, default_value_t = 15)]
		similar_k: usize,

		/// Number of nearest semantic authors to store per author
		#[arg(long, default_value_t = 10)]
		author_k: usize,

		/// Minimum cosine similarity for storing a book-to-book edge
		#[arg(long, default_value_t = 0.45)]
		min_book_similarity: f32,
	},

	/// Run the full enrichment pipeline (embed -> tag -> graph) over an existing index
	#[command(after_help = vectors::EMBEDDING_MODELS_HELP)]
	Enrich {
		/// Embedding model alias or fastembed model code (e.g. bge-small, bge-base, nomic, arctic-s, minilm)
		#[arg(long, default_value = vectors::DEFAULT_EMBED_MODEL)]
		embed_model: String,

		/// Number of books per embedding micro-batch
		#[arg(long, default_value_t = vectors::DEFAULT_BATCH_SIZE)]
		batch_size: usize,

		/// Maximum token length per book for embedding (256 is ~2.5x faster than 512)
		#[arg(long, default_value_t = vectors::DEFAULT_MAX_LENGTH)]
		max_length: usize,

		/// Number of parallel ONNX embedding worker sessions (0 = auto)
		#[arg(long, default_value_t = 0)]
		workers: usize,

		/// Vector quantization in usearch (f16, i8, f32, bf16)
		#[arg(long, default_value = "f16")]
		quantization: String,

		/// Resume embedding from an existing vectors.usearch, skipping already-embedded books
		#[arg(long, default_value_t = false)]
		resume: bool,

		/// Save an atomic embedding checkpoint every N newly embedded books (0 disables)
		#[arg(long, default_value_t = vectors::DEFAULT_CHECKPOINT_EVERY)]
		checkpoint_every: usize,

		/// Optional custom taxonomy TOML file (defaults to bundled fine-grained taxonomy)
		#[arg(long)]
		taxonomy: Option<PathBuf>,

		/// Use Tier 2 single-pass cross-encoder verification for higher tag precision
		#[arg(long, default_value_t = false)]
		precise_tags: bool,

		/// Maximum number of fine-grained auto-tags per book
		#[arg(long, default_value_t = 5)]
		max_tags: usize,

		/// Number of nearest semantic book neighbours to store per book
		#[arg(long, default_value_t = 15)]
		similar_k: usize,

		/// Number of nearest semantic authors to store per author
		#[arg(long, default_value_t = 10)]
		author_k: usize,
	},
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let cli = Cli::parse();

	let db_dir = cli.dbFile;
	let model_cache = cli.model_cache;

	let (use_coverdir, coverdir) = match cli.coverdir {
		Some(dir) => {
			if Path::new(&dir).exists() {
				(true, dir)
			} else {
				eprintln!("Covers directory {} does not exist.", &dir);
				process::exit(4);
			}
		}
		None => (false, "".to_string()),
	};

	match cli.command {
		Command::Serve {
			port,
			host,
			no_vectors,
		} => {
			start_server(db_dir, port, host, coverdir, use_coverdir, no_vectors, model_cache);
		}
		Command::Index {
			dir,
			embed,
			embed_model,
			batch_size,
			max_length,
			workers,
			quantization,
			tag,
			taxonomy,
			precise_tags,
			max_tags,
			graph,
		} => {
			start_indexer(
				db_dir,
				dir,
				coverdir,
				use_coverdir,
				embed || tag || graph,
				embed_model,
				batch_size,
				max_length,
				workers,
				quantization,
				tag,
				taxonomy,
				precise_tags,
				max_tags,
				graph,
				model_cache,
			);
		}
		Command::Embed {
			embed_model,
			batch_size,
			max_length,
			workers,
			quantization,
			resume,
			checkpoint_every,
		} => {
			let start = Instant::now();
			let summary = run_embed(
				&db_dir,
				&embed_model,
				batch_size,
				max_length,
				workers,
				&quantization,
				resume,
				checkpoint_every,
				model_cache,
			)?;
			progress::print_pipeline_summary(&[summary], start.elapsed());
		}
		Command::Tag {
			taxonomy,
			precise_tags,
			max_tags,
			min_similarity,
		} => {
			let start = Instant::now();
			let cfg = tagger::TagConfig {
				max_tags,
				min_similarity,
				precise_rerank: precise_tags,
				..Default::default()
			};
			let summary = run_tag(&db_dir, taxonomy.as_deref(), &cfg, model_cache)?;
			progress::print_pipeline_summary(&[summary], start.elapsed());
		}
		Command::Graph {
			similar_k,
			author_k,
			min_book_similarity,
		} => {
			let start = Instant::now();
			let cfg = graph::GraphConfig {
				similar_books_k: similar_k,
				similar_authors_k: author_k,
				min_book_similarity,
				..Default::default()
			};
			let summary = run_graph(&db_dir, &cfg)?;
			progress::print_pipeline_summary(&[summary], start.elapsed());
		}
		Command::Enrich {
			embed_model,
			batch_size,
			max_length,
			workers,
			quantization,
			resume,
			checkpoint_every,
			taxonomy,
			precise_tags,
			max_tags,
			similar_k,
			author_k,
		} => {
			let start = Instant::now();
			let mut summaries = Vec::with_capacity(3);
			summaries.push(run_embed(
				&db_dir,
				&embed_model,
				batch_size,
				max_length,
				workers,
				&quantization,
				resume,
				checkpoint_every,
				model_cache.clone(),
			)?);
			let tag_cfg = tagger::TagConfig {
				max_tags,
				precise_rerank: precise_tags,
				..Default::default()
			};
			summaries.push(run_tag(&db_dir, taxonomy.as_deref(), &tag_cfg, model_cache)?);
			let graph_cfg = graph::GraphConfig {
				similar_books_k: similar_k,
				similar_authors_k: author_k,
				..Default::default()
			};
			summaries.push(run_graph(&db_dir, &graph_cfg)?);
			progress::print_pipeline_summary(&summaries, start.elapsed());
		}
	}

	Ok(())
}

#[allow(clippy::too_many_arguments)]
fn start_indexer(
	db_dir: String,
	dirs: Vec<String>,
	coverdir: String,
	use_coverdir: bool,
	embed: bool,
	embed_model: String,
	batch_size: usize,
	max_length: usize,
	workers: usize,
	quantization: String,
	tag: bool,
	taxonomy: Option<PathBuf>,
	precise_tags: bool,
	max_tags: usize,
	build_graph: bool,
	model_cache: Option<PathBuf>,
) {
	let pipeline_start = Instant::now();
	let mut summaries = Vec::new();

	let writer: Box<dyn BookWriter + Sync + Send> = match ttvy::TantivyWriter::new(&db_dir) {
		Ok(writer) => Ok(Box::new(writer)),
		Err(_) => Err(Box::new(io::Error::new(io::ErrorKind::Other, "TantivyError:"))),
	}
	.expect("Could not create indexer, is the db directory writeable?");

	let sqlite = Sqlite::new(&format!("{}/counts.sqlite", &db_dir)).expect("Could not create sqlite db.");
	let scan_summary = scanner::scan_dirs(dirs, coverdir, use_coverdir, writer, sqlite).expect("Scanner failed");
	summaries.push(scan_summary);

	if embed {
		let embed_summary = run_embed(
			&db_dir,
			&embed_model,
			batch_size,
			max_length,
			workers,
			&quantization,
			false,
			vectors::DEFAULT_CHECKPOINT_EVERY,
			model_cache.clone(),
		)
		.expect("Failed to build vector embeddings");
		summaries.push(embed_summary);
	}

	if tag {
		let cfg = tagger::TagConfig {
			max_tags,
			precise_rerank: precise_tags,
			..Default::default()
		};
		let tag_summary = run_tag(&db_dir, taxonomy.as_deref(), &cfg, model_cache).expect("Failed to auto-tag library");
		summaries.push(tag_summary);
	}

	if build_graph {
		let graph_summary =
			run_graph(&db_dir, &graph::GraphConfig::default()).expect("Failed to build book discovery graph");
		summaries.push(graph_summary);
	}

	progress::print_pipeline_summary(&summaries, pipeline_start.elapsed());
}

fn run_graph(db_dir: &str, cfg: &graph::GraphConfig) -> Result<progress::StageSummary, Box<dyn std::error::Error>> {
	let db_path = Path::new(db_dir);
	let Some((store, _meta)) = vectors::VectorStore::open_view(db_path)? else {
		return Err("No vector index found. Run `shelfcontrol embed` or `shelfcontrol index --embed` first.".into());
	};
	let reader = ttvy::TantivyReader::new(db_dir.to_string())?;
	let sqlite = Sqlite::new(&format!("{}/counts.sqlite", db_dir))?;
	let (_stats, summary) = graph::build_graph_from_index(&reader, &store, &sqlite, cfg)?;
	Ok(summary)
}

fn run_tag(
	db_dir: &str,
	taxonomy_path: Option<&Path>,
	cfg: &tagger::TagConfig,
	model_cache: Option<PathBuf>,
) -> Result<progress::StageSummary, Box<dyn std::error::Error>> {
	let db_path = Path::new(db_dir);
	let Some((store, meta)) = vectors::VectorStore::open_view(db_path)? else {
		return Err("No vector index found. Run `shelfcontrol embed` or `shelfcontrol index --embed` first.".into());
	};
	let model = vectors::parse_embedding_model(&meta.model_code)?;
	let embedder = vectors::Embedder::new(model, model_cache.clone(), true)?;
	let reader = ttvy::TantivyReader::new(db_dir.to_string())?;
	let sqlite = Sqlite::new(&format!("{}/counts.sqlite", db_dir))?;
	let taxonomy = match taxonomy_path {
		Some(p) => tagger::Taxonomy::from_file(p)?,
		None => tagger::Taxonomy::bundled()?,
	};
	let reranker = if cfg.precise_rerank {
		Some(vectors::Reranker::lazy(model_cache))
	} else {
		None
	};

	let (_tagged, _distinct, summary) = tagger::tag_library_from_index(
		&reader,
		&store,
		&embedder,
		&sqlite,
		taxonomy,
		cfg,
		reranker.as_ref(),
	)?;
	Ok(summary)
}

#[allow(clippy::too_many_arguments)]
fn run_embed(
	db_dir: &str,
	embed_model: &str,
	batch_size: usize,
	max_length: usize,
	workers: usize,
	quantization: &str,
	resume: bool,
	checkpoint_every: usize,
	model_cache: Option<PathBuf>,
) -> Result<progress::StageSummary, Box<dyn std::error::Error>> {
	let model = vectors::parse_embedding_model(embed_model)?;
	let (quant_kind, quant_label) = vectors::parse_quantization(quantization)?;
	let reader = ttvy::TantivyReader::new(db_dir.to_string())?;
	let resolved_workers = if workers == 0 {
		vectors::default_embed_workers()
	} else {
		workers
	};
	let embedder = vectors::Embedder::new_with_options(
		model,
		model_cache,
		true,
		max_length,
		Some(vectors::intra_threads_per_worker(resolved_workers)),
	)?;
	let opts = vectors::EmbedOptions {
		batch_size,
		max_length,
		workers: resolved_workers,
		quantization: quant_kind,
		quantization_label: quant_label,
		resume,
		checkpoint_every,
		..Default::default()
	};
	let (_meta, summary) = vectors::build_vector_index_from_tantivy(Path::new(db_dir), &reader, &embedder, &opts)?;
	Ok(summary)
}

fn start_server(
	db_dir: String,
	port: u16,
	host: String,
	coverdir: String,
	use_coverdir: bool,
	no_vectors: bool,
	model_cache: Option<PathBuf>,
) {
	let sqlite =
		Sqlite::new(&format!("{}/counts.sqlite", &db_dir)).expect("Could not open sqlite db. Check dbFile directory is writeable.");
	match ttvy::TantivyReader::new(db_dir.clone()) {
		Ok(reader) => {
			let semantic = if no_vectors {
				None
			} else {
				match vectors::VectorStore::open_view(Path::new(&db_dir)) {
					Ok(Some((store, meta))) => {
						let model = vectors::parse_embedding_model(&meta.model_code).unwrap_or_else(|e| {
							panic!("Vector index uses unsupported model '{}': {}", meta.model_code, e)
						});
						let embedder = vectors::Embedder::new(model, model_cache.clone(), false)
							.unwrap_or_else(|e| panic!("Could not load embedding model '{}': {}", meta.model_code, e));
						println!(
							"Loaded mmap vector index: {} books ({}, {} dims, {})",
							meta.count, meta.model_code, meta.dimensions, meta.quantization
						);
						Some(search::SemanticBackend::new(store, embedder, meta, model_cache))
					}
					Ok(None) => {
						println!("No vector index found in {}; serving lexical search only.", db_dir);
						None
					}
					Err(e) => {
						eprintln!("Warning: could not open vector index ({}); falling back to lexical search.", e);
						None
					}
				}
			};
			let engine = search::SearchEngine::new(reader, semantic);
			let server = Server::new(engine, sqlite, host, port, use_coverdir, coverdir);
			server.serve().expect("Could not start server. Is port already bound?");
		}
		Err(e) => panic!("Could not read given index: {}", e),
	};
}
