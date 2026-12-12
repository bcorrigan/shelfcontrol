use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::error::{ClientError, StoreError};
use crate::search_result::SearchResult;
use crate::sqlite::Sqlite;
use crate::ttvy::TantivyReader;
use crate::vectors::{Embedder, Reranker, VectorMeta, VectorStore};
use crate::BookMetadata;

const RRF_K: f32 = 60.0;
const RRF_LEXICAL_WEIGHT: f32 = 1.0;
const RRF_SEMANTIC_WEIGHT: f32 = 1.2;
const RERANK_TOP_K: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
	Lexical,
	Semantic,
	Hybrid,
}

impl SearchMode {
	pub fn parse(raw: &str) -> Result<Self, ClientError> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"lexical" | "bm25" => Ok(Self::Lexical),
			"semantic" | "vector" => Ok(Self::Semantic),
			"hybrid" => Ok(Self::Hybrid),
			other => Err(ClientError {
				name: "Invalid search mode".to_string(),
				msg: format!(
					"Unsupported mode '{}'. Expected one of: lexical, semantic, hybrid.",
					other
				),
			}),
		}
	}
}

pub struct SemanticBackend {
	pub store: VectorStore,
	pub embedder: Embedder,
	#[allow(dead_code)]
	pub meta: VectorMeta,
	pub reranker: Reranker,
}

impl SemanticBackend {
	pub fn new(store: VectorStore, embedder: Embedder, meta: VectorMeta, cache_dir: Option<PathBuf>) -> Self {
		Self {
			store,
			embedder,
			meta,
			reranker: Reranker::lazy(cache_dir),
		}
	}
}

pub struct SearchEngine {
	pub reader: TantivyReader,
	pub semantic: Option<SemanticBackend>,
}

impl SearchEngine {
	pub fn new(reader: TantivyReader, semantic: Option<SemanticBackend>) -> Self {
		Self { reader, semantic }
	}

	pub fn default_mode(&self) -> SearchMode {
		if self.semantic.is_some() {
			SearchMode::Hybrid
		} else {
			SearchMode::Lexical
		}
	}

	pub fn search(
		&self,
		query: &str,
		start: usize,
		limit: usize,
		mode: Option<SearchMode>,
		rerank: bool,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		self.search_filtered(query, start, limit, mode, rerank, None)
	}

	pub fn search_filtered(
		&self,
		query: &str,
		start: usize,
		limit: usize,
		mode: Option<SearchMode>,
		rerank: bool,
		allowed_ids: Option<&HashSet<i64>>,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		if let Some(allowed) = allowed_ids {
			if allowed.is_empty() {
				return Ok(SearchResult {
					count: 0,
					start,
					query: Some(query.to_string()),
					payload: Vec::new(),
				});
			}
		}

		let requested_mode = mode.unwrap_or_else(|| self.default_mode());

		// Explicit structured Tantivy queries (field filters, wildcards, boolean prefixes)
		// should stay exact lexical queries unless the caller explicitly asked for semantic-only.
		let effective_mode = if requested_mode == SearchMode::Hybrid && looks_like_structured_query(query) {
			SearchMode::Lexical
		} else {
			requested_mode
		};

		match effective_mode {
			SearchMode::Lexical => match allowed_ids {
				None => self.reader.search(query, start, limit),
				Some(allowed) => self.search_lexical_filtered(query, start, limit, allowed),
			},
			SearchMode::Semantic => self.search_semantic(query, start, limit, rerank, allowed_ids),
			SearchMode::Hybrid => self.search_hybrid(query, start, limit, rerank, allowed_ids),
		}
	}

	fn search_lexical_filtered(
		&self,
		query: &str,
		start: usize,
		limit: usize,
		allowed: &HashSet<i64>,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		let pool_size = candidate_pool_size(start, limit, false).max(allowed.len().min(2000));
		let (lex_hits, _) = self.reader.search_ids(query, pool_size)?;
		let filtered: Vec<(i64, f32)> = lex_hits
			.into_iter()
			.filter(|(id, _)| allowed.contains(id))
			.collect();
		let total = filtered.len();
		self.hydrate_and_optionally_rerank(query, filtered, total, start, limit, false)
	}

