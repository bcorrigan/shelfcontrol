use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::error::StoreError;
use crate::excerpt;
use crate::progress::{ProgressReporter, StageSummary, DEFAULT_LOG_EVERY};
use crate::sqlite::Sqlite;
use crate::ttvy::TantivyReader;
use crate::vectors::{Embedder, Reranker, VectorStore};

pub const BUNDLED_TAXONOMY_TOML: &str = include_str!("../taxonomy.toml");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaxonomyFile {
	pub tag: Vec<TaxonomyTag>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaxonomyTag {
	pub slug: String,
	pub category: String,
	pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssignedTag {
	pub tag: String,
	pub category: String,
	pub score: f32,
}

#[derive(Debug, Clone)]
pub struct TagConfig {
	pub max_tags: usize,
	pub min_similarity: f32,
	pub min_z_score: f32,
	pub max_drop_from_top: f32,
	pub knn_smooth_sparse: bool,
	pub precise_rerank: bool,
	pub rerank_candidates: usize,
	pub min_rerank_prob: f32,
}

impl Default for TagConfig {
	fn default() -> Self {
		Self {
			max_tags: 5,
			min_similarity: 0.58,
			min_z_score: 2.05,
			max_drop_from_top: 0.055,
			knn_smooth_sparse: true,
			precise_rerank: false,
			rerank_candidates: 15,
			min_rerank_prob: 0.35,
		}
	}
}

pub struct Taxonomy {
	pub tags: Vec<TaxonomyTag>,
}

impl Taxonomy {
	pub fn bundled() -> Result<Self, StoreError> {
		Self::from_toml_str(BUNDLED_TAXONOMY_TOML)
	}

	pub fn from_file(path: &Path) -> Result<Self, StoreError> {
		let raw = fs::read_to_string(path)
			.map_err(|e| StoreError::InitError(format!("Failed to read taxonomy {}: {}", path.display(), e)))?;
		Self::from_toml_str(&raw)
	}

	pub fn from_toml_str(raw: &str) -> Result<Self, StoreError> {
		let parsed: TaxonomyFile = toml::from_str(raw)
			.map_err(|e| StoreError::InitError(format!("Failed to parse taxonomy TOML: {}", e)))?;

		if parsed.tag.is_empty() {
			return Err(StoreError::InitError("Taxonomy contains no [[tag]] entries.".to_string()));
		}

		let mut seen = HashSet::with_capacity(parsed.tag.len());
		let mut tags = Vec::with_capacity(parsed.tag.len());
		for mut t in parsed.tag {
			t.slug = t.slug.trim().to_ascii_lowercase();
			t.category = t.category.trim().to_ascii_lowercase();
			t.description = t.description.trim().to_string();
			if t.slug.is_empty() || t.description.is_empty() {
				return Err(StoreError::InitError(
					"Every taxonomy [[tag]] must have a non-empty slug and description.".to_string(),
				));
			}
			if !seen.insert(t.slug.clone()) {
				return Err(StoreError::InitError(format!("Duplicate taxonomy slug '{}'.", t.slug)));
			}
			tags.push(t);
		}

		Ok(Self { tags })
	}

	pub fn len(&self) -> usize {
		self.tags.len()
	}

	#[allow(dead_code)]
	pub fn is_empty(&self) -> bool {
		self.tags.is_empty()
	}
}

/// Embedded taxonomy prototype table for ultra-fast Tier 1 fine-grained tagging
/// and optional Tier 2 single-pass cross-encoder verification.
pub struct FineGrainedTagger {
	tags: Vec<TaxonomyTag>,
	prototypes: Vec<Vec<f32>>,
	/// Optional per-tag hubness bias (`tag_mean - global_mean`) learned from the corpus
	/// so overly generic hub descriptions do not crowd out true narrow tags.
	hubness_bias: Option<Vec<f32>>,
}

impl FineGrainedTagger {
	pub fn new(taxonomy: Taxonomy, embedder: &Embedder) -> Result<Self, StoreError> {
		let prompts: Vec<String> = taxonomy
			.tags
			.iter()
			.map(|t| format!("{}: {}", t.slug.replace('-', " "), t.description))
			.collect();

		let raw_vecs = embedder.embed_documents(&prompts, Some(64))?;
		let prototypes: Vec<Vec<f32>> = raw_vecs.into_iter().map(l2_normalize).collect();

		Ok(Self {
			tags: taxonomy.tags,
			prototypes,
			hubness_bias: None,
		})
	}

	/// Calibrate per-tag corpus hubness bias from a sample of book vectors (enabled when
	/// sample size >= 50) so tags with high average baseline cosine similarity across
	/// unrelated books are centred fairly.
	pub fn calibrate_hubness(&mut self, sample_vectors: &[Vec<f32>]) {
		const HUBNESS_ALPHA: f32 = 0.70;
		if sample_vectors.len() < 50 || self.prototypes.is_empty() {
			self.hubness_bias = None;
			return;
		}

		let n_tags = self.prototypes.len();
		let mut tag_sums = vec![0.0f64; n_tags];
		for raw in sample_vectors {
			let norm = l2_normalize(raw.clone());
			for (idx, proto) in self.prototypes.iter().enumerate() {
				tag_sums[idx] += dot(&norm, proto) as f64;
			}
		}

		let n_samples = sample_vectors.len() as f64;
		let tag_means: Vec<f64> = tag_sums.into_iter().map(|s| s / n_samples).collect();
		let global_mean = tag_means.iter().sum::<f64>() / n_tags as f64;
		let bias: Vec<f32> = tag_means
			.into_iter()
			.map(|m| ((m - global_mean) as f32) * HUBNESS_ALPHA)
			.collect();

		self.hubness_bias = Some(bias);
	}

	/// Score every taxonomy tag against a single book embedding vector.
	/// Returns `(tag_idx, raw_cosine, ranking_score)` sorted descending by `ranking_score`.
	fn score_all(&self, book_vec: &[f32]) -> Vec<(usize, f32, f32)> {
		let norm_book = l2_normalize(book_vec.to_vec());
		let mut scored: Vec<(usize, f32, f32)> = self
			.prototypes
			.iter()
			.enumerate()
			.map(|(idx, proto)| {
				let raw = dot(&norm_book, proto);
				let adj = match &self.hubness_bias {
					Some(bias) => raw - bias[idx],
					None => raw,
				};
				(idx, raw, adj)
			})
			.collect();
		scored.sort_by(|a, b| b.2.total_cmp(&a.2));
		scored
	}

	/// Assign fine-grained tags using Tier 1 vector prototype scoring (z-score + floor + margin).
	pub fn tag_vector(&self, book_vec: &[f32], cfg: &TagConfig) -> Vec<AssignedTag> {
		let scored = self.score_all(book_vec);
		if scored.is_empty() {
			return Vec::new();
		}

		let n = scored.len() as f32;
		let mean = scored.iter().map(|(_, _, adj)| *adj).sum::<f32>() / n;
		let var = scored.iter().map(|(_, _, adj)| (*adj - mean).powi(2)).sum::<f32>() / n;
		let std_dev = var.sqrt().max(1e-5);

		let top_adj = scored[0].2;
		let mut out = Vec::with_capacity(cfg.max_tags);

		for &(idx, raw_sim, adj) in &scored {
			if out.len() >= cfg.max_tags {
				break;
			}
			let z = (adj - mean) / std_dev;
			if raw_sim >= cfg.min_similarity && z >= cfg.min_z_score && (top_adj - adj) <= cfg.max_drop_from_top {
				let t = &self.tags[idx];
				out.push(AssignedTag {
					tag: t.slug.clone(),
					category: t.category.clone(),
					score: raw_sim,
				});
			}
		}

		// Ensure books with a clear top match still receive at least their best tag.
		if out.is_empty() {
			let (top_idx, raw_sim, adj) = scored[0];
			let z = (adj - mean) / std_dev;
			if raw_sim >= cfg.min_similarity && z >= 1.25 {
				let t = &self.tags[top_idx];
				out.push(AssignedTag {
					tag: t.slug.clone(),
					category: t.category.clone(),
					score: raw_sim,
				});
			}
		}

		out
	}

	/// Tier 2 Jev-style single-pass verification: propose top-K candidates via Tier 1,
	/// then score all candidates against `book_text` in a single batched cross-encoder pass.
	pub fn tag_with_reranker(
		&self,
		book_vec: &[f32],
		book_text: &str,
		reranker: &Reranker,
		cfg: &TagConfig,
	) -> Result<Vec<AssignedTag>, StoreError> {
		let scored = self.score_all(book_vec);
		if scored.is_empty() {
			return Ok(Vec::new());
		}

		let cand_k = cfg.rerank_candidates.min(scored.len()).max(cfg.max_tags);
		let candidates: Vec<(i64, String)> = scored
			.iter()
			.take(cand_k)
			.map(|&(idx, _, _)| {
				let t = &self.tags[idx];
				(idx as i64, format!("{}: {}", t.slug.replace('-', " "), t.description))
			})
			.collect();

		let reranked = reranker.rerank(book_text, &candidates)?;
		let mut out = Vec::with_capacity(cfg.max_tags);

		for (idx_i64, logit) in &reranked {
			if out.len() >= cfg.max_tags {
				break;
			}
			let prob = sigmoid(*logit);
			if prob >= cfg.min_rerank_prob {
				let t = &self.tags[*idx_i64 as usize];
				out.push(AssignedTag {
					tag: t.slug.clone(),
					category: t.category.clone(),
					score: prob,
				});
			}
		}

		if out.is_empty() {
			if let Some(&(top_idx, logit)) = reranked.first() {
				let prob = sigmoid(logit);
				if prob >= (cfg.min_rerank_prob * 0.5) {
					let t = &self.tags[top_idx as usize];
					out.push(AssignedTag {
						tag: t.slug.clone(),
						category: t.category.clone(),
						score: prob,
					});
				}
			}
		}

		Ok(out)
	}
}

/// Tag every book in the library using its vector from `VectorStore`, writing
/// fine-grained tags and tag counts into `Sqlite`, with per-1,000-book averages and ETA.
pub fn tag_library_from_index(
	reader: &TantivyReader,
	vector_store: &VectorStore,
	embedder: &Embedder,
	sqlite: &Sqlite,
	taxonomy: Taxonomy,
	cfg: &TagConfig,
	reranker: Option<&Reranker>,
) -> Result<(usize, usize, StageSummary), StoreError> {
	let start = Instant::now();
	let num_taxonomy_tags = taxonomy.len();
	println!(
		"Embedding {} fine-grained taxonomy tags with {}...",
		num_taxonomy_tags,
		embedder.model_code()
	);
	let mut tagger = FineGrainedTagger::new(taxonomy, embedder)?;

	let total = reader.num_docs() as usize;

	// Calibrate per-tag hubness bias on up to 2,000 evenly-strided sample vectors
	// when tagging libraries of 50+ books.
	if total >= 50 {
		let stride = (total / 2000).max(1);
		let mut sample_vecs = Vec::with_capacity(total.min(2000));
		let mut seen = 0usize;
		reader.for_each_book(|bm| {
			if seen % stride == 0 && sample_vecs.len() < 2000 {
				if let Some(v) = vector_store.get_vector(bm.id)? {
					sample_vecs.push(v);
				}
			}
			seen += 1;
			Ok(())
		})?;
		tagger.calibrate_hubness(&sample_vecs);
	}
	let work_label = if cfg.precise_rerank { "rerank" } else { "score" };
	let mut progress = ProgressReporter::new("tag", work_label, total, DEFAULT_LOG_EVERY);
	let mut assignments: Vec<(i64, Vec<AssignedTag>)> = Vec::with_capacity(total);
	let mut tag_counts: HashMap<String, u32> = HashMap::new();
	let mut tagged_books = 0usize;
	let mut processed = 0usize;

	reader.for_each_book(|bm| {
		let work_start = Instant::now();
		let Some(mut vec) = vector_store.get_vector(bm.id)? else {
			processed += 1;
			progress.record(processed, work_start.elapsed(), None);
			return Ok(());
		};

		// For books with sparse metadata (no real blurb and no excerpt), softly blend
		// their top-5 semantic neighbours to inherit finer topical signal.
		let is_sparse = excerpt::needs_fallback_excerpt(bm.description.as_deref()) && bm.excerpt.is_none();
		if is_sparse && cfg.knn_smooth_sparse {
			vec = blend_with_knn_neighbors(bm.id, &vec, vector_store, 5, 0.25)?;
		}

		let assigned = if cfg.precise_rerank {
			if let Some(rr) = reranker {
				let text = bm.canonical_embedding_text();
				tagger.tag_with_reranker(&vec, &text, rr, cfg)?
			} else {
				tagger.tag_vector(&vec, cfg)
			}
		} else {
			tagger.tag_vector(&vec, cfg)
		};
		let work_elapsed = work_start.elapsed();

		if !assigned.is_empty() {
			tagged_books += 1;
			for t in &assigned {
				*tag_counts.entry(t.tag.clone()).or_insert(0) += 1;
			}
			assignments.push((bm.id, assigned));
		}

		processed += 1;
		progress.record(processed, work_elapsed, None);
		Ok(())
	})?;

	sqlite
		.replace_auto_tags(&assignments)
		.map_err(|e| StoreError::DbError(format!("Failed to write auto-tags to SQLite: {}", e)))?;

	let summary = progress.finish(processed);

	let mut top_tags: Vec<(String, u32)> = tag_counts.into_iter().collect();
	top_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

	let elapsed = start.elapsed().as_secs_f64().max(1e-6);
	println!(
		"Auto-tagging complete: {}/{} books tagged across {} distinct fine-grained tags in {:.2}s (avg {:.2} ms/book).",
		tagged_books,
		processed,
		top_tags.len(),
		elapsed,
		summary.avg_wall_ms(),
	);
	if !top_tags.is_empty() {
		let preview: Vec<String> = top_tags
			.iter()
			.take(10)
			.map(|(t, c)| format!("{} ({})", t, c))
			.collect();
		println!("Top fine-grained tags: {}", preview.join(", "));
	}

	Ok((tagged_books, top_tags.len(), summary))
}

fn blend_with_knn_neighbors(
	book_id: i64,
	book_vec: &[f32],
	store: &VectorStore,
	k: usize,
	neighbor_weight: f32,
) -> Result<Vec<f32>, StoreError> {
	let neighbors = store.similar_to_book(book_id, k)?;
	if neighbors.is_empty() {
		return Ok(book_vec.to_vec());
	}

	let dims = book_vec.len();
	let mut avg = vec![0.0f32; dims];
	let mut weight_sum = 0.0f32;

	for (nbr_id, sim) in neighbors {
		if sim <= 0.0 {
			continue;
		}
		if let Some(nvec) = store.get_vector(nbr_id)? {
			for (acc, &val) in avg.iter_mut().zip(nvec.iter()) {
				*acc += val * sim;
			}
			weight_sum += sim;
		}
	}

	if weight_sum <= 1e-6 {
		return Ok(book_vec.to_vec());
	}

	let norm_nbr = l2_normalize(avg.into_iter().map(|v| v / weight_sum).collect());
	let norm_self = l2_normalize(book_vec.to_vec());
	let self_w = 1.0 - neighbor_weight;

	let blended: Vec<f32> = norm_self
		.iter()
		.zip(norm_nbr.iter())
		.map(|(&a, &b)| a * self_w + b * neighbor_weight)
		.collect();
	Ok(l2_normalize(blended))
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

fn dot(a: &[f32], b: &[f32]) -> f32 {
	a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

fn sigmoid(x: f32) -> f32 {
	1.0 / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_bundled_taxonomy_parses_and_has_fine_grained_tags() {
		let tax = Taxonomy::bundled().expect("bundled taxonomy.toml should parse");
		assert!(tax.len() >= 120, "expected rich fine-grained taxonomy, got {}", tax.len());
		assert!(tax.tags.iter().any(|t| t.slug == "first-contact"));
		assert!(tax.tags.iter().any(|t| t.slug == "technological-singularity"));
		assert!(tax.tags.iter().any(|t| t.slug == "evolutionary-biology"));
		assert!(tax.tags.iter().any(|t| t.slug == "addiction-memoir"));
	}
}
