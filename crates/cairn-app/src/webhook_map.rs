//! `[[webhook]].map`: turn a sender's JSON into a capture body (docs/ingest.md § Webhooks).
//!
//! A map is compiled once, when the config is parsed, so a typo in a path stops `cairn` at
//! startup instead of quietly tagging every delivery `unmapped`. Applying it is pure.
//!
//! Each mapped value is either a JSONPath (a string starting with `$`) or a literal:
//!
//! ```toml
//! map = { title = "$.issue.title", text = "$.issue.body", tags = ["github", "$.issue.labels[*].name"], type = "todo" }
//! ```
//!
//! Only a small, predictable subset of JSONPath is supported: `$`, `.name`, `['name']` or
//! `["name"]`, `[n]` (negative counts from the end) and the wildcard `.*` / `[*]`. No filters,
//! slices or recursive descent: a sender's payload is data, and the map should read like it.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::fmt;

/// Keys a map may set. Anything else is a config error.
const KEYS: [&str; 5] = ["title", "text", "tags", "type", "payload"];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("webhook map: {0}")]
pub struct MapError(String);

fn err(msg: impl Into<String>) -> MapError {
    MapError(msg.into())
}

// ───────────────────────────── JSONPath subset ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(i64),
    Wildcard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonPath {
    raw: String,
    steps: Vec<Step>,
}

impl fmt::Display for JsonPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl JsonPath {
    pub fn parse(raw: &str) -> Result<Self, MapError> {
        let bad = |why: &str| err(format!("bad JSONPath {raw:?}: {why}"));
        let rest = raw.strip_prefix('$').ok_or_else(|| bad("must start with `$`"))?;
        let chars: Vec<char> = rest.chars().collect();
        let mut steps = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '.' => {
                    i += 1;
                    if chars.get(i) == Some(&'.') {
                        return Err(bad("recursive descent (`..`) isn't supported"));
                    }
                    if chars.get(i) == Some(&'*') {
                        steps.push(Step::Wildcard);
                        i += 1;
                        continue;
                    }
                    let start = i;
                    while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                        i += 1;
                    }
                    let name: String = chars[start..i].iter().collect();
                    if name.is_empty() {
                        return Err(bad("empty name after `.`"));
                    }
                    steps.push(Step::Key(name));
                }
                '[' => {
                    i += 1;
                    match chars.get(i) {
                        Some(&q @ ('\'' | '"')) => {
                            i += 1;
                            let mut name = String::new();
                            loop {
                                match chars.get(i) {
                                    None => return Err(bad("unterminated quoted name")),
                                    Some('\\') => {
                                        let c = chars.get(i + 1).ok_or_else(|| bad("dangling `\\`"))?;
                                        name.push(*c);
                                        i += 2;
                                    }
                                    Some(c) if *c == q => {
                                        i += 1;
                                        break;
                                    }
                                    Some(c) => {
                                        name.push(*c);
                                        i += 1;
                                    }
                                }
                            }
                            steps.push(Step::Key(name));
                        }
                        Some('*') => {
                            i += 1;
                            steps.push(Step::Wildcard);
                        }
                        _ => {
                            let start = i;
                            while i < chars.len() && chars[i] != ']' {
                                i += 1;
                            }
                            let n: String = chars[start..i].iter().collect();
                            let n = n.trim().parse::<i64>().map_err(|_| {
                                bad("brackets take a quoted name, an integer or `*` (no filters or slices)")
                            })?;
                            steps.push(Step::Index(n));
                        }
                    }
                    if chars.get(i) != Some(&']') {
                        return Err(bad("missing `]`"));
                    }
                    i += 1;
                }
                c => return Err(bad(&format!("unexpected `{c}`"))),
            }
        }
        Ok(Self { raw: raw.to_string(), steps })
    }

    /// Every value the path selects, in document order. Missing keys select nothing.
    pub fn select<'a>(&self, root: &'a Value) -> Vec<&'a Value> {
        let mut cur = vec![root];
        for step in &self.steps {
            let mut next = Vec::new();
            for v in cur {
                match (step, v) {
                    (Step::Key(k), Value::Object(o)) => next.extend(o.get(k)),
                    (Step::Index(n), Value::Array(a)) => {
                        let idx =
                            if *n < 0 { a.len().checked_sub(n.unsigned_abs() as usize) } else { Some(*n as usize) };
                        next.extend(idx.and_then(|i| a.get(i)));
                    }
                    (Step::Wildcard, Value::Array(a)) => next.extend(a.iter()),
                    (Step::Wildcard, Value::Object(o)) => next.extend(o.values()),
                    _ => {}
                }
            }
            cur = next;
        }
        cur
    }
}

