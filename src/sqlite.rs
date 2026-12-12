use rusqlite::{params, Result};
use r2d2_sqlite::SqliteConnectionManager;
use r2d2::Pool;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use crate::{TagCount, AutoTagCount, AuthorCount, PublisherCount};
use crate::search_result::SearchResult;
use crate::tagger::AssignedTag;
pub trait DbInfo<T: std::fmt::Debug + Serialize> {
    fn new(key:String, count: u32) -> T;
	fn get_table() -> String;
	fn get_pkcol() -> String;
}

impl DbInfo<AuthorCount> for AuthorCount {
    fn new(key:String, count:u32) -> AuthorCount {
        AuthorCount {
            creator: key,
            count,
        }
    }

	fn get_table() -> String {
		"authors".to_string()
	}

	fn get_pkcol() -> String {
		"creator".to_string()
	}
}

impl DbInfo<TagCount> for TagCount {
    fn new(key:String, count:u32) -> TagCount {
        TagCount {
            tag: key,
            count,
        }
    }

	fn get_table() -> String {
		"tags".to_string()
	}

	fn get_pkcol() -> String {
		"tag".to_string()
	}
}

impl DbInfo<PublisherCount> for PublisherCount {
    fn new(key:String, count:u32) -> PublisherCount {
        PublisherCount {
            publisher: key,
            count,
        }
    }
    fn get_table() -> String {
        "publishers".to_string()
    }

    fn get_pkcol() -> String {
        "publisher".to_string()
    }
}

impl DbInfo<AutoTagCount> for AutoTagCount {
    fn new(key: String, count: u32) -> AutoTagCount {
        AutoTagCount {
            tag: key,
            count,
        }
    }

    fn get_table() -> String {
        "auto_tags".to_string()
    }

    fn get_pkcol() -> String {
        "tag".to_string()
    }
}

pub struct Sqlite {
    pool: Pool<SqliteConnectionManager>,
}

impl Sqlite {
    pub fn new(dir: &String) -> Result<Sqlite, rusqlite::Error> {
        let manager = SqliteConnectionManager::file(dir);
        let pool = r2d2::Pool::new(manager).unwrap();

        Ok(Sqlite { 
            pool
        })
    }

    pub fn make_db(&self) -> Result<(), rusqlite::Error> {
        self.create_table::<AuthorCount>()?;
        self.create_table::<PublisherCount>()?;
        self.create_table::<TagCount>()?;
        self.init_auto_tag_tables()?;
        self.init_graph_tables()?;
        Ok(())
    }

    pub fn init_graph_tables(&self) -> Result<(), rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS book_nodes (
                book_id INTEGER PRIMARY KEY,
                creator TEXT,
                publisher TEXT
            );
            CREATE INDEX IF NOT EXISTS book_nodes_creator_idx ON book_nodes (creator);

            CREATE TABLE IF NOT EXISTS book_similar (
                book_id INTEGER NOT NULL,
                neighbor_id INTEGER NOT NULL,
                score REAL NOT NULL,
                PRIMARY KEY (book_id, neighbor_id)
            );
            CREATE INDEX IF NOT EXISTS book_similar_book_idx ON book_similar (book_id, score DESC);

            CREATE TABLE IF NOT EXISTS tag_cooccurrence (
                tag_a TEXT NOT NULL,
                tag_b TEXT NOT NULL,
                count INTEGER NOT NULL,
                pmi REAL NOT NULL,
                PRIMARY KEY (tag_a, tag_b)
            );
            CREATE INDEX IF NOT EXISTS tag_cooccurrence_a_idx ON tag_cooccurrence (tag_a, pmi DESC, count DESC);

