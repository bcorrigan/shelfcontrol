#[cfg(test)]
mod test {

	use crate::scanner;
	use crate::ttvy;
	use crate::Sqlite;
	use serial_test::serial;
	use std::fs;
	use std::io::Error;
	use std::{thread, time};

	struct DirsCleanup;

	impl ::std::ops::Drop for DirsCleanup {
		fn drop(&mut self) {
			tidy();
		}
	}

	fn tidy() {
		let _ = fs::remove_dir_all("target/images");
		let _ = fs::remove_dir_all("target/index");
	}

	fn get_reader() -> Result<ttvy::TantivyReader, Error> {
		tidy();
		fs::create_dir("target/images")?;
		//fs::create_dir("target/index")?;
		let db_dir = &"target/index".to_string();
		let writer = ttvy::TantivyWriter::new(db_dir).unwrap();
		let sql_writer = Sqlite::new(&format!("{}/counts.sqlite", &db_dir)).unwrap();
		scanner::scan_dirs(
			["test/library".to_string()].to_vec(),
			"target/images".to_string(),
			true,
			Box::new(writer),
			sql_writer,
		)
		.expect("Scanner failed");
		let reader = ttvy::TantivyReader::new("target/index".to_string()).expect("Reader failed");
		Ok(reader)
	}

	#[test]
	#[serial]
	fn integration_test() -> Result<(), Error> {
		tidy();
		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let mut result = reader.search("darwin", 0, 10).expect("Search failed");

		println!("result: {}", result.to_json());
		assert!(result.to_json().contains("\"count\":1,"));

		assert!(result.to_json().contains("\"query\":\"darwin\","));
		assert!(result.to_json().contains("\"id\":\"-5302641238507735522\","));
		assert!(result.to_json().contains("distinguished amateur"));
		assert!(result.to_json().contains("\"creator\":\"Charles Darwin\","));
		assert!(result.to_json().contains("\"evolution (biology)\"")); //should this be in Caps??
		assert!(result.to_json().contains("\"subject\":"));
		assert!(result.to_json().contains("\"payload\":["));
		assert!(result.to_json().contains("\"count\":1, \"position\":0,"));
		assert!(result.to_json().contains("\"pubdate\":\"2019-01-15T04:52:30Z\""));
		assert!(result.to_json().contains("\"moddate\":\"20"));
		assert!(result.to_json().contains(",\"cover_mime\":\"image/jpeg\"}]}"));

		result = reader.search("creator:\"Thomas de Quincey\"", 0, 10).expect("Search failed");
		assert!(result.count == 1);
		let book = result.payload.get(0).unwrap();
		println!("{}", book.creator.as_ref().unwrap());
		assert!(book.creator.as_ref().unwrap() == "Thomas De Quincey");
		assert!(book.filesize == 115227);

		result = reader.search("*", 0, 10).expect("Search failed");
		println!("Result count: {}", result.count);
		assert!(result.count == 8);

		let bm = reader.get_book(-5302641238507735522).unwrap();
		assert!(bm.creator.as_ref().unwrap() == "Charles Darwin");
		assert!(bm.excerpt.is_none());
		let darwin_text = bm.canonical_embedding_text();
		assert!(darwin_text.contains("Title: The Origin of Species"));
		assert!(darwin_text.contains("Description: "));
		assert!(!darwin_text.contains('<'));

		let sqlite = Sqlite::new(&"target/index/counts.sqlite".to_string()).expect("Sqlite open failed");
		let author_counts = sqlite
			.get_counts::<crate::AuthorCount>(true, false, 0, 10, None)
			.expect("Author counts failed");
		assert_eq!(author_counts.count, 7);
		assert_eq!(author_counts.payload[0].creator, "Charles Dickens");
		assert_eq!(author_counts.payload[0].count, 2);

		drop(reader);
		drop(_dirs_cleanup);

		//need to sleep else race condition prevents delete
		let second = time::Duration::from_millis(1000);
		thread::sleep(second);
		Ok(())
	}