	fn search_semantic(
		&self,
		query: &str,
		start: usize,
		limit: usize,
		rerank: bool,
		allowed_ids: Option<&HashSet<i64>>,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		let Some(sem) = &self.semantic else {
			return Err(StoreError::ClientError(ClientError {
				name: "Semantic search unavailable".to_string(),
				msg: "No vector index is loaded. Run `shelfcontrol embed` or `shelfcontrol index --embed` first."
					.to_string(),
			}));
		};

		let base_pool = candidate_pool_size(start, limit, rerank);
		let pool_size = if allowed_ids.is_some() {
			(base_pool * 4).min(sem.store.len())
		} else {
			base_pool.min(sem.store.len())
		};
		let query_vec = sem.embedder.embed_query(query)?;
		let mut ranked_ids = sem.store.search(&query_vec, pool_size)?;
		if let Some(allowed) = allowed_ids {
			ranked_ids.retain(|(id, _)| allowed.contains(id));
		}
		let total = ranked_ids.len();

		self.hydrate_and_optionally_rerank(query, ranked_ids, total, start, limit, rerank)
	}

	fn search_hybrid(
		&self,
		query: &str,
		start: usize,
		limit: usize,
		rerank: bool,
		allowed_ids: Option<&HashSet<i64>>,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		let Some(sem) = &self.semantic else {
			return match allowed_ids {
				None => self.reader.search(query, start, limit),
				Some(allowed) => self.search_lexical_filtered(query, start, limit, allowed),
			};
		};

		let base_pool = candidate_pool_size(start, limit, rerank);
		let pool_size = if allowed_ids.is_some() { base_pool * 4 } else { base_pool };

		// Natural language queries may include punctuation like "?" or "'" that Tantivy's
		// strict parser rejects; in hybrid mode, gracefully fall back to semantic-only if so.
		let (mut lex_hits, lex_total) = match self.reader.search_ids(query, pool_size) {
			Ok(res) => res,
			Err(StoreError::ClientError(_)) => (Vec::new(), 0),
			Err(e) => return Err(e),
		};

		let query_vec = sem.embedder.embed_query(query)?;
		let mut sem_hits = sem.store.search(&query_vec, pool_size.min(sem.store.len()))?;

		if let Some(allowed) = allowed_ids {
			lex_hits.retain(|(id, _)| allowed.contains(id));
			sem_hits.retain(|(id, _)| allowed.contains(id));
		}

		let fused = reciprocal_rank_fusion(&lex_hits, &sem_hits);
		let total = if allowed_ids.is_some() {
			fused.len()
		} else {
			fused.len().max(lex_total)
		};

		self.hydrate_and_optionally_rerank(query, fused, total, start, limit, rerank)
	}

	fn hydrate_and_optionally_rerank(
		&self,
		query: &str,
		ranked: Vec<(i64, f32)>,
		total_count: usize,
		start: usize,
		limit: usize,
		rerank: bool,
	) -> Result<SearchResult<BookMetadata>, StoreError> {
		if rerank {
			if let Some(sem) = &self.semantic {
				let top_n = (start + limit).max(RERANK_TOP_K).min(ranked.len());
				let top_ids: Vec<i64> = ranked.iter().take(top_n).map(|(id, _)| *id).collect();
				let mut books_map = self.reader.get_books(&top_ids)?;

				let candidates: Vec<(i64, String)> = top_ids
					.iter()
					.filter_map(|id| books_map.get(id).map(|bm| (*id, bm.canonical_embedding_text())))
					.collect();

				let reranked = sem.reranker.rerank(query, &candidates)?;
				let payload: Vec<BookMetadata> = reranked
					.into_iter()
					.skip(start)
					.take(limit)
					.filter_map(|(id, _)| books_map.remove(&id))
					.collect();

				return Ok(SearchResult {
					count: total_count,
					start,
					query: Some(query.to_string()),
					payload,
				});
			}
		}

		let page_ids: Vec<i64> = ranked.into_iter().skip(start).take(limit).map(|(id, _)| id).collect();
		let mut books_map = self.reader.get_books(&page_ids)?;
		let payload: Vec<BookMetadata> = page_ids
			.into_iter()
			.filter_map(|id| books_map.remove(&id))
			.collect();

		Ok(SearchResult {
			count: total_count,
			start,
			query: Some(query.to_string()),
			payload,
		})
	}

