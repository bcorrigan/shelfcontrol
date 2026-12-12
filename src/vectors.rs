use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Instant;

use fastembed::{EmbeddingModel, RerankInitOptions, RerankerModel, TextEmbedding, TextInitOptions, TextRerank};
use serde::{Deserialize, Serialize};
use usearch::{Index, IndexOptions, MetricKind, ScalarKind};

use crate::error::StoreError;
use crate::progress::{ProgressReporter, StageSummary, DEFAULT_LOG_EVERY};
use crate::ttvy::TantivyReader;

pub const VECTORS_INDEX_FILE: &str = "vectors.usearch";
pub const VECTORS_META_FILE: &str = "vectors.meta.json";
pub const DEFAULT_EMBED_MODEL: &str = "bge-small";
pub const DEFAULT_BATCH_SIZE: usize = 32;
pub const DEFAULT_MAX_LENGTH: usize = 256;
pub const DEFAULT_CHECKPOINT_EVERY: usize = 25_000;

pub const EMBEDDING_MODELS_HELP: &str = "\
Embedding Models (--embed-model <MODEL>):
  Alias        Dims  Rel. Speed      Trade-offs (English libraries)
  -----------  ----  --------------  --------------------------------------------------------
  minilm        384  Fastest (~2x)   22M (6L, INT8). Quickest indexing; coarser nuance.
  bge-small     384  Fast (1x, def)  33M (INT8). Best speed/quality balance (~1.2 GB/1M @f16).
  arctic-s      384  Fast (~1x)      33M (INT8). Strong retrieval peer to bge-small (384d).
  bge-base      768  Medium (~0.35x) 109M (INT8). Better thematic nuance; ~2x vector size.
  nomic         768  Medium (~0.3x)  137M (INT8). Long context (up to 8192 via --max-length).
  arctic-m      768  Medium (~0.35x) 109M (INT8). High-precision retrieval; ~2x vector size.
  gemma-300m    768  Slow (~0.12x)   300M (INT8). Strong modern semantics; multi-day @1M.
  bge-large    1024  Slow (~0.12x)   335M (INT8). Top classic English quality; ~2.7x size.

  Append '-fp32' to bge-small/bge-base/nomic for unquantized weights (slower, minimal gain),
  or pass any full fastembed model code. Pair 768/1024-dim models with '--quantization i8'
  to halve vectors.usearch disk/RAM usage.";

/// Sensible default worker count for parallel ONNX embedding:
/// spawns multiple sessions pinned to fewer intra-op threads each to avoid
/// SMT barrier overhead on high-core-count CPUs (e.g. 6 workers x 2 threads on 12C/24T).
pub fn default_embed_workers() -> usize {
	let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
	// Assume ~2 logical threads per physical core; target 2 intra-op threads per worker.
	let physical_est = (logical / 2).max(1);
	(physical_est / 2).clamp(1, 6)
}

pub fn intra_threads_per_worker(workers: usize) -> usize {
	let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
	let physical_est = (logical / 2).max(1);
	(physical_est / workers.max(1)).max(1)
}

#[derive(Debug, Clone)]
pub struct EmbedOptions {
	pub batch_size: usize,
	pub max_length: usize,
	pub workers: usize,
	pub quantization: ScalarKind,
	pub quantization_label: String,
	pub resume: bool,
	pub checkpoint_every: usize,
	pub log_every: usize,
}