	#[test]
	#[serial]
	fn categorise() -> Result<(), Error> {
		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let cats = reader.categorise("creator", "", Some("*"), 0).expect("Categorisation failed.");

		//cats.categories.iter().for_each(|cat| {
		//	println!("Got category:{} ({})", cat.prefix, cat.count);
		//});

		assert!(cats.count == 6);

		let sum = cats.categories.iter().fold(0, |acc, cat| acc + cat.count);
		assert!(sum == 8); //number of books in each category should add to 8

		let prefix_cats = reader
			.categorise("creator", "C", None, 0)
			.expect("Categorisation with 1 letter prefix failed.");

		//prefix_cats.categories.iter().for_each(|cat| {
		//	println!("Got category:{} ({})", cat.prefix, cat.count);
		//});

		assert!(prefix_cats.count == 1);

		let prefcat = prefix_cats.categories.get(0).expect("Should have a category");
		assert!(prefcat.prefix == "CH");

		let prefix_cats3 = reader
			.categorise("creator", "CHA", None, 0)
			.expect("Categorisation with 3 letter prefix failed.");

		/*prefix_cats3.categories.iter().for_each(|cat| {
			println!("Got category:{} ({})", cat.prefix, cat.count);
		});*/

		assert!(prefix_cats3.count == 1);

		let auth_cats = reader
			.count_by_field("creator", "CHA")
			.expect("Categorisation by authors should work");

		assert!(auth_cats.count == 2);

		let cat = auth_cats.categories.get(1).expect("Should be a 2nd category populated");
		assert!(cat.prefix == "Charles Dickens");
		assert!(cat.count == 2);

		/*auth_cats.categories.iter().for_each(|cat| {
			println!("Got category:{} ({})", cat.prefix, cat.count);
		});*/

		Ok(())
	}

	#[test]
	#[serial]
	fn excerpt_roundtrip_and_canonical_text() -> Result<(), Error> {
		use crate::{BookMetadata, BookWriter};
		use ::time::OffsetDateTime;

		tidy();
		let _dirs_cleanup = DirsCleanup;
		let db_dir = "target/index".to_string();
		let mut writer = ttvy::TantivyWriter::new(&db_dir).expect("TantivyWriter failed");

		let body = "The studio was filled with the rich odour of roses, and when the light summer wind stirred amidst the trees of the garden, there came through the open door the heavy scent of the lilac, or the more delicate perfume of the pink-flowering thorn. ".repeat(8);
		let epub_bytes = crate::excerpt::tests::build_test_epub(&[(
			"ch1",
			"chapter1.xhtml",
			&format!("<html><body><p>{body}</p></body></html>"),
		)]);
		let mut epub = epub::doc::EpubDoc::from_reader(std::io::Cursor::new(epub_bytes))
			.expect("synthetic epub should open");
		let extracted = crate::excerpt::extract_fallback_excerpt(&mut epub)
			.expect("should extract fallback excerpt");

		let mut bm_no_desc = BookMetadata {
			id: 0,
			title: Some("The Picture of Dorian Gray".to_string()),
			description: None,
			publisher: None,
			creator: Some("Oscar Wilde".to_string()),
			subject: Some(vec!["Gothic Fiction; Aestheticism".to_string()]),
			file: "test/library/oscar-wilde_the-picture-of-dorian-gray.epub".to_string(),
			filesize: 76923,
			modtime: OffsetDateTime::now_utc(),
			pubdate: None,
			moddate: None,
			cover_mime: None,
			excerpt: Some(extracted.clone()),
			auto_tags: None,
		};
		bm_no_desc.id = bm_no_desc.hash_md();
		let expected_id = bm_no_desc.id;

		writer.write_epubs(&vec![bm_no_desc]).expect("write failed");
		writer.commit().expect("commit failed");
		drop(writer);

		let reader = ttvy::TantivyReader::new(db_dir).expect("reader failed");
		let loaded = reader.get_book(expected_id).expect("book should exist");
		assert_eq!(loaded.excerpt.as_deref(), Some(extracted.as_str()));

		let emb_text = loaded.canonical_embedding_text();
		assert!(emb_text.contains("Title: The Picture of Dorian Gray"));
		assert!(emb_text.contains("Author: Oscar Wilde"));
		assert!(emb_text.contains("Subjects: aestheticism, gothic fiction"));
		assert!(emb_text.contains("Excerpt: "));
		assert!(!emb_text.contains('<'));

		drop(reader);
		Ok(())
	}