	pub fn hydrate_auto_tags(sqlite: &Sqlite, books: &mut [BookMetadata]) {
		let ids: Vec<i64> = books.iter().map(|b| b.id).collect();
		if let Ok(mut tag_map) = sqlite.get_auto_tags_for_books(&ids) {
			for bm in books.iter_mut() {
				if let Some(tags) = tag_map.remove(&bm.id) {
					if !tags.is_empty() {
						bm.auto_tags = Some(tags);
					}
				}
			}
		}
	}
}

fn candidate_pool_size(start: usize, limit: usize, rerank: bool) -> usize {
	let base = (start + limit).saturating_mul(3).max(50);
	let with_rerank = if rerank { base.max(RERANK_TOP_K) } else { base };
	with_rerank.min(500)
}

/// Detect explicit Tantivy query syntax so structured queries stay purely lexical in `hybrid` mode.
pub fn looks_like_structured_query(query: &str) -> bool {
	let q = query.trim();
	if q.is_empty() || q == "*" {
		return true;
	}
	for field in [
		"creator:",
		"title:",
		"description:",
		"publisher:",
		"tags:",
		"id:",
		"pubdate:",
	] {
		if q.contains(field) {
			return true;
		}
	}
	false
}

/// Fuse lexical and semantic ranked lists with Reciprocal Rank Fusion (RRF).
pub fn reciprocal_rank_fusion(lex_hits: &[(i64, f32)], sem_hits: &[(i64, f32)]) -> Vec<(i64, f32)> {
	let mut scores: HashMap<i64, f32> = HashMap::with_capacity(lex_hits.len() + sem_hits.len());

	for (rank, &(book_id, _)) in lex_hits.iter().enumerate() {
		let rrf = RRF_LEXICAL_WEIGHT / (RRF_K + (rank as f32) + 1.0);
		*scores.entry(book_id).or_insert(0.0) += rrf;
	}

	for (rank, &(book_id, _)) in sem_hits.iter().enumerate() {
		let rrf = RRF_SEMANTIC_WEIGHT / (RRF_K + (rank as f32) + 1.0);
		*scores.entry(book_id).or_insert(0.0) += rrf;
	}

	let mut fused: Vec<(i64, f32)> = scores.into_iter().collect();
	fused.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
	fused
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_rrf_boosts_items_in_both_lists() {
		let lex = vec![(1, 10.0), (2, 8.0), (3, 5.0)];
		let sem = vec![(4, 0.95), (2, 0.90), (1, 0.85)];
		let fused = reciprocal_rank_fusion(&lex, &sem);

		// Book 1 (rank 1 lex + rank 3 sem) and Book 2 (rank 2 lex + rank 2 sem)
		// should both outrank single-list-only Book 4 and Book 3.
		assert!(fused[0].0 == 1 || fused[0].0 == 2);
		assert!(fused[1].0 == 1 || fused[1].0 == 2);
		assert_eq!(fused[2].0, 4);
		assert_eq!(fused[3].0, 3);
	}

	#[test]
	fn test_structured_query_detection() {
		assert!(looks_like_structured_query("*"));
		assert!(looks_like_structured_query("creator:\"Thomas de Quincey\""));
		assert!(looks_like_structured_query("tags:/fiction/sci-fi"));
		assert!(!looks_like_structured_query("natural selection and evolution of species"));
		assert!(!looks_like_structured_query("opium addiction memoir in London"));
	}
}
