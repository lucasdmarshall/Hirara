//! Column profiles for CSV, TSV, JSON and JSONL. Quantiles use the whole column
//! until 20,000 numeric values, then a reservoir. Above that cap they can differ
//! from NumPy because the sample is not CPython's Mersenne Twister. xlsx and
//! parquet stay on the Python readers.
use crate::text;
use blake2::{Blake2b, Digest};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const RESERVOIR: usize = 20_000;
const TOP_KEYS: usize = 10_000;
const DISTINCT_CAP: usize = 100_000;
const DUP_CAP: usize = 5_000_000;

pub fn run(v: &Value) -> Result<Value, String> {
    let max_rows = v
        .get("max_rows")
        .and_then(Value::as_u64)
        .unwrap_or(2_000_000) as usize;
    let max_columns = v.get("max_columns").and_then(Value::as_u64).unwrap_or(500) as usize;
    let sample_rows = v.get("sample_rows").and_then(Value::as_u64).unwrap_or(5) as usize;
    if let Some(records) = v.get("records") {
        return Ok(profile_records(
            records,
            "records",
            max_rows,
            max_columns,
            sample_rows,
        ));
    }
    let path = text(v, "path")?;
    let fmt = v.get("format").and_then(Value::as_str).unwrap_or("auto");
    if matches!(fmt, "xlsx" | "parquet") {
        return Ok(json!({"fallback": true}));
    }
    match profile_path(path, fmt, v, max_rows, max_columns, sample_rows) {
        Ok(value) => Ok(value),
        Err(error) => Ok(json!({"error": error})),
    }
}

fn patterns() -> (&'static Regex, &'static Regex, &'static Regex) {
    static INT: OnceLock<Regex> = OnceLock::new();
    static FLOAT: OnceLock<Regex> = OnceLock::new();
    static DATE: OnceLock<Regex> = OnceLock::new();
    (
        INT.get_or_init(|| Regex::new(r"^[+-]?\d+$").unwrap()),
        FLOAT.get_or_init(|| Regex::new(r"^[+-]?(\d+\.\d*|\.\d+|\d+)([eE][+-]?\d+)?$").unwrap()),
        DATE.get_or_init(|| {
            Regex::new(
                r"^\d{4}-\d{2}-\d{2}([T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?)?$",
            )
            .unwrap()
        }),
    )
}

fn nulls(text: &str) -> bool {
    matches!(
        text,
        "" | "na" | "n/a" | "null" | "none" | "nan" | "-" | "#n/a" | "nil" | "undefined"
    )
}