	#[test]
	#[serial]
	fn vector_store_save_mmap_view_and_similarity() -> Result<(), Error> {
		use crate::vectors::VectorStore;
		use std::path::Path;
		use usearch::ScalarKind;

		tidy();
		let _dirs_cleanup = DirsCleanup;
		fs::create_dir_all("target/index")?;
		let db_path = Path::new("target/index");

		let store = VectorStore::create(4, ScalarKind::F16, 16).expect("create vector store");
		// Two books near [1,0,0,0], one near [0,1,0,0]
		store.add(-100, &[0.98, 0.20, 0.0, 0.0]).expect("add -100");
		store.add(200, &[0.95, 0.31, 0.0, 0.0]).expect("add 200");
		store.add(300, &[0.0, 1.0, 0.0, 0.0]).expect("add 300");

		let meta = store.save(db_path, "test-model", "f16").expect("save");
		assert_eq!(meta.count, 3);
		assert_eq!(meta.dimensions, 4);
		drop(store);

		let (viewed, loaded_meta) = VectorStore::open_view(db_path)
			.expect("open_view")
			.expect("index should exist");
		assert_eq!(loaded_meta.count, 3);
		assert_eq!(viewed.len(), 3);

		// Search near [1,0,0,0] should return -100 first, then 200
		let hits = viewed.search(&[1.0, 0.0, 0.0, 0.0], 2).expect("search");
		assert_eq!(hits.len(), 2);
		assert_eq!(hits[0].0, -100);
		assert_eq!(hits[1].0, 200);
		assert!(hits[0].1 > hits[1].1);

		// Similar to -100 (excluding itself) should return 200 first
		let similar = viewed.similar_to_book(-100, 2).expect("similar_to_book");
		assert_eq!(similar[0].0, 200);
		assert!(similar.iter().all(|(id, _)| *id != -100));

		Ok(())
	}

	#[test]
	#[serial]
	fn semantic_and_hybrid_search_integration() -> Result<(), Error> {
		use crate::search::{SearchEngine, SearchMode, SemanticBackend};
		use crate::vectors::{
			build_vector_index_from_tantivy, parse_embedding_model, EmbedOptions, Embedder, VectorStore,
			DEFAULT_EMBED_MODEL,
		};
		use std::path::Path;

		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let db_path = Path::new("target/index");

		let model = parse_embedding_model(DEFAULT_EMBED_MODEL).expect("valid default model");
		let embedder = Embedder::new(model, None, false).expect("init embedder");
		let opts = EmbedOptions {
			batch_size: 16,
			..Default::default()
		};
		let (meta, _summary) =
			build_vector_index_from_tantivy(db_path, &reader, &embedder, &opts).expect("build vector index");
		assert_eq!(meta.count, 8);

		let (store, loaded_meta) = VectorStore::open_view(db_path)
			.expect("open_view")
			.expect("vectors should exist");
		let semantic_backend = SemanticBackend::new(store, embedder, loaded_meta, None);
		let engine = SearchEngine::new(reader, Some(semantic_backend));

		// Pure semantic natural language queries (no exact title/author keywords)
		let darwin_res = engine
			.search(
				"natural selection and biological adaptation of organisms",
				0,
				3,
				Some(SearchMode::Semantic),
				false,
			)
			.expect("semantic search darwin");
		assert_eq!(
			darwin_res.payload[0].creator.as_deref(),
			Some("Charles Darwin"),
			"Expected Charles Darwin #1, got {:?}",
			darwin_res.payload.iter().map(|b| &b.title).collect::<Vec<_>>()
		);

		let opium_res = engine
			.search(
				"autobiographical memoir about drug addiction and dreams",
				0,
				3,
				Some(SearchMode::Semantic),
				false,
			)
			.expect("semantic search opium");
		assert_eq!(
			opium_res.payload[0].creator.as_deref(),
			Some("Thomas De Quincey"),
			"Expected Thomas De Quincey #1, got {:?}",
			opium_res.payload.iter().map(|b| &b.title).collect::<Vec<_>>()
		);

		let nietzsche_res = engine
			.search(
				"philosophical critique of morality, truth, and human values",
				0,
				3,
				Some(SearchMode::Semantic),
				false,
			)
			.expect("semantic search nietzsche");
		assert_eq!(
			nietzsche_res.payload[0].creator.as_deref(),
			Some("Friedrich Nietzsche"),
			"Expected Friedrich Nietzsche #1, got {:?}",
			nietzsche_res.payload.iter().map(|b| &b.title).collect::<Vec<_>>()
		);

		// Hybrid natural language query with punctuation (tests graceful lexical fallback + RRF)
		let hybrid_res = engine
			.search(
				"Which book is about a cursed painting that ages for a young man?",
				0,
				3,
				Some(SearchMode::Hybrid),
				false,
			)
			.expect("hybrid search wilde");
		assert_eq!(
			hybrid_res.payload[0].creator.as_deref(),
			Some("Oscar Wilde"),
			"Expected Oscar Wilde #1, got {:?}",
			hybrid_res.payload.iter().map(|b| &b.title).collect::<Vec<_>>()
		);

		// Hybrid mode must preserve structured Tantivy syntax
		let structured = engine
			.search("creator:\"Thomas de Quincey\"", 0, 10, Some(SearchMode::Hybrid), false)
			.expect("structured hybrid query");
		assert_eq!(structured.count, 1);
		assert_eq!(structured.payload[0].creator.as_deref(), Some("Thomas De Quincey"));

		let wildcard = engine
			.search("*", 0, 10, Some(SearchMode::Hybrid), false)
			.expect("wildcard hybrid query");
		assert_eq!(wildcard.count, 8);

		drop(engine);
		Ok(())
	}