impl Default for EmbedOptions {
	fn default() -> Self {
		Self {
			batch_size: DEFAULT_BATCH_SIZE,
			max_length: DEFAULT_MAX_LENGTH,
			workers: default_embed_workers(),
			quantization: ScalarKind::F16,
			quantization_label: "f16".to_string(),
			resume: false,
			checkpoint_every: DEFAULT_CHECKPOINT_EVERY,
			log_every: DEFAULT_LOG_EVERY,
		}
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorMeta {
	pub version: u32,
	pub model_code: String,
	pub dimensions: usize,
	pub quantization: String,
	pub count: usize,
}

/// Parse user-friendly model aliases or full fastembed `EmbeddingModel` codes.
pub fn parse_embedding_model(name: &str) -> Result<EmbeddingModel, StoreError> {
	let trimmed = name.trim();
	match trimmed.to_ascii_lowercase().as_str() {
		"bge-small" | "bge-small-q" | "bge-small-en-v1.5-q" | "default" => Ok(EmbeddingModel::BGESmallENV15Q),
		"bge-small-fp32" | "bge-small-en-v1.5" => Ok(EmbeddingModel::BGESmallENV15),
		"bge-base" | "bge-base-q" | "bge-base-en-v1.5-q" => Ok(EmbeddingModel::BGEBaseENV15Q),
		"bge-base-fp32" | "bge-base-en-v1.5" => Ok(EmbeddingModel::BGEBaseENV15),
		"bge-large" | "bge-large-q" => Ok(EmbeddingModel::BGELargeENV15Q),
		"nomic" | "nomic-q" | "nomic-embed-text-v1.5-q" => Ok(EmbeddingModel::NomicEmbedTextV15Q),
		"nomic-fp32" | "nomic-embed-text-v1.5" => Ok(EmbeddingModel::NomicEmbedTextV15),
		"arctic-s" | "snowflake-arctic-embed-s-q" => Ok(EmbeddingModel::SnowflakeArcticEmbedSQ),
		"arctic-m" | "snowflake-arctic-embed-m-q" => Ok(EmbeddingModel::SnowflakeArcticEmbedMQ),
		"minilm" | "all-minilm-l6-v2-q" => Ok(EmbeddingModel::AllMiniLML6V2Q),
		"gemma-300m" | "embeddinggemma-300m-q" => Ok(EmbeddingModel::EmbeddingGemma300MQ),
		_ => {
			if let Some(info) = TextEmbedding::list_supported_models()
				.into_iter()
				.find(|m| m.model_code.eq_ignore_ascii_case(trimmed))
			{
				return Ok(info.model);
			}
			EmbeddingModel::from_str(trimmed).map_err(|_| {
				StoreError::InitError(format!(
					"Unknown embedding model '{}'. Try: bge-small, bge-base, nomic, arctic-s, minilm, gemma-300m, or a full fastembed model code.",
					trimmed
				))
			})
		}
	}
}

pub fn parse_quantization(name: &str) -> Result<(ScalarKind, String), StoreError> {
	match name.trim().to_ascii_lowercase().as_str() {
		"f16" => Ok((ScalarKind::F16, "f16".to_string())),
		"i8" | "int8" => Ok((ScalarKind::I8, "i8".to_string())),
		"f32" => Ok((ScalarKind::F32, "f32".to_string())),
		"bf16" => Ok((ScalarKind::BF16, "bf16".to_string())),
		other => Err(StoreError::InitError(format!(
			"Unsupported vector quantization '{}'. Expected one of: f16, i8, f32, bf16.",
			other
		))),
	}
}

/// Thread-safe wrapper around `fastembed::TextEmbedding` with model-appropriate
/// query/document instruction prefixes.
pub struct Embedder {
	inner: Mutex<TextEmbedding>,
	model: EmbeddingModel,
	model_code: String,
	dimensions: usize,
	cache_dir: Option<PathBuf>,
	max_length: usize,
}

impl Embedder {
	pub fn new(model: EmbeddingModel, cache_dir: Option<PathBuf>, show_progress: bool) -> Result<Self, StoreError> {
		Self::new_with_options(model, cache_dir, show_progress, DEFAULT_MAX_LENGTH, None)
	}

	pub fn new_with_options(
		model: EmbeddingModel,
		cache_dir: Option<PathBuf>,
		show_progress: bool,
		max_length: usize,
		intra_threads: Option<usize>,
	) -> Result<Self, StoreError> {
		let info = TextEmbedding::get_model_info(&model)
			.map_err(|e| StoreError::InitError(format!("Unsupported embedding model {:?}: {}", model, e)))?;
		let dimensions = info.dim;
		let model_code = info.model_code.clone();

		let mut opts = TextInitOptions::new(model.clone())
			.with_show_download_progress(show_progress)
			.with_max_length(max_length);
		if let Some(ref dir) = cache_dir {
			opts = opts.with_cache_dir(dir.clone());
		}
		if let Some(threads) = intra_threads {
			opts = opts.with_intra_threads(threads);
		}

		let embedding = TextEmbedding::try_new(opts)
			.map_err(|e| StoreError::InitError(format!("Failed to initialize embedding model {}: {}", model_code, e)))?;

		Ok(Self {
			inner: Mutex::new(embedding),
			model,
			model_code,
			dimensions,
			cache_dir,
			max_length,
		})
	}

	/// Spawn an additional independent worker session for parallel batch embedding.
	pub fn spawn_worker(&self, max_length: usize, intra_threads: usize) -> Result<Self, StoreError> {
		Self::new_with_options(
			self.model.clone(),
			self.cache_dir.clone(),
			false,
			max_length,
			Some(intra_threads),
		)
	}

	#[allow(dead_code)]
	pub fn max_length(&self) -> usize {
		self.max_length
	}

	pub fn model_code(&self) -> &str {
		&self.model_code
	}

	#[allow(dead_code)]
	pub fn dimensions(&self) -> usize {
		self.dimensions
	}

	pub fn embed_documents(&self, docs: &[String], batch_size: Option<usize>) -> Result<Vec<Vec<f32>>, StoreError> {
		if docs.is_empty() {
			return Ok(Vec::new());
		}

		let prefixed: Vec<String> = match self.document_prefix() {
			Some(prefix) => docs.iter().map(|d| format!("{}{}", prefix, d)).collect(),
			None => docs.to_vec(),
		};

		let mut guard = self
			.inner
			.lock()
			.map_err(|_| StoreError::DbError("Embedder mutex poisoned".to_string()))?;
		guard
			.embed(prefixed, batch_size)
			.map_err(|e| StoreError::DbError(format!("Embedding batch failed: {}", e)))
	}

	pub fn embed_query(&self, query: &str) -> Result<Vec<f32>, StoreError> {
		let input = match self.query_prefix() {
			Some(prefix) => format!("{}{}", prefix, query),
			None => query.to_string(),
		};

		let mut guard = self
			.inner
			.lock()
			.map_err(|_| StoreError::DbError("Embedder mutex poisoned".to_string()))?;
		let mut vecs = guard
			.embed(vec![input], Some(1))
			.map_err(|e| StoreError::DbError(format!("Query embedding failed: {}", e)))?;

		vecs.pop()
			.ok_or_else(|| StoreError::DbError("Embedder returned empty output for query".to_string()))
	}

	fn query_prefix(&self) -> Option<&'static str> {
		match self.model {
			EmbeddingModel::BGESmallENV15
			| EmbeddingModel::BGESmallENV15Q
			| EmbeddingModel::BGEBaseENV15
			| EmbeddingModel::BGEBaseENV15Q
			| EmbeddingModel::BGELargeENV15
			| EmbeddingModel::BGELargeENV15Q
			| EmbeddingModel::SnowflakeArcticEmbedXS
			| EmbeddingModel::SnowflakeArcticEmbedXSQ
			| EmbeddingModel::SnowflakeArcticEmbedS
			| EmbeddingModel::SnowflakeArcticEmbedSQ
			| EmbeddingModel::SnowflakeArcticEmbedM
			| EmbeddingModel::SnowflakeArcticEmbedMQ
			| EmbeddingModel::SnowflakeArcticEmbedMLong
			| EmbeddingModel::SnowflakeArcticEmbedMLongQ
			| EmbeddingModel::SnowflakeArcticEmbedL
			| EmbeddingModel::SnowflakeArcticEmbedLQ => {
				Some("Represent this sentence for searching relevant passages: ")
			}
			EmbeddingModel::NomicEmbedTextV1
			| EmbeddingModel::NomicEmbedTextV15
			| EmbeddingModel::NomicEmbedTextV15Q => Some("search_query: "),
			EmbeddingModel::EmbeddingGemma300M
			| EmbeddingModel::EmbeddingGemma300MQ
			| EmbeddingModel::EmbeddingGemma300MQ4 => Some("task: search result | query: "),
			_ => None,
		}
	}

	fn document_prefix(&self) -> Option<&'static str> {
		match self.model {
			EmbeddingModel::NomicEmbedTextV1
			| EmbeddingModel::NomicEmbedTextV15
			| EmbeddingModel::NomicEmbedTextV15Q => Some("search_document: "),
			EmbeddingModel::EmbeddingGemma300M
			| EmbeddingModel::EmbeddingGemma300MQ
			| EmbeddingModel::EmbeddingGemma300MQ4 => Some("title: none | text: "),
			_ => None,
		}
	}
}