#[derive(Clone)]
enum Cell {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

fn classify_text(text: &str) -> (String, Option<f64>, String) {
    let trimmed = text.trim();
    let low = trimmed.to_ascii_lowercase();
    if nulls(&low) {
        return ("null".into(), None, String::new());
    }
    if low == "true" || low == "false" {
        return ("boolean".into(), None, low);
    }
    let (int_rx, float_rx, date_rx) = patterns();
    if int_rx.is_match(trimmed) {
        let digits = trimmed.trim_start_matches(['+', '-']);
        if (digits.len() > 1 && digits.starts_with('0')) || digits.len() > 15 {
            return ("code".into(), None, trimmed.to_string());
        }
        return ("integer".into(), trimmed.parse().ok(), trimmed.to_string());
    }
    if float_rx.is_match(trimmed) {
        return ("float".into(), trimmed.parse().ok(), trimmed.to_string());
    }
    if date_rx.is_match(trimmed) {
        return ("date".into(), None, trimmed.to_string());
    }
    ("string".into(), None, trimmed.to_string())
}

fn classify_cell(cell: &Cell) -> (String, Option<f64>, String) {
    match cell {
        Cell::Null => ("null".into(), None, String::new()),
        Cell::Bool(b) => (
            "boolean".into(),
            None,
            if *b { "true" } else { "false" }.into(),
        ),
        Cell::Int(n) => ("integer".into(), Some(*n as f64), n.to_string()),
        Cell::Float(n) if !n.is_finite() => ("null".into(), None, String::new()),
        Cell::Float(n) => ("float".into(), Some(*n), n.to_string()),
        Cell::Text(s) => classify_text(s),
    }
}

struct Column {
    name: String,
    count: usize,
    nulls: usize,
    kinds: HashMap<String, usize>,
    n: usize,
    mean: f64,
    m2: f64,
    min: Option<f64>,
    max: Option<f64>,
    zeros: usize,
    negatives: usize,
    sample: Vec<f64>,
    rng: u64,
    top: HashMap<String, usize>,
    top_order: Vec<String>,
    distinct: HashSet<String>,
    distinct_capped: bool,
    len_min: Option<usize>,
    len_max: usize,
    len_sum: usize,
    date_min: Option<String>,
    date_max: Option<String>,
    examples: Vec<String>,
}

impl Column {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            count: 0,
            nulls: 0,
            kinds: HashMap::new(),
            n: 0,
            mean: 0.0,
            m2: 0.0,
            min: None,
            max: None,
            zeros: 0,
            negatives: 0,
            sample: Vec::new(),
            rng: (name.len() as u64).wrapping_mul(0x9E3779B97F4A7C15),
            top: HashMap::new(),
            top_order: Vec::new(),
            distinct: HashSet::new(),
            distinct_capped: false,
            len_min: None,
            len_max: 0,
            len_sum: 0,
            date_min: None,
            date_max: None,
            examples: Vec::new(),
        }
    }

    fn add(&mut self, cell: &Cell) {
        self.count += 1;
        let (kind, number, text) = classify_cell(cell);
        if kind == "null" {
            self.nulls += 1;
            return;
        }
        *self.kinds.entry(kind.clone()).or_insert(0) += 1;
        if self.examples.len() < 3 && !self.examples.contains(&text) {
            self.examples.push(text.chars().take(80).collect());
        }
        if let Some(x) = number.filter(|x| x.is_finite()) {
            self.number(x);
        }
        if kind == "date" && (self.date_min.as_ref().is_none_or(|m| text < *m)) {
            self.date_min = Some(text.clone());
        }
        if kind == "date" && (self.date_max.as_ref().is_none_or(|m| text > *m)) {
            self.date_max = Some(text.clone());
        }
        let length = text.chars().count();
        self.len_min = Some(self.len_min.map(|m| m.min(length)).unwrap_or(length));
        self.len_max = self.len_max.max(length);
        self.len_sum += length;
        if self.top.contains_key(&text) || self.top.len() < TOP_KEYS {
            if !self.top.contains_key(&text) {
                self.top_order.push(text.clone());
            }
            *self.top.entry(text.clone()).or_insert(0) += 1;
        }
        if !self.distinct_capped {
            self.distinct.insert(text);
            if self.distinct.len() >= DISTINCT_CAP {
                self.distinct_capped = true;
            }
        }
    }

    fn number(&mut self, x: f64) {
        self.n += 1;
        let delta = x - self.mean;
        self.mean += delta / self.n as f64;
        self.m2 += delta * (x - self.mean);
        self.min = Some(self.min.map(|m| m.min(x)).unwrap_or(x));
        self.max = Some(self.max.map(|m| m.max(x)).unwrap_or(x));
        if x == 0.0 {
            self.zeros += 1;
        } else if x < 0.0 {
            self.negatives += 1;
        }
        if self.sample.len() < RESERVOIR {
            self.sample.push(x);
        } else {
            self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = (self.rng >> 33) as usize % self.n;
            if j < RESERVOIR {
                self.sample[j] = x;
            }
        }
    }

    fn inferred(&self) -> String {
        let filled = self.count - self.nulls;
        if filled == 0 {
            return "empty".into();
        }
        let mut kinds = self.kinds.clone();
        if kinds.get("code").copied().unwrap_or(0) > 0 {
            let code = kinds.get("code").copied().unwrap_or(0);
            let integer = kinds.get("integer").copied().unwrap_or(0);
            if code + integer == filled {
                return "string".into();
            }
            *kinds.entry("string".into()).or_insert(0) += code;
            kinds.remove("code");
        }
        let integer = kinds.get("integer").copied().unwrap_or(0);
        let float = kinds.get("float").copied().unwrap_or(0);
        let numeric = integer + float;
        if integer == filled {
            return "integer".into();
        }
        if numeric == filled {
            return "float".into();
        }
        for kind in ["boolean", "date", "string"] {
            if kinds.get(kind).copied().unwrap_or(0) == filled {
                return kind.into();
            }
        }
        let (top_kind, top_n) = kinds
            .iter()
            .max_by_key(|(_, n)| *n)
            .map(|(k, n)| (k.clone(), *n))
            .unwrap_or(("mixed".into(), 0));
        if filled > 0 && numeric as f64 / filled as f64 >= 0.95 {
            return "float (mixed)".into();
        }
        if filled > 0 && top_n as f64 / filled as f64 >= 0.95 {
            return format!("{top_kind} (mixed)");
        }
        "mixed".into()
    }

    fn report(&self) -> Value {
        let filled = self.count - self.nulls;
        let kind = self.inferred();
        let mut top: Vec<(&String, &usize)> = self.top.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let mut out = json!({
            "name": self.name,
            "type": kind,
            "count": self.count,
            "nulls": self.nulls,
            "null_pct": if self.count == 0 { 0.0 } else { (10000.0 * self.nulls as f64 / self.count as f64).round() / 100.0 },
            "distinct": self.distinct.len(),
            "distinct_is_lower_bound": self.distinct_capped,
            "top_values": if filled == 0 { Vec::<Value>::new() } else {
                top.into_iter().take(5).map(|(v, c)| json!({
                    "value": v,
                    "count": c,
                    "pct": (10000.0 * *c as f64 / filled as f64).round() / 100.0,
                })).collect()
            },
            "examples": self.examples,
        });
        if kind.starts_with("mixed") || kind.contains("(mixed)") {
            out["type_counts"] = json!(self.kinds);
        }
        if self.n > 0 && !kind.starts_with("string") {
            let mut sample = self.sample.clone();
            sample.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let q = [5.0, 25.0, 50.0, 75.0, 95.0].map(|p| percentile(&sample, p));
            let iqr = q[3] - q[1];
            let lo = q[1] - 1.5 * iqr;
            let hi = q[3] + 1.5 * iqr;
            let outlier_frac = if iqr > 0.0 && !sample.is_empty() {
                sample.iter().filter(|x| **x < lo || **x > hi).count() as f64 / sample.len() as f64
            } else {
                0.0
            };
            let outliers = (outlier_frac * self.n as f64).round() as i64;
            out["numeric"] = json!({
                "min": num(self.min),
                "max": num(self.max),
                "mean": num(Some(self.mean)),
                "std": num(Some(if self.n > 1 { (self.m2 / (self.n as f64 - 1.0)).sqrt() } else { 0.0 })),
                "p05": num(Some(q[0])),
                "p25": num(Some(q[1])),
                "median": num(Some(q[2])),
                "p75": num(Some(q[3])),
                "p95": num(Some(q[4])),
                "zeros": self.zeros,
                "negatives": self.negatives,
                "outliers": outliers,
                "outlier_fences": [num(Some(lo)), num(Some(hi))],
                "histogram": histogram(&sample, self.n),
                "estimated": self.n > sample.len(),
            });
        }
        if kind == "string" || kind == "mixed" || kind.starts_with("string") {
            if self.kinds.get("code").copied().unwrap_or(0) > 0 {
                out["note"] = json!("digit codes with leading zeros; treat as text, not numbers");
            }
            out["length"] = json!({
                "min": self.len_min,
                "max": self.len_max,
                "mean": if filled == 0 { Value::Null } else { json!(((self.len_sum as f64 / filled as f64) * 10.0).round() / 10.0) },
            });
        }
        if let Some(min) = &self.date_min {
            out["date_range"] = json!([min, self.date_max]);
        }
        out
    }
}

