use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use serde::Serialize;
use usearch::ScalarKind;

use crate::error::StoreError;
use crate::progress::{ProgressReporter, StageSummary, DEFAULT_LOG_EVERY};
use crate::search::SearchEngine;
use crate::sqlite::Sqlite;
use crate::tagger::AssignedTag;
use crate::ttvy::TantivyReader;
use crate::vectors::VectorStore;
use crate::BookMetadata;

#[derive(Debug, Clone)]
pub struct GraphConfig {
	pub similar_books_k: usize,
	pub similar_authors_k: usize,
	pub min_book_similarity: f32,
	pub min_author_similarity: f32,
}

impl Default for GraphConfig {
	fn default() -> Self {
		Self {
			similar_books_k: 15,
			similar_authors_k: 10,
			min_book_similarity: 0.45,
			min_author_similarity: 0.45,
		}
	}
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphBuildStats {
	pub book_nodes: usize,
	pub book_similar_edges: usize,
	pub tag_cooccurrence_edges: usize,
	pub author_similar_edges: usize,
}

#[derive(Debug, Serialize)]
pub struct ScoredBook {
	pub score: f32,
	pub book: BookMetadata,
}

#[derive(Debug, Serialize)]
pub struct SimilarBooksResponse {
	#[serde(with = "crate::string")]
	pub book_id: i64,
	pub count: usize,
	pub payload: Vec<ScoredBook>,
}

#[derive(Debug, Serialize)]
pub struct RelatedTagItem {
	pub tag: String,
	pub count: u32,
	pub pmi: f32,
}

#[derive(Debug, Serialize)]
pub struct SimilarAuthorItem {
	pub author: String,
	pub score: f32,
}

#[derive(Debug, Serialize)]
pub struct GraphEdge {
	pub from: String,
	pub to: String,
	pub kind: String,
	pub weight: f32,
}

#[derive(Debug, Serialize)]
pub struct BookEgoGraph {
	pub center: BookMetadata,
	pub similar_books: Vec<ScoredBook>,
	pub tags: Vec<AssignedTag>,
	pub related_tags: Vec<RelatedTagItem>,
	pub similar_authors: Vec<SimilarAuthorItem>,
	pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Serialize)]
pub struct PathEdge {
	#[serde(with = "crate::string")]
	pub from: i64,
	#[serde(with = "crate::string")]
	pub to: i64,
	pub reason: String,
	pub weight: f32,
}

#[derive(Debug, Serialize)]
pub struct GraphPathResponse {
	#[serde(with = "crate::string")]
	pub from: i64,
	#[serde(with = "crate::string")]
	pub to: i64,
	pub found: bool,
	pub hops: usize,
	pub nodes: Vec<BookMetadata>,
	pub edges: Vec<PathEdge>,
}

#[derive(Debug, Serialize)]
pub struct RelatedTagsResponse {
	pub tag: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub with_tag: Option<String>,
	pub related_tags: Vec<RelatedTagItem>,
	pub sample_books: Vec<ScoredBook>,
}

#[derive(Debug, Serialize)]
pub struct SimilarAuthorsResponse {
	pub author: String,
	pub count: usize,
	pub similar_authors: Vec<SimilarAuthorItem>,
}