/// Optional lazy cross-encoder reranker for `?rerank=true` search requests.
pub struct Reranker {
	inner: Mutex<Option<TextRerank>>,
	cache_dir: Option<PathBuf>,
}

impl Reranker {
	pub fn lazy(cache_dir: Option<PathBuf>) -> Self {
		Self {
			inner: Mutex::new(None),
			cache_dir,
		}
	}

	/// Rerank `(book_id, doc_text)` candidates against `query`, returning `(book_id, score)` sorted descending.
	pub fn rerank(&self, query: &str, candidates: &[(i64, String)]) -> Result<Vec<(i64, f32)>, StoreError> {
		if candidates.is_empty() {
			return Ok(Vec::new());
		}

		let mut guard = self
			.inner
			.lock()
			.map_err(|_| StoreError::DbError("Reranker mutex poisoned".to_string()))?;

		if guard.is_none() {
			let mut opts =
				RerankInitOptions::new(RerankerModel::JINARerankerV1TurboEn).with_show_download_progress(false);
			if let Some(dir) = &self.cache_dir {
				opts = opts.with_cache_dir(dir.clone());
			}
			let model = TextRerank::try_new(opts)
				.map_err(|e| StoreError::DbError(format!("Failed to initialize reranker: {}", e)))?;
			*guard = Some(model);
		}

		let model = guard.as_mut().unwrap();
		let texts: Vec<&str> = candidates.iter().map(|(_, t)| t.as_str()).collect();
		let results = model
			.rerank(query, texts, false, None)
			.map_err(|e| StoreError::DbError(format!("Reranking failed: {}", e)))?;

		let mut scored: Vec<(i64, f32)> = results
			.into_iter()
			.filter_map(|r| candidates.get(r.index).map(|(id, _)| (*id, r.score)))
			.collect();
		scored.sort_by(|a, b| b.1.total_cmp(&a.1));
		Ok(scored)
	}
}