fn num(x: Option<f64>) -> Value {
    match x {
        Some(x) if x.is_finite() && x.abs() < 1e15 => {
            json!((x * 1_000_000.0).round() / 1_000_000.0)
        }
        Some(x) if x.is_finite() => json!(x),
        _ => Value::Null,
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let rank = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let w = rank - lo as f64;
    sorted[lo] * (1.0 - w) + sorted[hi] * w
}

fn histogram(sample: &[f64], n: usize) -> Vec<Value> {
    if sample.is_empty() {
        return Vec::new();
    }
    let unique = sample
        .iter()
        .map(|x| x.to_bits())
        .collect::<HashSet<_>>()
        .len();
    let bins = unique.clamp(1, 10);
    let lo = sample[0];
    let hi = *sample.last().unwrap_or(&lo);
    if (hi - lo).abs() < f64::EPSILON || bins == 1 {
        return vec![json!({"from": num(Some(lo)), "to": num(Some(hi)), "count": n})];
    }
    let width = (hi - lo) / bins as f64;
    let scale = n as f64 / sample.len() as f64;
    (0..bins)
        .map(|i| {
            let start = lo + width * i as f64;
            let end = if i + 1 == bins { hi } else { lo + width * (i as f64 + 1.0) };
            let count = sample.iter().filter(|x| **x >= start && (if i + 1 == bins { **x <= end } else { **x < end })).count();
            json!({"from": num(Some(start)), "to": num(Some(end)), "count": (count as f64 * scale).round() as i64})
        })
        .collect()
}

fn profile_rows(
    header: &[String],
    rows: impl Iterator<Item = Vec<Cell>>,
    kind: &str,
    details: Value,
    max_rows: usize,
    sample_rows: usize,
) -> Value {
    let mut cols: Vec<Column> = header.iter().map(|h| Column::new(h)).collect();
    let width = cols.len();
    let mut hashes = HashSet::new();
    let mut dup_rows = 0usize;
    let mut dup_capped = false;
    let mut ragged = 0usize;
    let mut total = 0usize;
    let mut sample = Vec::new();
    for mut row in rows {
        total += 1;
        if total > max_rows {
            continue;
        }
        if row.len() != width {
            ragged += 1;
            row.resize(width, Cell::Null);
        }
        for (col, value) in cols.iter_mut().zip(row.iter()) {
            col.add(value);
        }
        if sample.len() < sample_rows {
            let mut obj = Map::new();
            for (name, value) in header.iter().zip(row.iter()) {
                obj.insert(name.clone(), cell_json(value));
            }
            sample.push(Value::Object(obj));
        }
        if !dup_capped {
            let rendered = Value::Array(row.iter().map(cell_json).collect());
            let digest = blake2b8(&rendered.to_string());
            if !hashes.insert(digest) {
                dup_rows += 1;
            } else if hashes.len() >= DUP_CAP {
                dup_capped = true;
            }
        }
    }
    finish(
        kind, details, cols, width, total, max_rows, dup_rows, dup_capped, ragged, sample,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish(
    kind: &str,
    details: Value,
    cols: Vec<Column>,
    width: usize,
    total: usize,
    max_rows: usize,
    dup_rows: usize,
    dup_capped: bool,
    ragged: usize,
    sample: Vec<Value>,
) -> Value {
    let profiled = total.min(max_rows);
    let reports: Vec<Value> = cols.iter().map(Column::report).collect();
    let mut warnings = Vec::new();
    for report in &reports {
        let name = report["name"].as_str().unwrap_or("");
        if report["type"] == "empty" {
            warnings.push(format!("{name}: every value is empty"));
            continue;
        }
        let null_pct = report["null_pct"].as_f64().unwrap_or(0.0);
        if null_pct >= 30.0 {
            warnings.push(format!("{name}: {null_pct}% missing"));
        }
        if report["distinct"] == 1 && report["distinct_is_lower_bound"] == false {
            let value = &report["top_values"][0]["value"];
            warnings.push(format!("{name}: constant ({})", py_repr(value)));
        }
        if report["type"].as_str().unwrap_or("").contains("mixed") {
            warnings.push(format!(
                "{name}: mixed types {}",
                report.get("type_counts").unwrap_or(&Value::Null)
            ));
        }
        let filled = report["count"].as_u64().unwrap_or(0) - report["nulls"].as_u64().unwrap_or(0);
        let distinct = report["distinct"].as_u64().unwrap_or(0);
        let typ = report["type"].as_str().unwrap_or("");
        if filled > 20 && distinct == filled && matches!(typ, "integer" | "string") {
            warnings.push(format!("{name}: unique per row (likely an identifier)"));
        }
        if let Some(num) = report.get("numeric")
            && let outliers = num["outliers"].as_i64().unwrap_or(0)
            && outliers > 0
            && outliers as f64 / filled.max(1) as f64 >= 0.01
        {
            warnings.push(format!(
                "{name}: ~{outliers} outliers outside {}..{}",
                g(num["outlier_fences"][0].as_f64().unwrap_or(0.0)),
                g(num["outlier_fences"][1].as_f64().unwrap_or(0.0))
            ));
        }
    }
    if dup_rows > 0 {
        warnings.push(format!("{dup_rows} duplicate row(s)"));
    }
    if ragged > 0 {
        warnings.push(format!("{ragged} row(s) with the wrong number of fields"));
    }
    let mut lines = vec![format!(
        "{profiled} rows x {width} columns ({kind}){}",
        if total > profiled {
            format!(", {} more rows not profiled", total - profiled)
        } else {
            String::new()
        }
    )];
    for report in reports.iter().take(60) {
        let mut bits = vec![
            report["type"].as_str().unwrap_or("").to_string(),
            format!("{}% null", report["null_pct"]),
            format!(
                "{}{} distinct",
                report["distinct"],
                if report["distinct_is_lower_bound"] == true {
                    "+"
                } else {
                    ""
                }
            ),
        ];
        if let Some(n) = report.get("numeric") {
            bits.push(format!(
                "{}..{}, median {}",
                g(n["min"].as_f64().unwrap_or(0.0)),
                g(n["max"].as_f64().unwrap_or(0.0)),
                g(n["median"].as_f64().unwrap_or(0.0))
            ));
        } else if let Some(top) = report["top_values"].as_array()
            && !top.is_empty()
        {
            bits.push(format!(
                "top {}",
                top.iter()
                    .take(3)
                    .map(|t| py_repr(&t["value"]))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(range) = report.get("date_range").and_then(Value::as_array) {
            bits.push(format!(
                "{}..{}",
                range.first().and_then(Value::as_str).unwrap_or(""),
                range.get(1).and_then(Value::as_str).unwrap_or("")
            ));
        }
        lines.push(format!(
            "- {}: {}",
            report["name"].as_str().unwrap_or(""),
            bits.join("; ")
        ));
    }
    for warning in warnings.iter().take(30) {
        lines.push(format!("! {warning}"));
    }
    let mut out = json!({
        "format": kind,
        "rows": profiled,
        "rows_total": total,
        "columns": width,
        "duplicate_rows": dup_rows,
        "duplicates_is_lower_bound": dup_capped,
        "ragged_rows": ragged,
        "column_profiles": reports,
        "sample_rows": sample,
        "warnings": warnings,
        "text": lines.join("\n"),
        "truncated": total > profiled,
    });
    if let Value::Object(map) = details
        && let Some(obj) = out.as_object_mut()
    {
        for (k, v) in map {
            obj.insert(k, v);
        }
    }
    out
}

fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{s}'"),
        other => other.to_string(),
    }
}

fn g(n: f64) -> String {
    let text = format!("{n:.6}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".into()
    } else {
        trimmed.into()
    }
}

fn blake2b8(text: &str) -> u64 {
    let mut hasher = Blake2b::<blake2::digest::consts::U8>::new();
    hasher.update(text.as_bytes());
    u64::from_be_bytes(hasher.finalize().into())
}

fn cell_json(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Bool(b) => json!(b),
        Cell::Int(n) => json!(n),
        Cell::Float(n) => json!(n),
        Cell::Text(s) => Value::String(s.clone()),
    }
}

fn value_cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Null,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) => n
            .as_i64()
            .map(Cell::Int)
            .unwrap_or_else(|| Cell::Float(n.as_f64().unwrap_or(f64::NAN))),
        Value::String(s) => Cell::Text(s.clone()),
        other => Cell::Text(other.to_string()),
    }
}