/// Materialise the lightweight Book Similarity & Discovery Graph into SQLite using
/// the Tantivy index, `usearch` vector store, and (if present) SQLite `book_auto_tags`.
pub fn build_graph_from_index(
	reader: &TantivyReader,
	vector_store: &VectorStore,
	sqlite: &Sqlite,
	cfg: &GraphConfig,
) -> Result<(GraphBuildStats, StageSummary), StoreError> {
	let start = Instant::now();
	let total = reader.num_docs() as usize;
	let dims = vector_store.dimensions();
	let mut progress = ProgressReporter::new("graph", "knn", total, DEFAULT_LOG_EVERY);

	println!(
		"Building book discovery graph for {} books (k_books={}, k_authors={})...",
		total, cfg.similar_books_k, cfg.similar_authors_k
	);

	let mut nodes: Vec<(i64, Option<String>, Option<String>)> = Vec::with_capacity(total);
	let mut book_edges: Vec<(i64, i64, f32)> = Vec::with_capacity(total * cfg.similar_books_k.min(16));
	let mut author_accum: HashMap<String, (Vec<f32>, usize)> = HashMap::new();

	let mut processed = 0usize;
	reader.for_each_book(|bm| {
		nodes.push((bm.id, bm.creator.clone(), bm.publisher.clone()));

		let knn_start = Instant::now();
		if let Some(vec) = vector_store.get_vector(bm.id)? {
			if let Some(creator) = bm.creator.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
				let norm = l2_normalize(vec.clone());
				let entry = author_accum
					.entry(creator.to_string())
					.or_insert_with(|| (vec![0.0f32; dims], 0));
				for (acc, &val) in entry.0.iter_mut().zip(norm.iter()) {
					*acc += val;
				}
				entry.1 += 1;
			}

			let neighbors = vector_store.similar_to_book(bm.id, cfg.similar_books_k)?;
			for (nbr_id, sim) in neighbors {
				if sim >= cfg.min_book_similarity {
					book_edges.push((bm.id, nbr_id, sim));
				}
			}
		}
		let knn_elapsed = knn_start.elapsed();

		processed += 1;
		progress.record(processed, knn_elapsed, None);
		Ok(())
	})?;

	// Build author-to-author semantic similarity from mean-pooled author centroids.
	let author_edges = compute_similar_authors(&author_accum, dims, cfg)?;

	// Compute fine-grained tag co-occurrence (count + PMI) from book_auto_tags.
	let book_tags = sqlite
		.get_all_book_auto_tags()
		.map_err(|e| StoreError::DbError(format!("Failed reading book_auto_tags: {}", e)))?;
	let tag_edges = compute_tag_cooccurrence(&book_tags);

	sqlite
		.replace_graph_data(&nodes, &book_edges, &tag_edges, &author_edges)
		.map_err(|e| StoreError::DbError(format!("Failed saving graph tables: {}", e)))?;

	let summary = progress.finish(processed);
	let stats = GraphBuildStats {
		book_nodes: nodes.len(),
		book_similar_edges: book_edges.len(),
		tag_cooccurrence_edges: tag_edges.len(),
		author_similar_edges: author_edges.len(),
	};

	println!(
		"Graph built in {:.2}s (avg {:.2} ms/book): {} book nodes, {} book-similarity edges, {} author-similarity edges, {} tag-cooccurrence edges.",
		start.elapsed().as_secs_f64(),
		summary.avg_wall_ms(),
		stats.book_nodes,
		stats.book_similar_edges,
		stats.author_similar_edges,
		stats.tag_cooccurrence_edges
	);

	Ok((stats, summary))
}

fn compute_similar_authors(
	author_accum: &HashMap<String, (Vec<f32>, usize)>,
	dims: usize,
	cfg: &GraphConfig,
) -> Result<Vec<(String, String, f32)>, StoreError> {
	if author_accum.len() < 2 || cfg.similar_authors_k == 0 {
		return Ok(Vec::new());
	}

	let authors: Vec<(String, Vec<f32>)> = author_accum
		.iter()
		.map(|(name, (sum_vec, count))| {
			let denom = (*count).max(1) as f32;
			let centroid = l2_normalize(sum_vec.iter().map(|v| v / denom).collect());
			(name.clone(), centroid)
		})
		.collect();

	let author_store = VectorStore::create(dims, ScalarKind::F32, authors.len())?;
	for (idx, (_, centroid)) in authors.iter().enumerate() {
		author_store.add(idx as i64, centroid)?;
	}

	let mut edges = Vec::with_capacity(authors.len() * cfg.similar_authors_k.min(10));
	for (idx, (author_a, _)) in authors.iter().enumerate() {
		let neighbors = author_store.similar_to_book(idx as i64, cfg.similar_authors_k)?;
		for (nbr_idx, sim) in neighbors {
			if sim >= cfg.min_author_similarity {
				if let Some((author_b, _)) = authors.get(nbr_idx as usize) {
					edges.push((author_a.clone(), author_b.clone(), sim));
				}
			}
		}
	}

	Ok(edges)
}