/// `usearch`-backed HNSW vector index with `mmap` read viewing and book-ID (`i64`) mapping.
pub struct VectorStore {
	index: Index,
	dimensions: usize,
}

impl VectorStore {
	pub fn create(dimensions: usize, quantization: ScalarKind, initial_capacity: usize) -> Result<Self, StoreError> {
		let options = IndexOptions {
			dimensions,
			metric: MetricKind::Cos,
			quantization,
			connectivity: 16,
			expansion_add: 128,
			expansion_search: 64,
			multi: false,
		};

		let index = Index::new(&options)
			.map_err(|e| StoreError::InitError(format!("Failed to create usearch index: {}", e)))?;

		let reserve_cap = initial_capacity.max(64);
		index
			.reserve(reserve_cap)
			.map_err(|e| StoreError::InitError(format!("Failed to reserve usearch capacity: {}", e)))?;

		Ok(Self { index, dimensions })
	}

	/// Open an existing `vectors.usearch` via memory-mapped `view()` if present in `db_dir`.
	/// Returns `Ok(None)` if no vector index exists in `db_dir`.
	pub fn open_view(db_dir: &Path) -> Result<Option<(Self, VectorMeta)>, StoreError> {
		let index_path = db_dir.join(VECTORS_INDEX_FILE);
		let meta_path = db_dir.join(VECTORS_META_FILE);

		if !index_path.exists() || !meta_path.exists() {
			return Ok(None);
		}

		let meta_raw = fs::read_to_string(&meta_path)
			.map_err(|e| StoreError::InitError(format!("Failed to read {}: {}", meta_path.display(), e)))?;
		let meta: VectorMeta = serde_json::from_str(&meta_raw)
			.map_err(|e| StoreError::InitError(format!("Invalid {}: {}", meta_path.display(), e)))?;

		let path_str = index_path
			.to_str()
			.ok_or_else(|| StoreError::InitError("Non-UTF8 vector index path".to_string()))?;

		let index = Index::restore_view(path_str)
			.map_err(|e| StoreError::InitError(format!("Failed to mmap-view {}: {}", path_str, e)))?;

		let dimensions = index.dimensions();
		if dimensions != meta.dimensions {
			return Err(StoreError::InitError(format!(
				"Vector dimension mismatch: index has {}, meta has {}",
				dimensions, meta.dimensions
			)));
		}

		Ok(Some((Self { index, dimensions }, meta)))
	}

