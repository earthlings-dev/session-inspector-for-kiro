//! Build FTS5 expressions and group ranked messages into session results.

use rusqlite::Connection;
use rusqlite::ToSql;

use super::IndexStats;
use super::SearchFilters;
use super::SearchHit;
use super::SearchResults;
use super::Snippet;

/// Limit excerpts while counting all matches in the ranked window.
const SNIPPETS_PER_SESSION: u32 = 3;

/// Quote each prefix term so punctuation cannot introduce FTS5 operators.
/// Quoted spans remain phrases, including when macOS substitutes typographic quotes.
#[allow(
  clippy::single_call_fn,
  reason = "Query parsing defines the phrase and prefix syntax independently of SQLite execution."
)]
fn build_match(input: &str) -> Option<String> {
  let mut terms = Vec::new();
  let mut chars = input
    .chars()
    .map(|symbol| match symbol {
      '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{00AB}' | '\u{00BB}' => '"',
      other => other,
    })
    .peekable();
  while let Some(symbol) = chars.next() {
    if symbol.is_whitespace() {
      continue;
    }
    let token = if symbol == '"' {
      chars.by_ref().take_while(|&ch| ch != '"').collect::<String>()
    } else {
      let mut word = String::from(symbol);
      while let Some(next) = chars.next_if(|ch| !ch.is_whitespace() && *ch != '"') {
        word.push(next);
      }
      word
    };
    let term = token.trim();
    if !term.is_empty() {
      terms.push(format!("\"{term}\"*"));
    }
  }
  if terms.is_empty() { None } else { Some(terms.join(" ")) }
}

/// Search the best matching messages, then paginate the distinct sessions in score order.
#[allow(
  clippy::single_call_fn,
  reason = "The query layer owns SQL bindings, ranking, and pagination independently of Tauri."
)]
pub(in crate::backend) fn search(
  conn: &Connection,
  query_text: &str,
  filters: &SearchFilters,
  limit: u32,
  offset: u32,
) -> Result<SearchResults, String> {
  let Some(expression) = build_match(query_text) else {
    return Ok(SearchResults::default());
  };
  let mut conditions = String::new();
  let mut binds: Vec<&dyn ToSql> = vec![&expression];
  if let Some(ref bounds) = filters.interval {
    conditions.push_str(" AND COALESCE(t.recorded_at,s.date,0)>=? AND COALESCE(t.recorded_at,s.date,0)<?");
    for bound in bounds {
      binds.push(bound);
    }
  }
  if let Some(ref ids) = filters.ids {
    conditions.push_str(" AND s.session_id IN (SELECT value FROM json_each(?))");
    binds.push(ids);
  }
  if let Some(ref role) = filters.role {
    conditions.push_str(" AND m.role=?");
    binds.push(role);
  }
  if let Some(source) = filters.source.as_ref().filter(|name| !name.is_empty()) {
    conditions.push_str(" AND s.source = ?");
    binds.push(source);
  }
  if let Some(path) = filters.workspace_path.as_ref().filter(|path| !path.is_empty()) {
    conditions.push_str(" AND s.workspace_path = ?");
    binds.push(path);
  }
  // Apply all restrictions before ranking so other projects cannot crowd out eligible results.
  // Rank compact rows first. Only the three best excerpts per session on this page need message
  // text.
  let sql = format!(
    "WITH matches AS MATERIALIZED (
       SELECT m.rowid AS rid,m.session_id AS sid,m.msg_index AS pos,m.rank AS score
       FROM messages_fts m JOIN sessions s ON s.session_id=m.session_id
       LEFT JOIN message_times t ON t.session_id=m.session_id AND t.msg_index=m.msg_index
       WHERE messages_fts MATCH ?{conditions}
     ), grouped AS MATERIALIZED (
       SELECT sid, MIN(score) AS best, COUNT(*) AS n FROM matches GROUP BY sid
     ), page AS MATERIALIZED (
       SELECT * FROM grouped ORDER BY best,sid LIMIT ? OFFSET ?
     ), ranked AS MATERIALIZED (
       SELECT m.rid,p.sid,p.best,p.n,row_number() OVER(PARTITION BY p.sid ORDER BY m.score,m.pos) AS place
       FROM matches m JOIN page p ON m.sid=p.sid
     ), excerpts AS MATERIALIZED (
       SELECT r.sid,r.best,r.n,r.place,m.role,m.msg_index,
         snippet(messages_fts,3,'<mark>','</mark>','…',12) AS excerpt
       FROM ranked r CROSS JOIN messages_fts m
       WHERE r.place<=? AND m.rowid=r.rid AND messages_fts MATCH ?
     )
     SELECT e.sid,e.role,e.best,e.excerpt,s.source,s.workspace_id,s.workspace_path,s.title,s.model,s.date,s.on_disk,e.msg_index,e.n,total
     FROM (SELECT COUNT(*) AS total FROM grouped)
     LEFT JOIN excerpts e ON 1 LEFT JOIN sessions s ON s.session_id=e.sid ORDER BY e.best,e.sid,e.place"
  );
  binds.push(&limit);
  binds.push(&offset);
  binds.push(&SNIPPETS_PER_SESSION);
  binds.push(&expression);
  let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
  let mut rows = statement.query(binds.as_slice()).map_err(|error| error.to_string())?;
  let mut page = SearchResults {
    query: expression,
    ..SearchResults::default()
  };
  while let Some(row) = rows.next().map_err(|error| error.to_string())? {
    read_match(&mut page, row).map_err(|error| error.to_string())?;
  }
  Ok(page)
}