fn compute_tag_cooccurrence(book_tags: &HashMap<i64, Vec<String>>) -> Vec<(String, String, u32, f32)> {
	let total_books = book_tags.len() as f64;
	if total_books < 1.0 {
		return Vec::new();
	}

	let mut single_counts: HashMap<&str, u32> = HashMap::new();
	let mut pair_counts: HashMap<(&str, &str), u32> = HashMap::new();

	for tags in book_tags.values() {
		let unique: Vec<&str> = {
			let mut s: Vec<&str> = tags.iter().map(String::as_str).collect();
			s.sort_unstable();
			s.dedup();
			s
		};

		for &t in &unique {
			*single_counts.entry(t).or_insert(0) += 1;
		}
		for i in 0..unique.len() {
			for j in (i + 1)..unique.len() {
				*pair_counts.entry((unique[i], unique[j])).or_insert(0) += 1;
			}
		}
	}

	let mut edges = Vec::with_capacity(pair_counts.len() * 2);
	for ((a, b), count) in pair_counts {
		let p_ab = count as f64 / total_books;
		let p_a = single_counts[a] as f64 / total_books;
		let p_b = single_counts[b] as f64 / total_books;
		let pmi = (p_ab / (p_a * p_b).max(1e-12)).ln() as f32;
		edges.push((a.to_string(), b.to_string(), count, pmi));
		edges.push((b.to_string(), a.to_string(), count, pmi));
	}
	edges
}

/// Find similar books to `book_id`, using the precomputed SQLite graph when available
/// and falling back to live `usearch` ANN lookup otherwise.
pub fn similar_books(
	engine: &SearchEngine,
	sqlite: &Sqlite,
	book_id: i64,
	limit: usize,
	exclude_same_author: bool,
) -> Result<SimilarBooksResponse, StoreError> {
	let fetch_k = if exclude_same_author {
		limit.saturating_mul(3).max(20)
	} else {
		limit
	};

	let mut raw_neighbors = sqlite
		.get_similar_books_from_graph(book_id, fetch_k)
		.map_err(|e| StoreError::DbError(format!("Graph similarity lookup failed: {}", e)))?;

	if raw_neighbors.is_empty() {
		if let Some(sem) = &engine.semantic {
			raw_neighbors = sem.store.similar_to_book(book_id, fetch_k)?;
		}
	}

	let center_creator = if exclude_same_author {
		match sqlite.get_book_creator(book_id).ok().flatten() {
			Some(c) => Some(c),
			None => engine.reader.get_book(book_id).and_then(|b| b.creator),
		}
	} else {
		None
	};

	if let Some(ref creator) = center_creator {
		let nbr_ids: Vec<i64> = raw_neighbors.iter().map(|(id, _)| *id).collect();
		let creators = sqlite.get_book_creators(&nbr_ids).unwrap_or_default();
		if !creators.is_empty() {
			raw_neighbors.retain(|(id, _)| {
				creators
					.get(id)
					.and_then(|c| c.as_deref())
					.is_none_or(|c| !c.eq_ignore_ascii_case(creator))
			});
		}
	}

	let ids: Vec<i64> = raw_neighbors.iter().map(|(id, _)| *id).collect();
	let mut books_map = engine.reader.get_books(&ids)?;

	// Hydrate auto-tags across all candidate books in one SQLite batch query.
	let mut hydrated_list: Vec<BookMetadata> = Vec::with_capacity(books_map.len());
	let mut ordered_scores: Vec<(i64, f32)> = Vec::with_capacity(raw_neighbors.len());
	for (id, score) in raw_neighbors {
		if let Some(bm) = books_map.remove(&id) {
			if let Some(ref creator) = center_creator {
				if bm
					.creator
					.as_deref()
					.is_some_and(|c| c.eq_ignore_ascii_case(creator))
				{
					continue;
				}
			}
			hydrated_list.push(bm);
			ordered_scores.push((id, score));
			if hydrated_list.len() >= limit {
				break;
			}
		}
	}

	SearchEngine::hydrate_auto_tags(sqlite, &mut hydrated_list);

	let payload: Vec<ScoredBook> = hydrated_list
		.into_iter()
		.zip(ordered_scores)
		.map(|(book, (_, score))| ScoredBook { score, book })
		.collect();

	Ok(SimilarBooksResponse {
		book_id,
		count: payload.len(),
		payload,
	})
}