	/// Open an existing `vectors.usearch` in writable mode (`Index::restore`) for resuming/updating.
	pub fn open_writable(db_dir: &Path) -> Result<Option<(Self, VectorMeta)>, StoreError> {
		let index_path = db_dir.join(VECTORS_INDEX_FILE);
		let meta_path = db_dir.join(VECTORS_META_FILE);

		if !index_path.exists() || !meta_path.exists() {
			return Ok(None);
		}

		let meta_raw = fs::read_to_string(&meta_path)
			.map_err(|e| StoreError::InitError(format!("Failed to read {}: {}", meta_path.display(), e)))?;
		let meta: VectorMeta = serde_json::from_str(&meta_raw)
			.map_err(|e| StoreError::InitError(format!("Invalid {}: {}", meta_path.display(), e)))?;

		let path_str = index_path
			.to_str()
			.ok_or_else(|| StoreError::InitError("Non-UTF8 vector index path".to_string()))?;

		let index = Index::restore(path_str)
			.map_err(|e| StoreError::InitError(format!("Failed to load writable {}: {}", path_str, e)))?;

		let dimensions = index.dimensions();
		if dimensions != meta.dimensions {
			return Err(StoreError::InitError(format!(
				"Vector dimension mismatch: index has {}, meta has {}",
				dimensions, meta.dimensions
			)));
		}

		Ok(Some((Self { index, dimensions }, meta)))
	}

	pub fn contains(&self, book_id: i64) -> bool {
		self.index.contains(book_id as u64)
	}

	#[allow(dead_code)]
	pub fn dimensions(&self) -> usize {
		self.dimensions
	}