fn flatten(obj: &Map<String, Value>, prefix: &str, depth: usize, out: &mut Map<String, Value>) {
    for (key, value) in obj {
        let name = format!("{prefix}{key}");
        if let Value::Object(child) = value
            && depth < 3
        {
            flatten(child, &format!("{name}."), depth + 1, out);
            continue;
        }
        out.insert(name, value.clone());
    }
}

fn profile_records(
    data: &Value,
    kind: &str,
    max_rows: usize,
    max_columns: usize,
    sample_rows: usize,
) -> Value {
    let Some(items) = data.as_array() else {
        return json!({"error": "records must be a list"});
    };
    let mut header = Vec::new();
    let mut index = HashMap::new();
    let mut flat_rows = Vec::new();
    for item in items {
        let mut flat = Map::new();
        if let Value::Object(obj) = item {
            flatten(obj, "", 0, &mut flat);
        } else {
            flat.insert("value".into(), item.clone());
        }
        for key in flat.keys() {
            if !index.contains_key(key) && header.len() < max_columns {
                index.insert(key.clone(), header.len());
                header.push(key.clone());
            }
        }
        flat_rows.push(flat);
    }
    if header.is_empty() {
        return json!({"error": "no columns found"});
    }
    let rows = flat_rows.into_iter().map(|flat| {
        header
            .iter()
            .map(|h| value_cell(flat.get(h).unwrap_or(&Value::Null)))
            .collect()
    });
    profile_rows(&header, rows, kind, json!({}), max_rows, sample_rows)
}