	#[test]
	#[serial]
	fn fine_grained_auto_tagging_integration() -> Result<(), Error> {
		use crate::search::{SearchEngine, SearchMode, SemanticBackend};
		use crate::tagger::{tag_library_from_index, FineGrainedTagger, TagConfig, Taxonomy};
		use crate::vectors::{
			build_vector_index_from_tantivy, parse_embedding_model, EmbedOptions, Embedder, VectorStore,
			DEFAULT_EMBED_MODEL,
		};
		use std::path::Path;

		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let db_path = Path::new("target/index");

		let model = parse_embedding_model(DEFAULT_EMBED_MODEL).expect("valid default model");
		let embedder = Embedder::new(model, None, false).expect("init embedder");
		let opts = EmbedOptions {
			batch_size: 16,
			..Default::default()
		};
		let (_meta, _embed_summary) =
			build_vector_index_from_tantivy(db_path, &reader, &embedder, &opts).expect("build vector index");

		let (store, loaded_meta) = VectorStore::open_view(db_path)
			.expect("open_view")
			.expect("vectors should exist");
		let sqlite = Sqlite::new(&"target/index/counts.sqlite".to_string()).expect("open sqlite");

		let taxonomy = Taxonomy::bundled().expect("bundled taxonomy");
		let cfg = TagConfig::default();
		let (tagged_books, distinct_tags, _tag_summary) =
			tag_library_from_index(&reader, &store, &embedder, &sqlite, taxonomy, &cfg, None)
				.expect("auto-tagging failed");

		assert_eq!(tagged_books, 8, "all 8 fixture books should receive fine-grained tags");
		assert!(distinct_tags >= 8, "expected diverse fine-grained tags, got {}", distinct_tags);

		// Inspect assigned tags per book
		let mut all_books = Vec::new();
		reader
			.for_each_book(|bm| {
				all_books.push(bm);
				Ok(())
			})
			.expect("iterate books");
		SearchEngine::hydrate_auto_tags(&sqlite, &mut all_books);

		for bm in &all_books {
			println!(
				"AUTO-TAGS | {:?} ({:?}) => {:?}",
				bm.title.as_deref().unwrap_or("?"),
				bm.creator.as_deref().unwrap_or("?"),
				bm.auto_tags
			);
		}

		let find_tags = |creator: &str| -> Vec<String> {
			all_books
				.iter()
				.find(|b| b.creator.as_deref() == Some(creator))
				.and_then(|b| b.auto_tags.clone())
				.unwrap_or_default()
		};

		let darwin_tags = find_tags("Charles Darwin");
		assert!(
			darwin_tags.iter().any(|t| t == "evolutionary-biology" || t == "natural-history"),
			"Darwin should get evolutionary-biology/natural-history, got {:?}",
			darwin_tags
		);

		let de_quincey_tags = find_tags("Thomas De Quincey");
		assert!(
			de_quincey_tags.iter().any(|t| t == "addiction-memoir" || t == "addiction-and-obsession"),
			"De Quincey should get addiction-memoir/addiction-and-obsession, got {:?}",
			de_quincey_tags
		);

		let nietzsche_tags = find_tags("Friedrich Nietzsche");
		assert!(
			nietzsche_tags.iter().any(|t| t == "moral-philosophy" || t == "philosophical-fiction" || t == "existentialism"),
			"Nietzsche should get moral-philosophy/existentialism, got {:?}",
			nietzsche_tags
		);

		let wilde_tags = find_tags("Oscar Wilde");
		assert!(
			wilde_tags.iter().any(|t| t == "aestheticism" || t == "moral-corruption" || t == "gothic-horror"),
			"Wilde should get aestheticism/moral-corruption/gothic-horror, got {:?}",
			wilde_tags
		);

		// Verify synthetic sci-fi concepts like "first-contact" and "technological-singularity"
		let tagger = FineGrainedTagger::new(Taxonomy::bundled().unwrap(), &embedder).expect("tagger init");
		let scifi_vecs = embedder
			.embed_documents(
				&[
					"Title: Signal from Tau Ceti\nDescription: Linguists and astrobiologists race to decode an alien radio transmission arriving from an interstellar probe entering our solar system, marking humanity's first encounter with extraterrestrial intelligence.".to_string(),
					"Title: Accelerando Horizon\nDescription: As recursive self-improving artificial superintelligence transforms civilization within months, humanity uploads its minds and crosses the posthuman event horizon beyond human comprehension.".to_string(),
				],
				Some(2),
			)
			.expect("embed synthetic sci-fi");

		let fc_tags: Vec<String> = tagger.tag_vector(&scifi_vecs[0], &cfg).into_iter().map(|t| t.tag).collect();
		let sing_tags: Vec<String> = tagger.tag_vector(&scifi_vecs[1], &cfg).into_iter().map(|t| t.tag).collect();
		println!("SYNTHETIC FIRST CONTACT => {:?}", fc_tags);
		println!("SYNTHETIC SINGULARITY   => {:?}", sing_tags);
		assert!(
			fc_tags.iter().any(|t| t == "first-contact"),
			"Expected first-contact tag, got {:?}",
			fc_tags
		);
		assert!(
			sing_tags.iter().any(|t| t == "technological-singularity"),
			"Expected technological-singularity tag, got {:?}",
			sing_tags
		);

		// Verify SQLite auto_tags counts + lookup + filtered search
		let counts = sqlite
			.get_counts::<crate::AutoTagCount>(true, false, 0, 50, None)
			.expect("auto_tags counts");
		assert_eq!(counts.count, distinct_tags);

		let top_darwin_tag = &darwin_tags[0];
		let (by_tag, total) = sqlite
			.get_books_by_auto_tag(top_darwin_tag, 0, 10)
			.expect("get_books_by_auto_tag");
		assert!(total >= 1);
		assert!(by_tag.iter().any(|(id, _)| *id == -5302641238507735522));

		let allowed = sqlite
			.get_book_id_set_for_auto_tag(top_darwin_tag)
			.expect("get_book_id_set_for_auto_tag");
		let engine = SearchEngine::new(reader, Some(SemanticBackend::new(store, embedder, loaded_meta, None)));
		let filtered = engine
			.search_filtered("species", 0, 10, Some(SearchMode::Hybrid), false, Some(&allowed))
			.expect("filtered search");
		assert_eq!(filtered.payload[0].creator.as_deref(), Some("Charles Darwin"));

		drop(engine);
		Ok(())
	}

