use crate::graph;
use crate::search::{SearchEngine, SearchMode};
use crate::sqlite::Sqlite;

use epub::doc::EpubDoc;

use crate::error::ClientError;
use crate::error::StoreError;
use rouille::{router, Response};
use std::convert::TryInto;
use std::fmt;
use std::fs::File;
use std::io;
use std::io::prelude::*;

use crate::search_result::{OpdsPage, SearchResult};
use crate::OpdsCategory;
use crate::{AuthorCount, AutoTagCount, PublisherCount, TagCount};

use urlencoding::{decode, encode};

include!(concat!(env!("OUT_DIR"), "/templates.rs"));

pub struct Server {
	pub search: SearchEngine,
	pub sqlite: Sqlite,
	pub host: String,
	pub port: u16,
	pub use_coverdir: bool,
	pub coverdir: String,
}

#[derive(Debug)]
pub struct ServerError {
	msg: String,
}

impl std::error::Error for ServerError {}

impl fmt::Display for ServerError {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		write!(f, "{}", self.msg)
	}
}

impl Server {
	pub fn new(search: SearchEngine, sqlite: Sqlite, host: String, port: u16, use_coverdir: bool, coverdir: String) -> Server {
		Server {
			search,
			sqlite,
			host,
			port,
			use_coverdir,
			coverdir,
		}
	}