fn profile_path(
    path: &str,
    fmt: &str,
    v: &Value,
    max_rows: usize,
    max_columns: usize,
    sample_rows: usize,
) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let kind = detect(path, fmt, &bytes);
    if matches!(kind.as_str(), "xlsx" | "parquet") {
        return Ok(json!({"fallback": true}));
    }
    match kind.as_str() {
        "json" => profile_json(&bytes, max_rows, max_columns, sample_rows),
        "jsonl" => profile_jsonl(&bytes, max_rows, max_columns, sample_rows),
        "csv" | "tsv" => {
            let delim = v
                .get("delimiter")
                .and_then(Value::as_str)
                .and_then(|s| s.chars().next());
            let has_header = v.get("has_header").and_then(Value::as_bool);
            Ok(profile_csv(
                &bytes,
                &kind,
                delim,
                has_header,
                max_rows,
                max_columns,
                sample_rows,
            ))
        }
        other => Err(format!(
            "unsupported format {other:?}; use csv, tsv, json, jsonl, xlsx or parquet"
        )),
    }
}

fn detect(path: &str, hint: &str, head: &[u8]) -> String {
    let fmt = hint.trim_start_matches('.').to_ascii_lowercase();
    if !fmt.is_empty() && fmt != "auto" {
        return fmt;
    }
    let name = path.to_ascii_lowercase();
    for (ext, kind) in [
        (".xlsx", "xlsx"),
        (".xlsm", "xlsx"),
        (".parquet", "parquet"),
        (".jsonl", "jsonl"),
        (".ndjson", "jsonl"),
        (".json", "json"),
        (".tsv", "tsv"),
        (".csv", "csv"),
    ] {
        if name.ends_with(ext) {
            return kind.into();
        }
    }
    if head.starts_with(b"PK\x03\x04") {
        return "xlsx".into();
    }
    if head.starts_with(b"PAR1") {
        return "parquet".into();
    }
    let stripped = trim_bom(head);
    if stripped.first() == Some(&b'[') {
        return "json".into();
    }
    if stripped.first() == Some(&b'{') {
        let first = stripped.split(|b| *b == b'\n').next().unwrap_or_default();
        if first.ends_with(b"}") && stripped.contains(&b'\n') {
            return "jsonl".into();
        }
        return "json".into();
    }
    "csv".into()
}