// ───────────────────────────── the map ─────────────────────────────

/// A path into the sender's JSON, or a fixed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Path(JsonPath),
    Literal(Value),
}

impl Source {
    fn compile(key: &str, v: &toml::Value) -> Result<Self, MapError> {
        match v {
            toml::Value::String(s) if s.starts_with('$') => Ok(Self::Path(JsonPath::parse(s)?)),
            toml::Value::String(s) => Ok(Self::Literal(Value::String(s.clone()))),
            toml::Value::Integer(n) => Ok(Self::Literal(Value::from(*n))),
            toml::Value::Float(n) => Ok(Self::Literal(Value::from(*n))),
            toml::Value::Boolean(b) => Ok(Self::Literal(Value::Bool(*b))),
            _ => Err(err(format!("`{key}` must be a JSONPath (\"$…\") or a plain value"))),
        }
    }

    fn values<'a>(&'a self, root: &'a Value) -> Vec<&'a Value> {
        match self {
            Self::Path(p) => p.select(root),
            Self::Literal(v) => vec![v],
        }
    }

    /// The first selected value that reads as text (strings, numbers and booleans).
    fn first_text(&self, root: &Value) -> Option<String> {
        self.values(root).into_iter().find_map(scalar_text).filter(|s| !s.trim().is_empty())
    }
}

fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A compiled `[[webhook]].map`. Empty means "store the delivery as-is, tagged `unmapped`".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebhookMap {
    title: Option<Source>,
    text: Option<Source>,
    tags: Vec<Source>,
    item_type: Option<Source>,
    payload: Vec<(String, Source)>,
}

impl TryFrom<toml::Table> for WebhookMap {
    type Error = MapError;

    fn try_from(t: toml::Table) -> Result<Self, MapError> {
        let mut m = Self::default();
        for (k, v) in &t {
            match k.as_str() {
                "title" => m.title = Some(Source::compile(k, v)?),
                "text" => m.text = Some(Source::compile(k, v)?),
                "type" => m.item_type = Some(Source::compile(k, v)?),
                "tags" => {
                    m.tags = match v {
                        toml::Value::Array(a) => a.iter().map(|e| Source::compile(k, e)).collect::<Result<_, _>>()?,
                        other => vec![Source::compile(k, other)?],
                    }
                }
                "payload" => {
                    let toml::Value::Table(p) = v else {
                        return Err(err("`payload` must be a table of field = JSONPath or value"));
                    };
                    m.payload = p
                        .iter()
                        .map(|(f, s)| Ok((f.clone(), Source::compile(&format!("payload.{f}"), s)?)))
                        .collect::<Result<_, MapError>>()?;
                }
                other => return Err(err(format!("unknown key `{other}` (expected one of {})", KEYS.join(", ")))),
            }
        }
        Ok(m)
    }
}

impl<'de> Deserialize<'de> for WebhookMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = toml::Table::deserialize(d)?;
        Self::try_from(t).map_err(serde::de::Error::custom)
    }
}