/// An empty page still returns the total for pagination.
#[allow(
  clippy::single_call_fn,
  reason = "The row decoder keeps SQLite column types separate from pagination."
)]
fn read_match(page: &mut SearchResults, row: &rusqlite::Row<'_>) -> rusqlite::Result<()> {
  page.total = row.get(13)?;
  let Some(id) = row.get::<_, Option<String>>(0)? else {
    return Ok(());
  };
  if page.hits.last().is_none_or(|hit| hit.session_id != id) {
    page.hits.push(SearchHit {
      session_id:     id,
      score:          row.get(2)?,
      source:         row.get(4)?,
      workspace_id:   row.get::<_, Option<String>>(5)?.unwrap_or_default(),
      workspace_path: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
      title:          row.get::<_, Option<String>>(7)?.unwrap_or_default(),
      model:          row.get::<_, Option<String>>(8)?.unwrap_or_default(),
      date:           row.get::<_, Option<i64>>(9)?.unwrap_or_default(),
      on_disk:        row.get(10)?,
      match_count:    row.get(12)?,
      snippets:       Vec::new(),
    });
  }
  if let Some(hit) = page.hits.last_mut() {
    hit.snippets.push(Snippet {
      position: row.get(11)?,
      role:     row.get::<_, Option<String>>(1)?.unwrap_or_default(),
      text:     row.get::<_, Option<String>>(3)?.unwrap_or_default(),
    });
  }
  Ok(())
}