fn trim_bom(bytes: &[u8]) -> &[u8] {
    bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(bytes)
        .trim_ascii_start()
}

fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8(bytes.to_vec())
        .unwrap_or_else(|_| bytes.iter().map(|b| char::from(*b)).collect())
}

fn profile_json(
    bytes: &[u8],
    max_rows: usize,
    max_columns: usize,
    sample_rows: usize,
) -> Result<Value, String> {
    let data: Value =
        serde_json::from_str(&decode(bytes)).map_err(|e| format!("not valid JSON: {e}"))?;
    let items = if let Some(list) = data.as_array() {
        list.clone()
    } else if let Some(obj) = data.as_object() {
        let lists: Vec<&Value> = obj.values().filter(|v| v.is_array()).collect();
        if lists.len() != 1 {
            return Err("JSON must be an array of records, or an object holding one".into());
        }
        lists[0].as_array().cloned().unwrap_or_default()
    } else {
        return Err("JSON must be an array of records".into());
    };
    Ok(profile_records(
        &Value::Array(items),
        "json",
        max_rows,
        max_columns,
        sample_rows,
    ))
}

fn profile_jsonl(
    bytes: &[u8],
    max_rows: usize,
    max_columns: usize,
    sample_rows: usize,
) -> Result<Value, String> {
    let mut items = Vec::new();
    for (i, line) in decode(bytes).lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(value) => items.push(value),
            Err(e) => return Err(format!("line {} is not valid JSON: {e}", i + 1)),
        }
    }
    Ok(profile_records(
        &Value::Array(items),
        "jsonl",
        max_rows,
        max_columns,
        sample_rows,
    ))
}