	#[test]
	#[serial]
	fn book_discovery_graph_integration() -> Result<(), Error> {
		use crate::graph::{
			book_ego_graph, build_graph_from_index, find_book_path, related_tags, similar_authors, similar_books,
			GraphConfig,
		};
		use crate::search::{SearchEngine, SemanticBackend};
		use crate::tagger::{tag_library_from_index, TagConfig, Taxonomy};
		use crate::vectors::{
			build_vector_index_from_tantivy, parse_embedding_model, EmbedOptions, Embedder, VectorStore,
			DEFAULT_EMBED_MODEL,
		};
		use std::path::Path;

		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let db_path = Path::new("target/index");

		let model = parse_embedding_model(DEFAULT_EMBED_MODEL).expect("valid model");
		let embedder = Embedder::new(model, None, false).expect("init embedder");
		let opts = EmbedOptions {
			batch_size: 16,
			..Default::default()
		};
		build_vector_index_from_tantivy(db_path, &reader, &embedder, &opts).expect("build vectors");

		let (store, loaded_meta) = VectorStore::open_view(db_path)
			.expect("open_view")
			.expect("vectors should exist");
		let sqlite = Sqlite::new(&"target/index/counts.sqlite".to_string()).expect("open sqlite");

		tag_library_from_index(
			&reader,
			&store,
			&embedder,
			&sqlite,
			Taxonomy::bundled().unwrap(),
			&TagConfig::default(),
			None,
		)
		.expect("auto-tagging");

		let (stats, _graph_summary) =
			build_graph_from_index(&reader, &store, &sqlite, &GraphConfig::default()).expect("build graph");
		assert_eq!(stats.book_nodes, 8);
		assert!(stats.book_similar_edges > 0);
		assert!(stats.author_similar_edges > 0);
		assert!(stats.tag_cooccurrence_edges > 0);

		let engine = SearchEngine::new(reader, Some(SemanticBackend::new(store, embedder, loaded_meta, None)));

		// Locate Bleak House (Dickens) and Origin of Species (Darwin) and Les Misérables (Hugo)
		let bleak_house = engine
			.reader
			.search("title:\"Bleak House\"", 0, 1)
			.expect("find Bleak House")
			.payload
			.remove(0);
		let darwin_id = -5302641238507735522i64;
		let hugo = engine
			.reader
			.search("creator:\"Victor Hugo\"", 0, 1)
			.expect("find Hugo")
			.payload
			.remove(0);

		// 1. Similar books (including and excluding same author)
		let sim_all = similar_books(&engine, &sqlite, bleak_house.id, 5, false).expect("similar_books");
		assert!(!sim_all.payload.is_empty());
		assert!(sim_all.payload.iter().all(|sb| sb.book.id != bleak_house.id));
		println!(
			"SIMILAR TO BLEAK HOUSE => {:?}",
			sim_all
				.payload
				.iter()
				.map(|sb| (&sb.book.title, &sb.book.creator, sb.score))
				.collect::<Vec<_>>()
		);

		let sim_other_authors =
			similar_books(&engine, &sqlite, bleak_house.id, 5, true).expect("similar_books exclude_same_author");
		assert!(!sim_other_authors.payload.is_empty());
		assert!(sim_other_authors
			.payload
			.iter()
			.all(|sb| sb.book.creator.as_deref() != Some("Charles Dickens")));

		// 2. Book ego graph
		let ego = book_ego_graph(&engine, &sqlite, bleak_house.id, 5)
			.expect("ego graph")
			.expect("book should exist");
		assert_eq!(ego.center.id, bleak_house.id);
		assert!(!ego.similar_books.is_empty());
		assert!(!ego.tags.is_empty());
		assert!(!ego.similar_authors.is_empty());
		assert!(ego.edges.iter().any(|e| e.kind == "written_by"));
		assert!(ego.edges.iter().any(|e| e.kind == "similar_to"));
		assert!(ego.edges.iter().any(|e| e.kind == "tagged"));
		let ego_json = serde_json::to_string(&ego).expect("ego graph JSON");
		assert!(ego_json.contains(&format!("\"{}\"", bleak_house.id)));

		// 3. Discovery path between Darwin and Hugo
		let path = find_book_path(&engine, &sqlite, darwin_id, hugo.id, 5).expect("find path");
		assert!(path.found, "should find a path between Darwin and Hugo");
		assert!(path.hops >= 1);
		assert_eq!(path.nodes.first().unwrap().id, darwin_id);
		assert_eq!(path.nodes.last().unwrap().id, hugo.id);
		assert_eq!(path.nodes.len(), path.edges.len() + 1);

		// 4. Related tags & bridging books
		let rel = related_tags(&engine, &sqlite, "nineteenth-century-france", None, 10).expect("related tags");
		assert!(!rel.related_tags.is_empty());
		assert!(!rel.sample_books.is_empty());

		let bridge_tag = &rel.related_tags[0].tag;
		let bridged = related_tags(&engine, &sqlite, "nineteenth-century-france", Some(bridge_tag), 10)
			.expect("bridging books");
		assert!(!bridged.sample_books.is_empty());

		// 5. Similar authors (case-insensitive)
		let authors = similar_authors(&sqlite, "charles dickens", 5).expect("similar authors");
		assert!(!authors.similar_authors.is_empty());
		println!("SIMILAR AUTHORS TO DICKENS => {:?}", authors.similar_authors);

		drop(engine);
		Ok(())
	}

