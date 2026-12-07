-- 1.0.1: `scopes` was checked with a closure, `$value.all(|$s| …)`. SurrealDB 4 refuses to run
-- a closure in a definition made by a non-root user (the definition carries an AUTH LIMIT),
-- and `cairn migrate` runs as Cairn's database user, so every token insert failed with
-- "IR entry point not implemented: … under an AUTH LIMIT that makes a closure".
-- ALLINSIDE says the same thing without a closure. Never use closures in schema definitions;
-- `cairn-store/tests/schema_lint.rs` checks.
DEFINE FIELD OVERWRITE scopes ON api_token TYPE array<string>
    ASSERT $value ALLINSIDE ["capture", "read", "write", "admin"];