/// Return a rich local subgraph centered on `book_id` (similar books, fine-grained tags,
/// related co-occurring tags, similar authors, and typed edges).
pub fn book_ego_graph(
	engine: &SearchEngine,
	sqlite: &Sqlite,
	book_id: i64,
	limit: usize,
) -> Result<Option<BookEgoGraph>, StoreError> {
	let Some(mut center) = engine.reader.get_book(book_id) else {
		return Ok(None);
	};

	let mut center_slice = [center];
	SearchEngine::hydrate_auto_tags(sqlite, &mut center_slice);
	center = center_slice.into_iter().next().unwrap();

	let sim_resp = similar_books(engine, sqlite, book_id, limit, false)?;
	let tags = sqlite
		.get_detailed_auto_tags_for_book(book_id)
		.map_err(|e| StoreError::DbError(format!("Failed reading book tags: {}", e)))?;

	let mut related_tag_map: HashMap<String, (u32, f32)> = HashMap::new();
	let own_tags: HashSet<&str> = tags.iter().map(|t| t.tag.as_str()).collect();
	for t in &tags {
		if let Ok(rel) = sqlite.get_related_tags(&t.tag, 6) {
			for (other, count, pmi) in rel {
				if own_tags.contains(other.as_str()) {
					continue;
				}
				related_tag_map
					.entry(other)
					.and_modify(|(c, p)| {
						if pmi > *p {
							*c = count;
							*p = pmi;
						}
					})
					.or_insert((count, pmi));
			}
		}
	}
	let mut related_tags: Vec<RelatedTagItem> = related_tag_map
		.into_iter()
		.map(|(tag, (count, pmi))| RelatedTagItem { tag, count, pmi })
		.collect();
	related_tags.sort_by(|a, b| b.pmi.total_cmp(&a.pmi).then_with(|| b.count.cmp(&a.count)));
	related_tags.truncate(10);

	let similar_authors: Vec<SimilarAuthorItem> = match center.creator.as_deref() {
		Some(author) => sqlite
			.get_similar_authors(author, 8)
			.unwrap_or_default()
			.into_iter()
			.map(|(author, score)| SimilarAuthorItem { author, score })
			.collect(),
		None => Vec::new(),
	};

	let center_node = format!("book:{}", book_id);
	let mut edges: Vec<GraphEdge> = Vec::new();
	if let Some(ref creator) = center.creator {
		let author_node = format!("author:{}", creator);
		edges.push(GraphEdge {
			from: center_node.clone(),
			to: author_node.clone(),
			kind: "written_by".to_string(),
			weight: 1.0,
		});
		for sa in &similar_authors {
			edges.push(GraphEdge {
				from: author_node.clone(),
				to: format!("author:{}", sa.author),
				kind: "similar_author".to_string(),
				weight: sa.score,
			});
		}
	}
	for sb in &sim_resp.payload {
		edges.push(GraphEdge {
			from: center_node.clone(),
			to: format!("book:{}", sb.book.id),
			kind: "similar_to".to_string(),
			weight: sb.score,
		});
	}
	for t in &tags {
		let tag_node = format!("tag:{}", t.tag);
		edges.push(GraphEdge {
			from: center_node.clone(),
			to: tag_node,
			kind: "tagged".to_string(),
			weight: t.score,
		});
	}

	Ok(Some(BookEgoGraph {
		center,
		similar_books: sim_resp.payload,
		tags,
		related_tags,
		similar_authors,
		edges,
	}))
}

