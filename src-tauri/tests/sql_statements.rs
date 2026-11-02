//! Every SQL statement in the source compiles against the real, migrated schema.
//!
//! The database layer is rusqlite (SQLx cannot share a dependency graph with it: both link the
//! native `sqlite3` library, and their `libsqlite3-sys` ranges do not overlap). This test gives the
//! main thing SQLx's query macros give: a typo in a table or column name, or a syntax error in a
//! rarely-run query, fails the build instead of failing in front of a user.
//!
//! It finds SQL by scanning the source for string literals that start with an uppercase SQL verb,
//! so new queries are covered without registering them anywhere. Statements built with `format!`
//! use a few known placeholders; an unknown one fails the test rather than being skipped.

use std::{
    fs,
    path::{Path, PathBuf},
};

use ai_companion_lib::storage::Db;
use regex::Regex;

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Undo the escapes a Rust string literal applies, including `\` + newline continuations.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('\\') => out.push('\\'),
            Some('\n') => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

struct Found {
    file: String,
    sql: String,
}

fn statements() -> Vec<Found> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);

    let literal = Regex::new(r##"(?s)r#"(.*?)"#|"((?:[^"\\]|\\.)*)""##).unwrap();
    let verb = Regex::new(r"^(SELECT|INSERT|UPDATE|DELETE|WITH|REPLACE)\s").unwrap();
    let clause = Regex::new(r"\b(FROM|INTO|SET|VALUES)\b").unwrap();
    // rustfmt may wrap a long constant onto the next line.
    let column_list = Regex::new(r#"const COLUMNS: &str =\s*"([^"]*)";"#).unwrap();
    let placeholder = Regex::new(r"\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap();

    let mut found = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let name = file.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        let columns = column_list.captures(&text).map(|c| c[1].to_string());
        for cap in literal.captures_iter(&text) {
            let raw = cap.get(1).map_or_else(|| unescape(&cap[2]), |m| m.as_str().to_string());
            let sql = raw.trim();
            if !verb.is_match(sql) || !clause.is_match(sql) {
                continue;
            }
            let expanded = placeholder.replace_all(sql, |p: &regex::Captures| match &p[1] {
                "COLUMNS" => columns.clone().unwrap_or_else(|| panic!("{name}: {{COLUMNS}} without a `const COLUMNS`")),
                // The prefixed form `list` builds: every column qualified with the table alias `c`.
                "cols" => columns
                    .clone()
                    .unwrap_or_else(|| panic!("{name}: {{cols}} without a `const COLUMNS`"))
                    .split(", ")
                    .map(|c| format!("c.{c}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                "archived_filter" => "AND c.archived = 0".to_string(),
                other => panic!(
                    "{name}: SQL uses the placeholder {{{other}}}, which tests/sql_statements.rs cannot expand. \
                     Teach it how, or write the statement as a plain literal.\n{sql}"
                ),
            });
            found.push(Found { file: name.clone(), sql: expanded.into_owned() });
        }
    }
    found
}

#[test]
fn every_sql_statement_compiles_against_the_migrated_schema() {
    let all = statements();
    // A scanner that quietly finds nothing would make this test meaningless.
    assert!(all.len() >= 30, "expected to find the app's SQL, found only {} statements", all.len());
    let files: std::collections::BTreeSet<_> = all.iter().map(|f| f.file.as_str()).collect();
    for expected in
        ["storage/conversations.rs", "storage/messages.rs", "storage/kv.rs", "storage/audit.rs", "storage/recovery.rs"]
    {
        assert!(files.contains(expected), "no statements found in {expected}; found in {files:?}");
    }

    let db = Db::open_in_memory().unwrap();
    let failures: Vec<String> = db
        .with(|conn| {
            Ok(all
                .iter()
                .filter_map(|f| {
                    conn.prepare(&f.sql).err().map(|e| format!("{}: {e}\n    {}", f.file, f.sql.replace('\n', " ")))
                })
                .collect())
        })
        .unwrap();
    assert!(
        failures.is_empty(),
        "{} statement(s) do not compile against the schema:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn the_scanner_really_catches_a_misspelled_column() {
    // Guards the guard: the same preparation step must reject a typo.
    let db = Db::open_in_memory().unwrap();
    let outcome = db
        .with(|conn| {
            Ok(conn.prepare("SELECT titel FROM conversations WHERE id = ?1").map(|_| ()).map_err(|e| e.to_string()))
        })
        .unwrap();
    assert!(outcome.is_err_and(|e| e.contains("titel")));
}

#[test]
fn statements_found_in_the_source_include_the_templated_ones() {
    let all = statements();
    assert!(
        all.iter().any(|f| f.sql.contains("c.updated_at DESC") && f.sql.contains("c.title")),
        "templated list query not expanded"
    );
    assert!(all.iter().any(|f| f.sql.contains("ON CONFLICT")), "upserts not found");
}