	pub fn len(&self) -> usize {
		self.index.size()
	}

	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}

	pub fn add(&self, book_id: i64, vector: &[f32]) -> Result<(), StoreError> {
		if vector.len() != self.dimensions {
			return Err(StoreError::DbError(format!(
				"Vector dimension mismatch: expected {}, got {}",
				self.dimensions,
				vector.len()
			)));
		}

		if self.index.size() >= self.index.capacity() {
			let next_cap = (self.index.capacity().max(64)) * 2;
			self.index
				.reserve(next_cap)
				.map_err(|e| StoreError::DbError(format!("Failed to grow usearch index: {}", e)))?;
		}

		self.index
			.add(book_id as u64, vector)
			.map_err(|e| StoreError::DbError(format!("Failed to insert vector for book {}: {}", book_id, e)))
	}

	pub fn save(&self, db_dir: &Path, model_code: &str, quantization: &str) -> Result<VectorMeta, StoreError> {
		let index_path = db_dir.join(VECTORS_INDEX_FILE);
		let index_tmp_path = db_dir.join(format!("{}.tmp", VECTORS_INDEX_FILE));
		let meta_path = db_dir.join(VECTORS_META_FILE);
		let meta_tmp_path = db_dir.join(format!("{}.tmp", VECTORS_META_FILE));

		let tmp_str = index_tmp_path
			.to_str()
			.ok_or_else(|| StoreError::DbError("Non-UTF8 vector index path".to_string()))?;

		self.index
			.save(tmp_str)
			.map_err(|e| StoreError::DbError(format!("Failed to save {}: {}", tmp_str, e)))?;

		let meta = VectorMeta {
			version: 1,
			model_code: model_code.to_string(),
			dimensions: self.dimensions,
			quantization: quantization.to_string(),
			count: self.index.size(),
		};

		let json = serde_json::to_string_pretty(&meta)
			.map_err(|e| StoreError::DbError(format!("Failed to serialize vector metadata: {}", e)))?;
		fs::write(&meta_tmp_path, json)
			.map_err(|e| StoreError::DbError(format!("Failed to write {}: {}", meta_tmp_path.display(), e)))?;

		// Atomic rename into place so an interrupted save/checkpoint never corrupts the on-disk index.
		fs::rename(&index_tmp_path, &index_path).map_err(|e| {
			StoreError::DbError(format!(
				"Failed to rename {} to {}: {}",
				index_tmp_path.display(),
				index_path.display(),
				e
			))
		})?;
		fs::rename(&meta_tmp_path, &meta_path).map_err(|e| {
			StoreError::DbError(format!(
				"Failed to rename {} to {}: {}",
				meta_tmp_path.display(),
				meta_path.display(),
				e
			))
		})?;

		Ok(meta)
	}

	/// Search for the `k` nearest books, returning `(book_id, cosine_similarity)` sorted descending.
	pub fn search(&self, query_vec: &[f32], k: usize) -> Result<Vec<(i64, f32)>, StoreError> {
		if k == 0 || self.is_empty() {
			return Ok(Vec::new());
		}

		let effective_k = k.min(self.len());
		let matches = self
			.index
			.search(query_vec, effective_k)
			.map_err(|e| StoreError::DbError(format!("USearch query failed: {}", e)))?;

		let mut out: Vec<(i64, f32)> = matches
			.keys
			.into_iter()
			.zip(matches.distances)
			.map(|(key, dist)| (key as i64, 1.0 - dist))
			.collect();
		out.sort_by(|a, b| b.1.total_cmp(&a.1));
		Ok(out)
	}

	/// Retrieve the stored vector for a given `book_id`.
	pub fn get_vector(&self, book_id: i64) -> Result<Option<Vec<f32>>, StoreError> {
		let mut buf = vec![0.0f32; self.dimensions];
		let found = self
			.index
			.get(book_id as u64, &mut buf)
			.map_err(|e| StoreError::DbError(format!("USearch get failed for book {}: {}", book_id, e)))?;
		if found == 0 {
			Ok(None)
		} else {
			Ok(Some(buf))
		}
	}

	/// Find the `k` books most semantically similar to `book_id` (excluding itself).
	pub fn similar_to_book(&self, book_id: i64, k: usize) -> Result<Vec<(i64, f32)>, StoreError> {
		let Some(vec) = self.get_vector(book_id)? else {
			return Ok(Vec::new());
		};
		let mut results = self.search(&vec, k.saturating_add(1))?;
		results.retain(|(id, _)| *id != book_id);
		results.truncate(k);
		Ok(results)
	}
}