/// Shortest discovery path between two books via BFS over `book_similar` (or live `usearch`),
/// same-author edges, and shared fine-grained auto-tag bridges.
pub fn find_book_path(
	engine: &SearchEngine,
	sqlite: &Sqlite,
	from_id: i64,
	to_id: i64,
	max_hops: usize,
) -> Result<GraphPathResponse, StoreError> {
	let max_hops = max_hops.clamp(1, 8);

	if from_id == to_id {
		let mut nodes = match engine.reader.get_book(from_id) {
			Some(bm) => vec![bm],
			None => Vec::new(),
		};
		SearchEngine::hydrate_auto_tags(sqlite, &mut nodes);
		return Ok(GraphPathResponse {
			from: from_id,
			to: to_id,
			found: !nodes.is_empty(),
			hops: 0,
			nodes,
			edges: Vec::new(),
		});
	}

	let mut visited: HashSet<i64> = HashSet::new();
	let mut parent: HashMap<i64, (i64, String, f32)> = HashMap::new();
	let mut queue: VecDeque<(i64, usize)> = VecDeque::new();

	visited.insert(from_id);
	queue.push_back((from_id, 0));

	let mut found = false;
	const MAX_VISITED: usize = 5_000;

	while let Some((curr, depth)) = queue.pop_front() {
		if depth >= max_hops || visited.len() >= MAX_VISITED {
			continue;
		}

		let neighbors = expand_path_neighbors(engine, sqlite, curr)?;
		for (nbr_id, reason, weight) in neighbors {
			if visited.contains(&nbr_id) {
				continue;
			}
			visited.insert(nbr_id);
			parent.insert(nbr_id, (curr, reason, weight));
			if nbr_id == to_id {
				found = true;
				break;
			}
			queue.push_back((nbr_id, depth + 1));
		}
		if found {
			break;
		}
	}

	if !found {
		return Ok(GraphPathResponse {
			from: from_id,
			to: to_id,
			found: false,
			hops: 0,
			nodes: Vec::new(),
			edges: Vec::new(),
		});
	}

	// Reconstruct path from `to_id` back to `from_id`.
	let mut node_ids: Vec<i64> = Vec::new();
	let mut edges: Vec<PathEdge> = Vec::new();
	let mut cursor = to_id;
	node_ids.push(cursor);
	while cursor != from_id {
		let (prev, reason, weight) = parent.remove(&cursor).unwrap();
		edges.push(PathEdge {
			from: prev,
			to: cursor,
			reason,
			weight,
		});
		node_ids.push(prev);
		cursor = prev;
	}
	node_ids.reverse();
	edges.reverse();

	let mut books_map = engine.reader.get_books(&node_ids)?;
	let mut nodes: Vec<BookMetadata> = node_ids
		.into_iter()
		.filter_map(|id| books_map.remove(&id))
		.collect();
	SearchEngine::hydrate_auto_tags(sqlite, &mut nodes);

	Ok(GraphPathResponse {
		from: from_id,
		to: to_id,
		found: true,
		hops: edges.len(),
		nodes,
		edges,
	})
}