impl WebhookMap {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Build the capture body `{ text, tags, type?, payload?, raw }` for one delivery from
    /// `source`. When the map yields neither text nor a payload, the whole delivery becomes the
    /// text and the capture is tagged `unmapped` and with the source name, so nothing is lost
    /// and it's easy to find and fix the map. `raw` keeps the delivery either way.
    pub fn apply(&self, source: &str, raw: &Value) -> Value {
        let title = self.title.as_ref().and_then(|s| s.first_text(raw));
        let body = self.text.as_ref().and_then(|s| s.first_text(raw));
        // The title is the first line of `text` (types derive it from there), so a mapped
        // title goes on top rather than into a field the type may not have.
        let text = match (title, body) {
            (Some(t), Some(b)) => Some(format!("{}\n\n{b}", t.trim())),
            (t, b) => t.or(b),
        };
        let payload: Map<String, Value> = self
            .payload
            .iter()
            .filter_map(|(f, s)| s.values(raw).into_iter().find(|v| !v.is_null()).map(|v| (f.clone(), v.clone())))
            .collect();

        if text.is_none() && payload.is_empty() {
            let text = match raw {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            return serde_json::json!({ "text": text, "tags": ["unmapped", source], "raw": raw });
        }

        let mut tags = Vec::new();
        for s in &self.tags {
            for v in s.values(raw) {
                match v {
                    Value::Array(a) => tags.extend(a.iter().filter_map(scalar_text)),
                    v => tags.extend(scalar_text(v)),
                }
            }
        }
        tags.retain(|t| !t.trim().is_empty());

        let mut out = Map::new();
        if let Some(t) = text {
            out.insert("text".into(), Value::String(t));
        }
        out.insert("tags".into(), Value::from(tags));
        if let Some(t) = self.item_type.as_ref().and_then(|s| s.first_text(raw)) {
            out.insert("type".into(), Value::String(t));
        }
        if !payload.is_empty() {
            out.insert("payload".into(), Value::Object(payload));
        }
        out.insert("raw".into(), raw.clone());
        Value::Object(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(toml_src: &str) -> WebhookMap {
        let t: toml::Table = toml::from_str(toml_src).unwrap();
        WebhookMap::try_from(t).unwrap()
    }

    fn sel(path: &str, v: &Value) -> Vec<Value> {
        JsonPath::parse(path).unwrap().select(v).into_iter().cloned().collect()
    }

    #[test]
    fn paths_select_keys_indexes_and_wildcards() {
        let v = json!({ "a": { "b c": [10, 20, 30], "d": "x" }, "list": [{ "n": "p" }, { "n": "q" }, { "m": 1 }] });
        assert_eq!(sel("$", &v), vec![v.clone()]);
        assert_eq!(sel("$.a.d", &v), vec![json!("x")]);
        assert_eq!(sel("$['a']['b c'][1]", &v), vec![json!(20)]);
        assert_eq!(sel("$[\"a\"].d", &v), vec![json!("x")]);
        assert_eq!(sel("$.a['b c'][-1]", &v), vec![json!(30)]);
        assert_eq!(sel("$.list[*].n", &v), vec![json!("p"), json!("q")]);
        assert_eq!(sel("$.list.*.n", &v), vec![json!("p"), json!("q")]);
        assert!(sel("$.missing.deeper", &v).is_empty());
        assert!(sel("$.a.d[0]", &v).is_empty(), "indexing a string selects nothing");
        assert!(sel("$.a['b c'][-4]", &v).is_empty());
        assert!(sel("$.a['b c'][7]", &v).is_empty());
    }

    #[test]
    fn unsupported_or_broken_paths_are_rejected() {
        for p in ["a.b", "$..a", "$.", "$[?(@.x)]", "$[1:2]", "$['open", "$[0", "$x", "$.a[]"] {
            assert!(JsonPath::parse(p).is_err(), "{p} should be rejected");
        }
        assert_eq!(JsonPath::parse("$['it\\'s']").unwrap().steps, vec![Step::Key("it's".into())]);
    }

    #[test]
    fn config_errors_name_the_problem() {
        let t: toml::Table = toml::from_str(r#"titel = "$.x""#).unwrap();
        assert!(WebhookMap::try_from(t).unwrap_err().to_string().contains("unknown key `titel`"));
        let t: toml::Table = toml::from_str(r#"text = "$..x""#).unwrap();
        assert!(WebhookMap::try_from(t).unwrap_err().to_string().contains("recursive descent"));
        let t: toml::Table = toml::from_str(r#"payload = "$.x""#).unwrap();
        assert!(WebhookMap::try_from(t).is_err());
    }

    #[test]
    fn github_issue_maps_title_text_tags_and_type() {
        let m = map(r#"
            title = "$.issue.title"
            text = "$.issue.body"
            tags = ["github", "$.issue.labels[*].name", "$.repository.name"]
            type = "todo"
        "#);
        let raw = json!({
            "action": "opened",
            "issue": { "title": "Fix login", "body": "Steps:\n1. open", "labels": [{ "name": "bug" }, { "name": "p1" }] },
            "repository": { "name": "cairn" }
        });
        let out = m.apply("github", &raw);
        assert_eq!(out["text"], "Fix login\n\nSteps:\n1. open");
        assert_eq!(out["tags"], json!(["github", "bug", "p1", "cairn"]));
        assert_eq!(out["type"], "todo");
        assert_eq!(out["raw"], raw, "the delivery is kept");
        assert!(out.get("payload").is_none());
    }

    #[test]
    fn title_or_text_alone_is_enough_and_scalars_read_as_text() {
        let raw = json!({ "t": "only a title", "n": 42, "blank": "  " });
        assert_eq!(map(r#"title = "$.t""#).apply("s", &raw)["text"], "only a title");
        assert_eq!(map(r#"text = "$.n""#).apply("s", &raw)["text"], "42");
        // A blank mapped field doesn't count; text falls through to the title.
        assert_eq!(
            map(r#"title = "$.t"
text = "$.blank""#)
            .apply("s", &raw)["text"],
            "only a title"
        );
        // Tags given as a single path whose value is an array.
        let raw = json!({ "text": "x", "labels": ["a", "b", 3] });
        assert_eq!(
            map(r#"text = "$.text"
tags = "$.labels""#)
            .apply("s", &raw)["tags"],
            json!(["a", "b", "3"])
        );
    }

    #[test]
    fn payload_fields_map_for_typed_items() {
        let m = map(r#"
            type = "$.kind"
            payload = { text = "$.what", due = "$.when", priority = 2, notes = "$.missing" }
        "#);
        let raw = json!({ "kind": "todo", "what": "renew registration", "when": "2026-12-15T09:00:00Z" });
        let out = m.apply("cal", &raw);
        assert_eq!(out["type"], "todo");
        assert_eq!(
            out["payload"],
            json!({ "text": "renew registration", "due": "2026-12-15T09:00:00Z", "priority": 2 })
        );
        assert!(out.get("text").is_none());
    }

    #[test]
    fn nothing_mapped_keeps_the_whole_delivery_tagged_unmapped() {
        let raw = json!({ "something": "else" });
        for m in [
            WebhookMap::default(),
            map(r#"title = "$.title"
text = "$.body"
tags = ["x"]"#),
        ] {
            let out = m.apply("github", &raw);
            assert_eq!(out["text"], raw.to_string());
            assert_eq!(out["tags"], json!(["unmapped", "github"]));
            assert_eq!(out["raw"], raw);
        }
        // A non-JSON delivery arrives as a string and becomes the text as-is.
        let out = WebhookMap::default().apply("ifttt", &json!("plain words"));
        assert_eq!(out["text"], "plain words");
        assert!(WebhookMap::default().is_empty());
    }
}
