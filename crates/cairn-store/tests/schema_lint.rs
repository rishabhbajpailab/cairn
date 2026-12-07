//! Native checks on `schema/*.surql` that need no database.

fn schema_files() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema");
    let mut files: Vec<(String, String)> = std::fs::read_dir(dir)
        .expect("schema dir")
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "surql"))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).expect("read")))
        .collect();
    files.sort();
    files
}

/// Statements with `--` comments removed, split on `;` (the schema has no `;` inside strings).
fn statements(sql: &str) -> Vec<String> {
    let code: String = sql.lines().map(|l| l.split("--").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    code.split(';').map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()).collect()
}

/// `cairn migrate` runs as Cairn's database user, so every definition carries an AUTH LIMIT,
/// and SurrealDB 4 refuses to run a closure under one ("… under an AUTH LIMIT that makes a
/// closure"). The definition is accepted; it's every write it guards that fails. 1.0.0 shipped
/// `api_token.scopes` with one, and creating a token failed in production.
#[test]
fn no_closures_in_schema_definitions() {
    let mut bad = Vec::new();
    for (name, sql) in schema_files() {
        for stmt in statements(&sql) {
            if stmt.to_ascii_uppercase().starts_with("DEFINE") && stmt.contains("|$") {
                bad.push(format!("{name}: {stmt}"));
            }
        }
    }
    assert!(bad.is_empty(), "closures in schema definitions fail under a database user:\n{}", bad.join("\n"));
}

#[test]
fn migration_names_are_ordered_and_unique() {
    let names: Vec<String> = schema_files().into_iter().map(|(n, _)| n).collect();
    assert!(!names.is_empty());
    let prefixes: Vec<&str> = names.iter().map(|n| n.split('_').next().unwrap_or("")).collect();
    let mut sorted = prefixes.clone();
    sorted.dedup();
    assert_eq!(prefixes, sorted, "each schema file needs its own numeric prefix: {names:?}");
}