            CREATE TABLE IF NOT EXISTS author_similar (
                author_a TEXT NOT NULL,
                author_b TEXT NOT NULL,
                score REAL NOT NULL,
                PRIMARY KEY (author_a, author_b)
            );
            CREATE INDEX IF NOT EXISTS author_similar_a_idx ON author_similar (author_a, score DESC);",
        )?;
        Ok(())
    }

    pub fn replace_graph_data(
        &self,
        nodes: &[(i64, Option<String>, Option<String>)],
        book_edges: &[(i64, i64, f32)],
        tag_edges: &[(String, String, u32, f32)],
        author_edges: &[(String, String, f32)],
    ) -> Result<(), rusqlite::Error> {
        self.init_graph_tables()?;
        let mut conn = self.pool.get().unwrap();
        conn.pragma_update(None, "synchronous", "OFF")?;
        conn.pragma_update(None, "journal_mode", "MEMORY")?;

        let tx = conn.transaction()?;
        tx.execute("DELETE FROM book_nodes", [])?;
        tx.execute("DELETE FROM book_similar", [])?;
        tx.execute("DELETE FROM tag_cooccurrence", [])?;
        tx.execute("DELETE FROM author_similar", [])?;

        {
            let mut stmt = tx.prepare("INSERT INTO book_nodes (book_id, creator, publisher) VALUES (?1, ?2, ?3)")?;
            for (book_id, creator, publisher) in nodes {
                stmt.execute(params![book_id, creator, publisher])?;
            }
        }
        {
            let mut stmt =
                tx.prepare("INSERT INTO book_similar (book_id, neighbor_id, score) VALUES (?1, ?2, ?3)")?;
            for (book_id, neighbor_id, score) in book_edges {
                stmt.execute(params![book_id, neighbor_id, score])?;
            }
        }
        {
            let mut stmt =
                tx.prepare("INSERT INTO tag_cooccurrence (tag_a, tag_b, count, pmi) VALUES (?1, ?2, ?3, ?4)")?;
            for (tag_a, tag_b, count, pmi) in tag_edges {
                stmt.execute(params![tag_a, tag_b, count, pmi])?;
            }
        }
        {
            let mut stmt =
                tx.prepare("INSERT INTO author_similar (author_a, author_b, score) VALUES (?1, ?2, ?3)")?;
            for (author_a, author_b, score) in author_edges {
                stmt.execute(params![author_a, author_b, score])?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Return all `(book_id, Vec<tag>)` pairs from `book_auto_tags` for co-occurrence computation.
    pub fn get_all_book_auto_tags(&self) -> Result<HashMap<i64, Vec<String>>, rusqlite::Error> {
        let mut out: HashMap<i64, Vec<String>> = HashMap::new();
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok(out);
        }
        let mut stmt = conn.prepare("SELECT book_id, tag FROM book_auto_tags")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let tag: String = row.get(1)?;
            out.entry(id).or_default().push(tag);
        }
        Ok(out)
    }

    /// Detailed auto-tags (including category and confidence score) for a single book.
    pub fn get_detailed_auto_tags_for_book(&self, book_id: i64) -> Result<Vec<AssignedTag>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT tag, category, score FROM book_auto_tags WHERE book_id = ?1 ORDER BY score DESC",
        )?;
        let rows = stmt.query_map(params![book_id], |row| {
            Ok(AssignedTag {
                tag: row.get(0)?,
                category: row.get(1)?,
                score: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_book_creator(&self, book_id: i64) -> Result<Option<String>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_nodes")? {
            return Ok(None);
        }
        match conn.query_row(
            "SELECT creator FROM book_nodes WHERE book_id = ?1",
            params![book_id],
            |row| row.get::<_, Option<String>>(0),
        ) {
            Ok(creator) => Ok(creator),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn get_book_creators(&self, book_ids: &[i64]) -> Result<HashMap<i64, Option<String>>, rusqlite::Error> {
        let mut out = HashMap::new();
        if book_ids.is_empty() {
            return Ok(out);
        }
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_nodes")? {
            return Ok(out);
        }
        for chunk in book_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!("SELECT book_id, creator FROM book_nodes WHERE book_id IN ({})", placeholders);
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(chunk.iter()))?;
            while let Some(row) = rows.next()? {
                out.insert(row.get(0)?, row.get(1)?);
            }
        }
        Ok(out)
    }

    pub fn get_similar_books_from_graph(
        &self,
        book_id: i64,
        limit: usize,
    ) -> Result<Vec<(i64, f32)>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_similar")? {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT neighbor_id, score FROM book_similar WHERE book_id = ?1 ORDER BY score DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![book_id, limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f32>(1)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_books_by_creator(&self, creator: &str, limit: usize) -> Result<Vec<i64>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_nodes")? {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare("SELECT book_id FROM book_nodes WHERE creator = ?1 LIMIT ?2")?;
        let rows = stmt.query_map(params![creator, limit as i64], |row| row.get::<_, i64>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_related_tags(&self, tag: &str, limit: usize) -> Result<Vec<(String, u32, f32)>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "tag_cooccurrence")? {
            return Ok(Vec::new());
        }
        let tag_lc = tag.trim().to_ascii_lowercase();
        let mut stmt = conn.prepare(
            "SELECT tag_b, count, pmi FROM tag_cooccurrence WHERE tag_a = ?1 ORDER BY pmi DESC, count DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![&tag_lc, limit as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?, row.get::<_, f32>(2)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Return books carrying both `tag_a` and `tag_b`, ordered by combined confidence score.
    pub fn get_books_bridging_tags(
        &self,
        tag_a: &str,
        tag_b: &str,
        limit: usize,
    ) -> Result<Vec<(i64, f32)>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok(Vec::new());
        }
        let a = tag_a.trim().to_ascii_lowercase();
        let b = tag_b.trim().to_ascii_lowercase();
        let mut stmt = conn.prepare(
            "SELECT t1.book_id, (t1.score + t2.score) * 0.5 AS avg_score
             FROM book_auto_tags t1
             INNER JOIN book_auto_tags t2 ON t1.book_id = t2.book_id
             WHERE t1.tag = ?1 AND t2.tag = ?2
             ORDER BY avg_score DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![&a, &b, limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f32>(1)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_similar_authors(&self, author: &str, limit: usize) -> Result<Vec<(String, f32)>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "author_similar")? {
            return Ok(Vec::new());
        }
        let trimmed = author.trim();
        let mut stmt = conn.prepare(
            "SELECT author_b, score FROM author_similar WHERE LOWER(author_a) = LOWER(?1) ORDER BY score DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![trimmed, limit as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, f32>(1)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn init_auto_tag_tables(&self) -> Result<(), rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS auto_tags (
                tag TEXT PRIMARY KEY,
                count INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS book_auto_tags (
                book_id INTEGER NOT NULL,
                tag TEXT NOT NULL,
                category TEXT NOT NULL,
                score REAL NOT NULL,
                PRIMARY KEY (book_id, tag)
            );
            CREATE INDEX IF NOT EXISTS book_auto_tags_book_idx ON book_auto_tags (book_id, score DESC);
            CREATE INDEX IF NOT EXISTS book_auto_tags_tag_idx ON book_auto_tags (tag, score DESC);",
        )?;
        Ok(())
    }

    pub fn replace_auto_tags(&self, assignments: &[(i64, Vec<AssignedTag>)]) -> Result<(), rusqlite::Error> {
        self.init_auto_tag_tables()?;
        let mut conn = self.pool.get().unwrap();
        conn.pragma_update(None, "synchronous", "OFF")?;
        conn.pragma_update(None, "journal_mode", "MEMORY")?;

        let mut counts: HashMap<&str, u32> = HashMap::new();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM book_auto_tags", [])?;
        tx.execute("DELETE FROM auto_tags", [])?;
        {
            let mut insert_book_tag = tx.prepare(
                "INSERT INTO book_auto_tags (book_id, tag, category, score) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (book_id, tags) in assignments {
                for t in tags {
                    insert_book_tag.execute(params![book_id, t.tag, t.category, t.score])?;
                    *counts.entry(t.tag.as_str()).or_insert(0) += 1;
                }
            }
        }
        {
            let mut insert_count = tx.prepare("INSERT INTO auto_tags (tag, count) VALUES (?1, ?2)")?;
            for (tag, count) in counts {
                insert_count.execute(params![tag, count])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Fetch fine-grained auto-tags (ordered by descending confidence) for a batch of books.
    /// Gracefully returns an empty map if the `book_auto_tags` table does not exist yet.
    pub fn get_auto_tags_for_books(&self, book_ids: &[i64]) -> Result<HashMap<i64, Vec<String>>, rusqlite::Error> {
        let mut out: HashMap<i64, Vec<String>> = HashMap::new();
        if book_ids.is_empty() {
            return Ok(out);
        }

        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok(out);
        }

        for chunk in book_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT book_id, tag FROM book_auto_tags WHERE book_id IN ({}) ORDER BY book_id, score DESC",
                placeholders
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(chunk.iter()))?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let tag: String = row.get(1)?;
                out.entry(id).or_default().push(tag);
            }
        }
        Ok(out)
    }

    /// Return `(Vec<(book_id, score)>, total_count)` for all books carrying `tag`, ordered by confidence.
    pub fn get_books_by_auto_tag(
        &self,
        tag: &str,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<(i64, f32)>, usize), rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok((Vec::new(), 0));
        }

        let tag_lc = tag.trim().to_ascii_lowercase();
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM book_auto_tags WHERE tag = ?1",
            params![&tag_lc],
            |row| row.get(0),
        )?;

        let mut stmt = conn.prepare(
            "SELECT book_id, score FROM book_auto_tags WHERE tag = ?1 ORDER BY score DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt.query_map(params![&tag_lc, limit as i64, offset as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f32>(1)?))
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok((out, total as usize))
    }

    /// Return all book IDs tagged with `tag` (used to filter `/api/search?autotag=...`).
    pub fn get_book_id_set_for_auto_tag(&self, tag: &str) -> Result<HashSet<i64>, rusqlite::Error> {
        let mut ids = HashSet::new();
        let conn = self.pool.get().unwrap();
        if !self.table_exists(&conn, "book_auto_tags")? {
            return Ok(ids);
        }

        let tag_lc = tag.trim().to_ascii_lowercase();
        let mut stmt = conn.prepare("SELECT book_id FROM book_auto_tags WHERE tag = ?1")?;
        let mut rows = stmt.query(params![&tag_lc])?;
        while let Some(row) = rows.next()? {
            ids.insert(row.get(0)?);
        }
        Ok(ids)
    }

    fn table_exists(&self, conn: &rusqlite::Connection, table_name: &str) -> Result<bool, rusqlite::Error> {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table_name],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    fn create_table<T: DbInfo<T> + std::fmt::Debug + Serialize>(&self) -> Result<(), rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        conn.execute(
            &format!("CREATE TABLE {} (
                    {} TEXT primary key,
                    count INTEGER
            )", T::get_table(), T::get_pkcol() ), 
    [],
        )?;

        Ok(())
    }

    pub fn write_counts<T: DbInfo<T> + std::fmt::Debug + Serialize>(&self, counts: HashMap<String, u32>) -> Result<(), rusqlite::Error> {
        let mut conn = self.pool.get().unwrap();
        conn.pragma_update(None, "synchronous", "OFF")?; //don't wait for OS ACK on writes
        conn.pragma_update(None, "journal_mode", "MEMORY")?; //journal in memory not disk

        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(&format!("INSERT INTO {}({}, count) values (?1, ?2)", T::get_table(), T::get_pkcol()))?;
            for (key, count) in counts {
                stmt.execute(params![key,count])?;
            }
        }
        tx.commit()?;
        conn.execute(&format!("CREATE UNIQUE INDEX {}_idx ON {} ({})", T::get_table(), T::get_table(), T::get_pkcol()), params![])?;
        Ok(())
    }

    fn get_count_sql(&self, order_by_count:bool, asc:bool, where_clause: bool, offset:u32, count:u32, table:&str, field:&str) -> String {
        let where_clause = if where_clause {format!(" where {} like ?", field)} else {"".to_string()};
        let order_by = if order_by_count {" order by count".to_string()} else {format!(" order by {}", field)};
        let ascdesc = if asc { " ASC" } else { " DESC" };
        format!("select *, count(*) OVER() from {} {} {} {} limit {}, {}", table, where_clause, order_by, ascdesc, offset, count)
    }

    pub fn get_counts<T: DbInfo<T> + std::fmt::Debug + Serialize>(&self, order_by_count:bool, asc:bool, offset:u32, count:u32, filter:Option<String>) -> Result<SearchResult<T>, rusqlite::Error> {
        let conn = self.pool.get().unwrap();
        let query = &self.get_count_sql(order_by_count, asc, filter.is_some(), offset, count, &T::get_table(), &T::get_pkcol());
        let mut stmt = conn.prepare(query)?;
        let mut fullcount: i64 = 0;
        let new_str = String::new();

        let some_params = params![format!("%{}%", filter.as_ref().unwrap_or(&new_str))];
        let params = if filter.is_some() {some_params} else {params![]};
        let payload:Vec<T> = stmt.query_map(params, |row| {
            if fullcount == 0 {
                fullcount = row.get(2)?;
            }
            Ok(T::new(
                row.get(0)?,
                row.get(1)?
            ))
        })?.filter_map(|t| t.ok()).collect();

        Ok(SearchResult {
            count: fullcount as usize,
            start: offset as usize,
            query: filter,
            payload,
        })
    }
    /*handy queries
    select * from tags where tag like "%lovecraft%" order by count desc limit 20,20;
    limit term is skip,count

    What if we want the total count when limited?

    try window function:

    select *, count(*) OVER() as full_count from tags where tag like "%lovecraft%" order by count desc limit 20,20;

    This seems to be pretty fast and does it in one query.
    */
}