/// Count active and archived sessions in one snapshot.
pub(in crate::backend) fn index_stats(conn: &Connection) -> Result<IndexStats, String> {
  conn
    .query_row(
      "SELECT COUNT(*), COALESCE(SUM(message_count), 0), COALESCE(SUM(on_disk), 0), MAX(indexed_at) FROM sessions",
      [],
      |row| {
        let count = |column: usize| {
          let stored: i64 = row.get(column)?;
          u64::try_from(stored).map_err(|_error| rusqlite::Error::IntegralValueOutOfRange(column, stored))
        };
        let session_count = count(0)?;
        let on_disk_count = count(2)?;
        Ok(IndexStats {
          session_count,
          message_count: count(1)?,
          on_disk_count,
          archived_count: session_count.saturating_sub(on_disk_count),
          last_indexed_at: row.get(3)?,
        })
      },
    )
    .map_err(|error| format!("index stats: {error}"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::search::db;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn filters_intersect_before_paging_and_snippet_limits_keep_the_full_count() -> TestResult {
    let conn = db::open_in_memory()?;
    conn.execute_batch(
      "INSERT INTO sessions (session_id, source, workspace_path) VALUES
       ('one','unified','/proj'), ('two','ide','/proj'), ('three','unified','/other');
       INSERT INTO messages_fts (session_id,role,msg_index,content) VALUES
       ('one','user',0,'needle a'), ('one','assistant',1,'needle b'),
       ('one','user',2,'needle c'), ('one','assistant',3,'needle d'),
       ('two','user',0,'needle e'), ('three','user',0,'needle f');",
    )?;
    let mut filters = SearchFilters {
      source: Some("unified".into()),
      workspace_path: Some("/proj".into()),
      ..SearchFilters::default()
    };
    let page = search(&conn, "needle", &filters, 1, 0)?;
    equal(page.total, 1)?;
    let [ref hit] = *page.hits.as_slice() else {
      return Err("expected exactly one matching project".into());
    };
    equal(hit.session_id.as_str(), "one")?;
    equal(hit.match_count, 4)?;
    equal(hit.snippets.len(), 3)?;
    for snippet in &hit.snippets {
      equal(snippet.text.contains("<mark>needle</mark>"), true)?;
    }
    filters.source = Some(String::new());
    equal(search(&conn, "needle", &filters, 1, 0)?.total, 2)?;
    filters.workspace_path = Some(String::new());
    let last = search(&conn, "needle", &filters, 2, 2)?;
    equal(last.total, 3)?;
    equal(last.hits.len(), 1)
  }

  #[test]
  fn selected_messages_survive_hundreds_of_better_matches_elsewhere() -> TestResult {
    let conn = db::open_in_memory()?;
    conn.execute_batch(
      "INSERT INTO sessions(session_id,source) VALUES('chosen','cli'),('other','cli');
    WITH RECURSIVE counts(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM counts WHERE n<900)
    INSERT INTO messages_fts SELECT 'other','user',n,'needle' FROM counts;
    INSERT INTO messages_fts VALUES ('chosen','user',0,'a needle in a haystack'),('chosen','assistant',1,'other \
       needle'),('chosen','user',2,'old needle');
    INSERT INTO message_times VALUES('chosen',0,100),('chosen',1,110),('chosen',2,90);",
    )?;
    let filters = SearchFilters {
      ids: Some(r#"["chosen"]"#.to_owned()),
      role: Some("user".into()),
      interval: Some([100, 120]),
      ..SearchFilters::default()
    };
    let found = search(&conn, "needle", &filters, 10, 0)?;
    let hit = found.hits.first().ok_or("missing selected result")?;
    equal(
      (found.total, hit.match_count, hit.snippets.first().map(|snippet| snippet.position)),
      (1, 1, Some(0)),
    )
  }

  #[test]
  fn quoted_phrase_search_end_to_end() -> TestResult {
    let conn = db::open_in_memory()?;
    conn.execute_batch(
      "INSERT INTO sessions (session_id, source, on_disk, message_count) VALUES ('s1','unified',1,2);
       INSERT INTO messages_fts (session_id, role, msg_index, content) VALUES
       ('s1','user',0,'please help with the login error handling'),
       ('s1','assistant',1,'the error at login was noisy');",
    )?;
    for (phrase, expected) in [("\"login error\"", 1), ("\"login err\"", 1), ("\"error login\"", 0)] {
      let results = search(&conn, phrase, &SearchFilters::default(), 10, 0)?;
      equal(results.query, format!("{phrase}*"))?;
      equal((phrase, results.hits.len()), (phrase, expected))?;
    }
    Ok(())
  }

  #[test]
  fn build_match_terms_are_prefix_and_anded() -> TestResult {
    equal(build_match("hello world").as_deref(), Some("\"hello\"* \"world\"*"))
  }

  #[test]
  fn adjacent_phrases_preserve_the_words_on_both_sides() -> TestResult {
    equal(
      build_match(r#"before"inside phrase"after"#).as_deref(),
      Some(r#""before"* "inside phrase"* "after"*"#),
    )
  }

  #[test]
  fn build_match_preserves_quoted_phrases() -> TestResult {
    equal(build_match("\"exact phrase\" foo").as_deref(), Some("\"exact phrase\"* \"foo\"*"))
  }

  #[test]
  fn build_match_quoted_multiword_is_single_phrase() -> TestResult {
    equal(
      build_match("\"database connection pool\"").as_deref(),
      Some("\"database connection pool\"*"),
    )
  }

  #[test]
  fn build_match_normalizes_smart_quotes() -> TestResult {
    equal(build_match("\u{201C}login error\u{201D}").as_deref(), Some("\"login error\"*"))
  }

  #[test]
  fn build_match_empty_or_punctuation_is_none() -> TestResult {
    equal(build_match(""), None)?;
    equal(build_match("   "), None)?;
    equal(build_match("and").as_deref(), Some("\"and\"*"))
  }

  #[test]
  fn build_match_never_produces_unbalanced_quotes() -> TestResult {
    for input in ["foo\"bar", "a\"b\"c", "\"unclosed phrase", "he said \"hi\""] {
      let expression = build_match(input).ok_or(input)?;
      let quotes = expression.chars().filter(|&symbol| symbol == '"').count();
      equal((input, quotes.is_multiple_of(2)), (input, true))?;
    }
    Ok(())
  }
}