	#[test]
	#[serial]
	fn resume_and_checkpoint_embedding() -> Result<(), Error> {
		use crate::vectors::{
			build_vector_index_from_tantivy, parse_embedding_model, EmbedOptions, Embedder, VectorStore,
			DEFAULT_EMBED_MODEL,
		};
		use std::path::Path;
		use usearch::ScalarKind;

		let _dirs_cleanup = DirsCleanup;
		let reader = get_reader()?;
		let db_path = Path::new("target/index");

		let model = parse_embedding_model(DEFAULT_EMBED_MODEL).expect("valid model");
		let embedder = Embedder::new(model, None, false).expect("init embedder");

		// Pre-embed 3 books to simulate an interrupted earlier run.
		let partial_store = VectorStore::create(embedder.dimensions(), ScalarKind::F16, 16).expect("create store");
		let mut first_three = Vec::new();
		reader
			.for_each_book(|bm| {
				if first_three.len() < 3 {
					first_three.push((bm.id, bm.canonical_embedding_text()));
				}
				Ok(())
			})
			.expect("iterate books");
		let texts: Vec<String> = first_three.iter().map(|(_, t)| t.clone()).collect();
		let vecs = embedder.embed_documents(&texts, Some(3)).expect("embed 3");
		for ((id, _), v) in first_three.iter().zip(vecs.iter()) {
			partial_store.add(*id, v).expect("add partial");
		}
		partial_store
			.save(db_path, embedder.model_code(), "f16")
			.expect("save partial");
		drop(partial_store);

		// Resume with small checkpoint_every + log_every to exercise checkpointing and ETA logging.
		let opts = EmbedOptions {
			batch_size: 2,
			workers: 1,
			quantization: ScalarKind::F16,
			quantization_label: "f16".to_string(),
			resume: true,
			checkpoint_every: 2,
			log_every: 2,
			..Default::default()
		};
		let (meta, summary) =
			build_vector_index_from_tantivy(db_path, &reader, &embedder, &opts).expect("resumed embed");
		assert_eq!(summary.items, 5, "should only embed the 5 remaining books");
		assert_eq!(meta.count, 8, "final vector index should contain all 8 books");
		assert!(summary.avg_wall_ms() > 0.0);
		assert!(summary.avg_work_ms() > 0.0);

		let (viewed, _) = VectorStore::open_view(db_path)
			.expect("open_view")
			.expect("index should exist");
		assert_eq!(viewed.len(), 8);

		Ok(())
	}
}