/// Build (or resume/update) `vectors.usearch` + `vectors.meta.json` by streaming all books
/// from an existing Tantivy index, logging per-1,000-book averages and ETA and checkpointing periodically.
pub fn build_vector_index_from_tantivy(
	db_dir: &Path,
	reader: &TantivyReader,
	embedder: &Embedder,
	opts: &EmbedOptions,
) -> Result<(VectorMeta, StageSummary), StoreError> {
	let total_docs = reader.num_docs() as usize;
	let batch_size = opts.batch_size.max(1);

	let (store, resumed_count) = if opts.resume {
		match VectorStore::open_writable(db_dir)? {
			Some((existing, existing_meta)) => {
				if existing_meta.model_code != embedder.model_code()
					|| existing_meta.dimensions != embedder.dimensions()
				{
					return Err(StoreError::InitError(format!(
						"Cannot resume: existing vectors use {} ({} dims), requested {} ({} dims). Omit --resume to rebuild.",
						existing_meta.model_code,
						existing_meta.dimensions,
						embedder.model_code(),
						embedder.dimensions()
					)));
				}
				let existing_len = existing.len();
				println!(
					"Resuming vector index from {} existing vectors ({}, {} dims)...",
					existing_len, existing_meta.model_code, existing_meta.dimensions
				);
				(existing, existing_len)
			}
			None => (
				VectorStore::create(embedder.dimensions(), opts.quantization, total_docs)?,
				0,
			),
		}
	} else {
		(
			VectorStore::create(embedder.dimensions(), opts.quantization, total_docs)?,
			0,
		)
	};

	let remaining_est = total_docs.saturating_sub(resumed_count);
	let start = Instant::now();
	let mut progress = ProgressReporter::new("embed", "infer", remaining_est, opts.log_every);

	// Choose worker pool size: only spin up multiple ONNX sessions when there are enough
	// books to amortize session startup (~50-100ms per worker).
	let worker_count = if remaining_est < batch_size * 2 {
		1
	} else {
		opts.workers.max(1)
	};
	let threads_per_worker = intra_threads_per_worker(worker_count);

	println!(
		"Embedding up to {} books using {} ({} dims, {}, max_len {}, batch {}, workers {}x{}t, checkpoint every {})...",
		remaining_est,
		embedder.model_code(),
		embedder.dimensions(),
		opts.quantization_label,
		opts.max_length,
		batch_size,
		worker_count,
		threads_per_worker,
		opts.checkpoint_every
	);

	// Spawn independent ONNX sessions when worker_count > 1 so micro-batches run in parallel
	// with zero lock contention across physical CPU cores.
	let worker_pool: Vec<Embedder> = if worker_count > 1 {
		let mut pool = Vec::with_capacity(worker_count);
		for _ in 0..worker_count {
			pool.push(embedder.spawn_worker(opts.max_length, threads_per_worker)?);
		}
		pool
	} else {
		Vec::new()
	};

	// Buffer a larger macro-batch, sort by text length to eliminate padding waste,
	// and dispatch micro-batches of `batch_size` across the worker pool.
	let macro_batch_size = if opts.log_every > 0 {
		opts.log_every.min(2048).max(batch_size * worker_count)
	} else {
		(batch_size * worker_count * 4).clamp(512, 2048)
	};

	let mut pending: Vec<(i64, String)> = Vec::with_capacity(macro_batch_size);
	let mut newly_embedded: usize = 0;
	let mut skipped_existing: usize = 0;
	let mut since_checkpoint: usize = 0;

	let flush_macro = |items: &mut Vec<(i64, String)>,
	                   done: &mut usize,
	                   since_ckpt: &mut usize,
	                   prog: &mut ProgressReporter|
	 -> Result<(), StoreError> {
		if items.is_empty() {
			return Ok(());
		}

		// Length-sort so short titles/blurbs batch together instead of padding to max_length.
		items.sort_unstable_by_key(|(_, text)| text.len());

		let infer_start = Instant::now();
		let embedded_pairs: Vec<(i64, Vec<f32>)> = if worker_pool.len() > 1 {
			let chunks: Vec<&[(i64, String)]> = items.chunks(batch_size).collect();
			let next_chunk = std::sync::atomic::AtomicUsize::new(0);
			let first_err: Mutex<Option<StoreError>> = Mutex::new(None);

			let per_worker_results: Vec<Vec<(i64, Vec<f32>)>> = std::thread::scope(|scope| {
				let mut handles = Vec::with_capacity(worker_pool.len());
				for worker in &worker_pool {
					let chunks_ref = &chunks;
					let next_ref = &next_chunk;
					let err_ref = &first_err;
					handles.push(scope.spawn(move || {
						let mut local_out = Vec::new();
						loop {
							if err_ref.lock().unwrap().is_some() {
								break;
							}
							let idx = next_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
							if idx >= chunks_ref.len() {
								break;
							}
							let chunk = chunks_ref[idx];
							let texts: Vec<String> = chunk.iter().map(|(_, t)| t.clone()).collect();
							match worker.embed_documents(&texts, Some(texts.len())) {
								Ok(vecs) => {
									for ((id, _), v) in chunk.iter().zip(vecs.into_iter()) {
										local_out.push((*id, v));
									}
								}
								Err(e) => {
									let mut guard = err_ref.lock().unwrap();
									if guard.is_none() {
										*guard = Some(e);
									}
									break;
								}
							}
						}
						local_out
					}));
				}
				handles.into_iter().map(|h| h.join().unwrap()).collect()
			});

			if let Some(e) = first_err.into_inner().unwrap() {
				return Err(e);
			}
			per_worker_results.into_iter().flatten().collect()
		} else {
			let mut out = Vec::with_capacity(items.len());
			for chunk in items.chunks(batch_size) {
				let texts: Vec<String> = chunk.iter().map(|(_, t)| t.clone()).collect();
				let vecs = embedder.embed_documents(&texts, Some(texts.len()))?;
				for ((id, _), v) in chunk.iter().zip(vecs.into_iter()) {
					out.push((*id, v));
				}
			}
			out
		};
		let infer_elapsed = infer_start.elapsed();

		let count = embedded_pairs.len();
		for (book_id, vec) in embedded_pairs {
			store.add(book_id, &vec)?;
		}
		*done += count;
		*since_ckpt += count;
		items.clear();

		let mut note: Option<String> = None;
		if opts.checkpoint_every > 0 && *since_ckpt >= opts.checkpoint_every {
			let ckpt_meta = store.save(db_dir, embedder.model_code(), &opts.quantization_label)?;
			*since_ckpt = 0;
			note = Some(format!("checkpoint saved ({} total)", ckpt_meta.count));
		}

		prog.record(*done, infer_elapsed, note.as_deref());
		Ok(())
	};

	reader.for_each_book(|bm| {
		if opts.resume && store.contains(bm.id) {
			skipped_existing += 1;
			return Ok(());
		}
		let text = bm.canonical_embedding_text();
		if !text.is_empty() {
			pending.push((bm.id, text));
			if pending.len() >= macro_batch_size {
				flush_macro(&mut pending, &mut newly_embedded, &mut since_checkpoint, &mut progress)?;
			}
		}
		Ok(())
	})?;

	flush_macro(&mut pending, &mut newly_embedded, &mut since_checkpoint, &mut progress)?;

	let meta = store.save(db_dir, embedder.model_code(), &opts.quantization_label)?;
	let summary = progress.finish(newly_embedded);
	let elapsed = start.elapsed().as_secs_f64().max(1e-6);
	println!(
		"Saved {} total vectors (embedded {}, skipped {}) to {} in {:.2}s ({:.1} books/s, avg {:.2} ms/book).",
		meta.count,
		newly_embedded,
		skipped_existing,
		db_dir.join(VECTORS_INDEX_FILE).display(),
		elapsed,
		summary.rate_per_sec(),
		summary.avg_wall_ms(),
	);
	Ok((meta, summary))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_parse_embedding_model_roundtrips_model_code() {
		let default_model = parse_embedding_model(DEFAULT_EMBED_MODEL).expect("parse default alias");
		let info = TextEmbedding::get_model_info(&default_model).expect("model info");
		let roundtripped = parse_embedding_model(&info.model_code).expect("parse stored model_code");
		assert_eq!(default_model, roundtripped);
	}
}