fn profile_csv(
    bytes: &[u8],
    kind: &str,
    delim: Option<char>,
    has_header: Option<bool>,
    max_rows: usize,
    max_columns: usize,
    sample_rows: usize,
) -> Value {
    let text = decode(bytes);
    if text.trim().is_empty() {
        return json!({"error": "the file is empty"});
    }
    let delim = delim.unwrap_or(if kind == "tsv" { '\t' } else { sniff(&text) });
    let mut rows = parse_csv(&text, delim);
    let Some(first) = rows.next() else {
        return json!({"error": "the file is empty"});
    };
    let header_flag = has_header.unwrap_or_else(|| {
        first
            .iter()
            .all(|c| matches!(classify_text(c).0.as_str(), "string" | "null"))
    });
    let (header, rest): (Vec<String>, Vec<Vec<Cell>>) = if header_flag {
        let header = first
            .iter()
            .take(max_columns)
            .enumerate()
            .map(|(i, c)| {
                let t = c.trim();
                if t.is_empty() {
                    format!("column_{}", i + 1)
                } else {
                    t.to_string()
                }
            })
            .collect();
        let rest = rows
            .map(|r| r.into_iter().take(max_columns).map(Cell::Text).collect())
            .collect();
        (header, rest)
    } else {
        let header = (0..first.len().min(max_columns))
            .map(|i| format!("column_{}", i + 1))
            .collect();
        let mut rest = vec![
            first
                .into_iter()
                .take(max_columns)
                .map(Cell::Text)
                .collect(),
        ];
        rest.extend(rows.map(|r| {
            r.into_iter()
                .take(max_columns)
                .map(Cell::Text)
                .collect::<Vec<_>>()
        }));
        (header, rest)
    };
    if header.is_empty() {
        return json!({"error": "no columns found"});
    }
    let details =
        json!({"encoding": "utf-8", "delimiter": delim.to_string(), "header_row": header_flag});
    profile_rows(
        &header,
        rest.into_iter(),
        kind,
        details,
        max_rows,
        sample_rows,
    )
}

fn sniff(sample: &str) -> char {
    let delims = [',', ';', '\t', '|'];
    let mut counts = [0usize; 4];
    for line in sample.lines().take(20) {
        for (i, d) in delims.iter().enumerate() {
            counts[i] += line.chars().filter(|c| c == d).count();
        }
    }
    delims[counts
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| *c)
        .map(|(i, _)| i)
        .unwrap_or(0)]
}

fn parse_csv(text: &str, delim: char) -> impl Iterator<Item = Vec<String>> + '_ {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quotes = false;
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quotes {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    cell.push('"');
                    i += 1;
                } else {
                    quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            quotes = true;
        } else if c == delim {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else if c != '\r' {
            cell.push(c);
        }
        i += 1;
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.into_iter()
}