	#[allow(unreachable_code)]
	pub fn serve(self) -> Result<(), tantivy::TantivyError> {
		println!("Starting server on localhost:{}", self.port);

		rouille::start_server((self.host.to_owned(), self.port), move |request| {
			rouille::log(&request, io::stdout(), || {
				router!(request,
					(GET) (/api/search) => {
						let query_param = &request.get_param("query");
						let query_result = match query_param {
							Some(query) => decode(query),
							None => return self.get_json_error_response("Query error", "\"query\" should be provided when performing a query")
						}.unwrap();
						let query_str = query_result.trim();

						let start = match request.get_param("start").unwrap_or_else(|| "0".to_string()).parse::<usize>() {
							Ok(start) => start,
							Err(_) => return self.get_json_error_response("Type error", "\"start\" should have an integer argument"),
						};

						let limit = match request.get_param("limit").unwrap_or_else(|| "20".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						let mode = match request.get_param("mode") {
							Some(m) => match SearchMode::parse(&m) {
								Ok(parsed) => Some(parsed),
								Err(ce) => return Response::from_data("application/json", ce.get_error_response_json()).with_additional_header("Access-Control-Allow-Origin", "*"),
							},
							None => None,
						};

						let rerank = match request.get_param("rerank").as_deref() {
							Some("true") | Some("1") => true,
							Some("false") | Some("0") | None => false,
							Some(_) => return self.get_json_error_response("Type error", "\"rerank\" should be true or false"),
						};

						let allowed_ids = match request.get_param("autotag") {
							Some(tag) if !tag.trim().is_empty() => match self.sqlite.get_book_id_set_for_auto_tag(&tag) {
								Ok(set) => Some(set),
								Err(e) => {
									println!("Error querying autotag filter: {}", e);
									return self.get_json_error_response("Server error", "Unable to filter by autotag").with_status_code(500);
								}
							},
							_ => None,
						};

						return match self.search.search_filtered(query_str, start, limit, mode, rerank, allowed_ids.as_ref()) {
							Ok(mut response) => {
								SearchEngine::hydrate_auto_tags(&self.sqlite, &mut response.payload);
								Response::from_data("application/json", response.to_json()).with_additional_header("Access-Control-Allow-Origin", "*")
							},
							Err(e) => {
								if let StoreError::ClientError(ce) = e {
									Response::from_data("application/json", ce.get_error_response_json()).with_additional_header("Access-Control-Allow-Origin", "*")
								} else {
									println!("Error searching tantivy: {}", e);
									self.get_json_error_response("Server error","There was a server side error.").with_status_code(500)
								}
							}
						}
					},
					(GET) (/api/counts/{kind: String}) => {
						let filter = request.get_param("query").map(|s| s.trim().to_string());
						//let filter = query_param. ;

						let start = match request.get_param("start").unwrap_or_else(|| "0".to_string()).parse::<usize>() {
							Ok(start) => start,
							Err(_) => return self.get_json_error_response("Type error", "\"start\" should have an integer argument"),
						};

						let limit = match request.get_param("limit").unwrap_or_else(|| "100".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						let order = match request.get_param("countorder") {
							Some(orderby) => {
								if orderby=="true" {
									true
								} else if orderby=="false" {
									false
								} else {
									return self.get_json_error_response("Type error", "\"countorder\" should be true or false")
								}
							},
							None => false,
						};

						let asc = match request.get_param("ascending") {
							Some(ascending) => {
								if ascending=="true" {
									true
								} else if ascending=="false" {
									false
								} else {
									return self.get_json_error_response("Type error", "\"ascending\" should be true or false")
								}
							},
							None => false,
						};

						return match kind.as_str() {
							"tags" => {
								match self.sqlite.get_counts::<TagCount>(order, asc, start.try_into().unwrap(), limit.try_into().unwrap(), filter ) {
									Ok(res) => Response::from_data("application/json", res.to_json()).with_additional_header("Access-Control-Allow-Origin", "*"),
									Err(e) => { println!("{}", e); self.get_json_error_response("Tags error", "Unable to query tag counts").with_status_code(500) }
								}
							},
							"auto_tags" => {
								match self.sqlite.get_counts::<AutoTagCount>(order, asc, start.try_into().unwrap(), limit.try_into().unwrap(), filter ) {
									Ok(res) => Response::from_data("application/json", res.to_json()).with_additional_header("Access-Control-Allow-Origin", "*"),
									Err(e) => { println!("{}", e); self.get_json_error_response("AutoTags error", "Unable to query auto-tag counts").with_status_code(500) }
								}
							},
							"authors" => {
								match self.sqlite.get_counts::<AuthorCount>(order, asc, start.try_into().unwrap(), limit.try_into().unwrap(), filter ) {
									Ok(res) => Response::from_data("application/json", res.to_json()).with_additional_header("Access-Control-Allow-Origin", "*"),
									Err(_) => self.get_json_error_response("Authors error", "Unable to query author counts").with_status_code(500)
								}
							},
							"publishers" => {
								match self.sqlite.get_counts::<PublisherCount>(order, asc, start.try_into().unwrap(), limit.try_into().unwrap(), filter ) {
									Ok(res) => Response::from_data("application/json", res.to_json()).with_additional_header("Access-Control-Allow-Origin", "*"),
									Err(_) => self.get_json_error_response("Publisher error", "Unable to query publisher counts").with_status_code(500)
								}
							},
							_ => Response::empty_404()
						};
					},
					(GET) (/api/autotag/{tag: String}) => {
						let tag_decoded = decode(&tag).unwrap_or_else(|_| tag.clone().into()).trim().to_ascii_lowercase();
						let start = match request.get_param("start").unwrap_or_else(|| "0".to_string()).parse::<usize>() {
							Ok(start) => start,
							Err(_) => return self.get_json_error_response("Type error", "\"start\" should have an integer argument"),
						};
						let limit = match request.get_param("limit").unwrap_or_else(|| "20".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						let (ranked_ids, total) = match self.sqlite.get_books_by_auto_tag(&tag_decoded, start, limit) {
							Ok(res) => res,
							Err(e) => {
								println!("Error querying autotag '{}': {}", tag_decoded, e);
								return self.get_json_error_response("AutoTag error", "Unable to query books for auto-tag").with_status_code(500);
							}
						};

						let ids: Vec<i64> = ranked_ids.into_iter().map(|(id, _)| id).collect();
						let mut books_map = match self.search.reader.get_books(&ids) {
							Ok(map) => map,
							Err(e) => {
								println!("Error hydrating books for autotag '{}': {}", tag_decoded, e);
								return self.get_json_error_response("Server error", "Unable to load books").with_status_code(500);
							}
						};
						let mut payload: Vec<crate::BookMetadata> = ids
							.into_iter()
							.filter_map(|id| books_map.remove(&id))
							.collect();
						SearchEngine::hydrate_auto_tags(&self.sqlite, &mut payload);

						let result = SearchResult {
							count: total,
							start,
							query: Some(tag_decoded),
							payload,
						};
						Response::from_data("application/json", result.to_json())
							.with_additional_header("Access-Control-Allow-Origin", "*")
					},
					(GET) (/api/opensearch) => {
						Response::text("<?xml version=\"1.0\" encoding=\"UTF-8\"?>
						<OpenSearchDescription xmlns=\"http://a9.com/-/spec/opensearch/1.1/\">
						  <ShortName>ShelfControl</ShortName>
						  <InputEncoding>UTF-8</InputEncoding>
						  <OutputEncoding>UTF-8</OutputEncoding>
						  <Image type=\"image/x-icon\" width=\"16\" height=\"16\">favicon.ico</Image>
						  <Url type=\"application/atom+xml\" template=\"/opds/books?query={searchTerms}\"/>
						  <Query role=\"example\" searchTerms=\"robot\"/>
						</OpenSearchDescription>").with_additional_header("Access-Control-Allow-Origin", "*")
					},
					(GET) (/api/book/{id: i64}/similar) => {
						let limit = match request.get_param("limit").unwrap_or_else(|| "20".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};
						let exclude_same_author = match request.get_param("exclude_same_author").as_deref() {
							Some("true") | Some("1") => true,
							Some("false") | Some("0") | None => false,
							Some(_) => return self.get_json_error_response("Type error", "\"exclude_same_author\" should be true or false"),
						};

						return match graph::similar_books(&self.search, &self.sqlite, id, limit, exclude_same_author) {
							Ok(resp) => match serde_json::to_string(&resp) {
								Ok(json) => Response::from_data("application/json", json).with_additional_header("Access-Control-Allow-Origin", "*"),
								Err(_) => self.get_json_error_response("Serialization error", "Unable to serialize response").with_status_code(500),
							},
							Err(e) => {
								println!("Error querying similar books for {}: {}", id, e);
								self.get_json_error_response("Graph error", "Unable to query similar books").with_status_code(500)
							}
						};
					},
					(GET) (/api/book/{id: i64}/graph) => {
						let limit = match request.get_param("limit").unwrap_or_else(|| "15".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						return match graph::book_ego_graph(&self.search, &self.sqlite, id, limit) {
							Ok(Some(ego)) => match serde_json::to_string(&ego) {
								Ok(json) => Response::from_data("application/json", json).with_additional_header("Access-Control-Allow-Origin", "*"),
								Err(_) => self.get_json_error_response("Serialization error", "Unable to serialize graph").with_status_code(500),
							},
							Ok(None) => Response::empty_404(),
							Err(e) => {
								println!("Error building ego graph for {}: {}", id, e);
								self.get_json_error_response("Graph error", "Unable to build book graph").with_status_code(500)
							}
						};
					},
					(GET) (/api/graph/path) => {
						let from_id: i64 = match request.get_param("from").and_then(|v| v.parse().ok()) {
							Some(id) => id,
							None => return self.get_json_error_response("Query error", "\"from\" should be a valid integer book id"),
						};
						let to_id: i64 = match request.get_param("to").and_then(|v| v.parse().ok()) {
							Some(id) => id,
							None => return self.get_json_error_response("Query error", "\"to\" should be a valid integer book id"),
						};
						let max_hops = match request.get_param("max_hops").unwrap_or_else(|| "5".to_string()).parse::<usize>() {
							Ok(h) => h,
							Err(_) => return self.get_json_error_response("Type error", "\"max_hops\" should have an integer argument"),
						};

						return match graph::find_book_path(&self.search, &self.sqlite, from_id, to_id, max_hops) {
							Ok(path) => match serde_json::to_string(&path) {
								Ok(json) => Response::from_data("application/json", json).with_additional_header("Access-Control-Allow-Origin", "*"),
								Err(_) => self.get_json_error_response("Serialization error", "Unable to serialize path").with_status_code(500),
							},
							Err(e) => {
								println!("Error finding path {} -> {}: {}", from_id, to_id, e);
								self.get_json_error_response("Graph error", "Unable to compute path").with_status_code(500)
							}
						};
					},
					(GET) (/api/tags/related) => {
						let tag_param = match request.get_param("tag") {
							Some(t) if !t.trim().is_empty() => decode(&t).unwrap_or_else(|_| t.clone().into()).to_string(),
							_ => return self.get_json_error_response("Query error", "\"tag\" should be provided"),
						};
						let with_param = request
							.get_param("with")
							.map(|w| decode(&w).unwrap_or_else(|_| w.clone().into()).to_string());
						let limit = match request.get_param("limit").unwrap_or_else(|| "20".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						return match graph::related_tags(&self.search, &self.sqlite, &tag_param, with_param.as_deref(), limit) {
							Ok(resp) => match serde_json::to_string(&resp) {
								Ok(json) => Response::from_data("application/json", json).with_additional_header("Access-Control-Allow-Origin", "*"),
								Err(_) => self.get_json_error_response("Serialization error", "Unable to serialize related tags").with_status_code(500),
							},
							Err(e) => {
								println!("Error querying related tags for '{}': {}", tag_param, e);
								self.get_json_error_response("Graph error", "Unable to query related tags").with_status_code(500)
							}
						};
					},
					(GET) (/api/authors/similar) => {
						let author_param = match request.get_param("author") {
							Some(a) if !a.trim().is_empty() => decode(&a).unwrap_or_else(|_| a.clone().into()).to_string(),
							_ => return self.get_json_error_response("Query error", "\"author\" should be provided"),
						};
						let limit = match request.get_param("limit").unwrap_or_else(|| "20".to_string()).parse::<usize>() {
							Ok(lim) => lim,
							Err(_) => return self.get_json_error_response("Type error", "\"limit\" should have an integer argument"),
						};

						return match graph::similar_authors(&self.sqlite, &author_param, limit) {
							Ok(resp) => match serde_json::to_string(&resp) {
								Ok(json) => Response::from_data("application/json", json).with_additional_header("Access-Control-Allow-Origin", "*"),
								Err(_) => self.get_json_error_response("Serialization error", "Unable to serialize similar authors").with_status_code(500),
							},
							Err(e) => {
								println!("Error querying similar authors for '{}': {}", author_param, e);
								self.get_json_error_response("Graph error", "Unable to query similar authors").with_status_code(500)
							}
						};
					},
					(GET) (/api/book/{book: String}) => {
						let maybe_id = if book.ends_with(".epub") {
							&book[..book.len()-5]
						} else {
							&book
						};
						let id:i64 = match maybe_id.parse() {
							Ok(num) => num,
							Err(_) => {println!("Invalid book id passed to /api/book/ (not a number)"); return Response::empty_404()}
						};
						return match self.search.reader.get_book(id) {
							Some(doc) => {
								let mut f = match File::open(doc.file) {
									Ok(f) => f,
									Err(_) => {println!("Book {} vanished since indexed.", id); return Response::empty_404()},
								};
								let mut buffer = Vec::new();
								// read the whole file
								match f.read_to_end(&mut buffer) {
									Ok(_) => (),
									Err(_) => {println!("Could not read all of book {} from file system.", id); return Response::empty_404()},
								}
								Response::from_data("application/epub+zip", buffer).with_additional_header("Access-Control-Allow-Origin", "*")
																							.with_content_disposition_attachment(&format!("{} - {}",
																							doc.creator.unwrap_or("unknown".to_string()),
																							doc.title.unwrap_or("unknown author".to_string())))
							},
							None => Response::empty_404(),
						}
					},
					(GET) (/opds) => {
						//in this case we return only root nav entries:
						//Authors, Tags, Year of Publication, Author, Titles
						let navs = vec!(
							OpdsCategory::new("Authors".to_string(), "/opds/authors".to_string()),
							OpdsCategory::new("Tags".to_string(), "/opds/tags".to_string()),
							OpdsCategory::new("Year of Publication".to_string(), "".to_string()),
							OpdsCategory::new("Titles".to_string(), "".to_string()),
						);

						let mut buf = Vec::new();
						match templates::opds_html(&mut buf, &OpdsPage {id:"1".to_string(),date:"2021-01-21T10:56:30+01:00".to_string(),title:"ShelfControl".to_string(),url:"localhost:8000".to_string()}, &None, &Some(navs)) {
							Ok(_) => return Response::from_data("application/xml", buf),
							Err(e) => {println!("Error {:?}", e);self.get_json_error_response("OPDS error", "OPDS Error")},
						}

					},
					(GET) (/opds/authors) => {
						let cat_param = &request.get_param("categorise");
						let (cat_str, query) = match cat_param {
							Some(cat) => (cat.to_string(), None),
							None => ("".to_string(), Some("*"))
						};

						let (results, by_author) = match &request.get_param("byAuthor") {
							Some(_) => (self.search.reader.count_by_field("creator", &cat_str), true),
							None => (self.search.reader.categorise("creator", &cat_str, query, 100), false),
						};

						//call categorise
						let search_result = match results {
							Ok(result) => result,
							Err(e) => {
								println!("Error:{:?}", e);
								return self.get_json_error_response("Author search error", "Author search error")
							}, //FIXME opds error response!
						};

						//populate OpdsCategory navs, for each search result
						let navs:Vec<OpdsCategory> = search_result.categories.iter().map(|cat| {
							let url = if by_author {
									format!("/opds/books?query=creator:{}", encode(cat.prefix.trim()))
								} else if cat.count>2000 {
									format!("/opds/authors?categorise={}", cat.prefix.trim())
								} else {
									format!("/opds/authors?categorise={}&byAuthor=true", cat.prefix.trim())
								};
							OpdsCategory::new(format!( "{} ({})", cat.prefix, cat.count), url)
						}).collect();

						let mut buf = Vec::new();
						match templates::opds_html(&mut buf, &OpdsPage {id:"1".to_string(),date:"2021-01-21T10:56:30+01:00".to_string(),title:"ShelfControl".to_string(),url:"localhost:8000".to_string()}, &None, &Some(navs)) {
							Ok(_) => return Response::from_data("application/xml", buf),
							Err(e) => {println!("Error {:?}", e);self.get_json_error_response("OPDS error", "OPDS Error")},
						}
					},
					(GET) (/opds/books) => {
						let query_param = &request.get_param("query");

						let query_str = match query_param {
							Some(query) => query,
							None => return self.get_json_error_response("Query error", "\"query\" should be provided when performing a query") //FIXME opds error
						}.trim();

						let mut buf = Vec::new();
						match templates::opds_html(&mut buf, &OpdsPage {id:"1".to_string(),date:"2021-01-21T10:56:30+01:00".to_string(),title:"ShelfControl".to_string(),url:"localhost:8000".to_string()}, &self.search.reader.search(query_str, 0, 2000).ok(), &None) {
							Ok(_) => return Response::from_data("application/xml", buf),
							Err(e) => {println!("Error {:?}", e);self.get_json_error_response("OPDS error", "OPDS Error")},
						}
					},
					(GET) (/opds/tags) => {
						unimplemented!()
					},
					(GET) (/img/{id: i64}) => {
						return match self.search.reader.get_book(id) {
							Some(doc) => {
								if self.use_coverdir {
									let mime = match doc.cover_mime {
										Some(mime) => mime,
										None =>  return Response::empty_404(),
									};
									if mime.is_empty() {
										return Response::empty_404();
									}

									let mut imgfile = match File::open(format!("{}/{}",self.coverdir,id)) {
										Ok(file) => file,
										Err(_) => {println!("Could not open img {}.", id); return Response::empty_404()},
									};
									let mut imgbytes = Vec::new();
									match imgfile.read_to_end(&mut imgbytes) {
										Ok(_) => {
											Response::from_data(mime, imgbytes).with_additional_header("Access-Control-Allow-Origin", "*")
										},
										Err(_) => {println!("Could not read img file to end for book {}.", id); Response::empty_404()},
									}
								} else {
									//ok doing it inline like this for a very low use server
									let mut epub = match EpubDoc::new(doc.file) {
										Ok(epub) => epub,
										Err(_) => return Response::empty_404(),
									};
									match epub.get_cover() {
										Some(cover) => {
												let cover_id_opt = &epub.get_cover_id();
												let cover_id = match cover_id_opt {
													Some(id) => id,
													None => {println!("No cover id in book {}", id); return Response::empty_404()},
												};
												let mime = match epub.get_resource_mime(cover_id) {
													Some(mime) => mime,
													None => {println!("No mime in book {}", id); return Response::empty_404()},
												};
												Response::from_data(mime, cover.0).with_additional_header("Access-Control-Allow-Origin", "*")
											},
										None => Response::empty_404(),
									}
								}
							},
							None => Response::empty_404(),
						}
					},
					_ => Response::empty_404()
				)
			})
		})
	}

	fn get_json_error_response(&self, name: &str, msg: &str) -> Response {
		Response::from_data(
			"application/json",
			format!(
				"{{\"error\":[{:?}]}}",
				serde_json::to_string(&ClientError {
					name: name.to_string(),
					msg: msg.to_string(),
				})
			),
		)
		.with_additional_header("Access-Control-Allow-Origin", "*")
	}
}