fn expand_path_neighbors(
	engine: &SearchEngine,
	sqlite: &Sqlite,
	book_id: i64,
) -> Result<Vec<(i64, String, f32)>, StoreError> {
	let mut out: Vec<(i64, String, f32)> = Vec::new();
	let mut seen: HashSet<i64> = HashSet::new();
	seen.insert(book_id);

	// 1. Semantic similarity edges (SQLite precomputed, or live usearch fallback)
	let mut sim = sqlite.get_similar_books_from_graph(book_id, 15).unwrap_or_default();
	if sim.is_empty() {
		if let Some(sem) = &engine.semantic {
			sim = sem.store.similar_to_book(book_id, 15)?;
		}
	}
	for (nbr, score) in sim {
		if seen.insert(nbr) {
			out.push((nbr, "similar_to".to_string(), score));
		}
	}

	// 2. Same-author edges
	if let Ok(Some(creator)) = sqlite.get_book_creator(book_id) {
		for nbr in sqlite.get_books_by_creator(&creator, 10).unwrap_or_default() {
			if seen.insert(nbr) {
				out.push((nbr, format!("same_author:{}", creator), 1.0));
			}
		}
	}

	// 3. Shared fine-grained tag bridges (top 2 tags, up to 5 books each)
	if let Ok(tags) = sqlite.get_detailed_auto_tags_for_book(book_id) {
		for t in tags.into_iter().take(2) {
			if let Ok((tagged_books, _)) = sqlite.get_books_by_auto_tag(&t.tag, 0, 6) {
				for (nbr, score) in tagged_books {
					if seen.insert(nbr) {
						out.push((nbr, format!("shared_tag:{}", t.tag), score));
					}
				}
			}
		}
	}

	Ok(out)
}

/// Return related fine-grained tags (by PMI) and top sample books, or books bridging
/// two tags when `with_tag` is provided.
pub fn related_tags(
	engine: &SearchEngine,
	sqlite: &Sqlite,
	tag: &str,
	with_tag: Option<&str>,
	limit: usize,
) -> Result<RelatedTagsResponse, StoreError> {
	let tag_lc = tag.trim().to_ascii_lowercase();
	let with_lc = with_tag
		.map(|s| s.trim().to_ascii_lowercase())
		.filter(|s| !s.is_empty());

	let related_tags: Vec<RelatedTagItem> = sqlite
		.get_related_tags(&tag_lc, limit)
		.map_err(|e| StoreError::DbError(format!("Failed querying related tags: {}", e)))?
		.into_iter()
		.map(|(tag, count, pmi)| RelatedTagItem { tag, count, pmi })
		.collect();

	let book_scores: Vec<(i64, f32)> = match &with_lc {
		Some(other) => sqlite
			.get_books_bridging_tags(&tag_lc, other, limit)
			.map_err(|e| StoreError::DbError(format!("Failed querying bridging books: {}", e)))?,
		None => sqlite
			.get_books_by_auto_tag(&tag_lc, 0, limit)
			.map_err(|e| StoreError::DbError(format!("Failed querying tag books: {}", e)))?
			.0,
	};

	let ids: Vec<i64> = book_scores.iter().map(|(id, _)| *id).collect();
	let mut books_map = engine.reader.get_books(&ids)?;
	let mut hydrated: Vec<BookMetadata> = Vec::with_capacity(ids.len());
	let mut kept_scores: Vec<f32> = Vec::with_capacity(ids.len());

	for (id, score) in book_scores {
		if let Some(bm) = books_map.remove(&id) {
			hydrated.push(bm);
			kept_scores.push(score);
		}
	}
	SearchEngine::hydrate_auto_tags(sqlite, &mut hydrated);

	let sample_books: Vec<ScoredBook> = hydrated
		.into_iter()
		.zip(kept_scores)
		.map(|(book, score)| ScoredBook { score, book })
		.collect();

	Ok(RelatedTagsResponse {
		tag: tag_lc,
		with_tag: with_lc,
		related_tags,
		sample_books,
	})
}

pub fn similar_authors(sqlite: &Sqlite, author: &str, limit: usize) -> Result<SimilarAuthorsResponse, StoreError> {
	let trimmed = author.trim().to_string();
	let similar_authors: Vec<SimilarAuthorItem> = sqlite
		.get_similar_authors(&trimmed, limit)
		.map_err(|e| StoreError::DbError(format!("Failed querying similar authors: {}", e)))?
		.into_iter()
		.map(|(author, score)| SimilarAuthorItem { author, score })
		.collect();

	Ok(SimilarAuthorsResponse {
		author: trimmed,
		count: similar_authors.len(),
		similar_authors,
	})
}

fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
	let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
	if norm > 1e-12 {
		for x in &mut v {
			*x /= norm;
		}
	}
	v
}
