//! file_search and file_list. The caller has already resolved `base` inside
//! the allowed roots. Symlinks are not descended, and a link whose target
//! leaves `roots` is omitted.
use chrono::{DateTime, Utc};
use fancy_regex::RegexBuilder;
use serde_json::{Value, json};
use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    ".idea",
    ".cache",
    "dist",
    "build",
];

struct Node {
    path: PathBuf,
    is_dir: bool,
    is_link: bool,
}

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "file_search" => file_search(v),
        "file_list" => file_list(v),
        _ => Err("unknown native action".into()),
    }
}

fn file_search(v: &Value) -> Result<Value, String> {
    let pattern = v.get("pattern").and_then(Value::as_str).unwrap_or("");
    if pattern.is_empty() {
        return Ok(json!({"fallback": true}));
    }
    let regex_mode = v.get("regex").and_then(Value::as_bool).unwrap_or(true);
    let case_sensitive = v
        .get("case_sensitive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let source = if regex_mode {
        pattern.to_string()
    } else {
        escape_literal(pattern)
    };
    let patterned = if case_sensitive {
        source
    } else {
        format!("(?i){source}")
    };
    let regex = match RegexBuilder::new(&patterned).build() {
        Ok(regex) => regex,
        Err(_) => return Ok(json!({"fallback": true})),
    };
    let context = v.get("context").and_then(Value::as_u64).unwrap_or(0).min(5) as usize;
    let limit = v
        .get("max_results")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .clamp(1, 5000) as usize;
    let max_files = v.get("max_files").and_then(Value::as_u64).unwrap_or(20_000) as usize;
    let max_bytes = v
        .get("max_file_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(2_000_000);
    let include_hidden = v
        .get("include_hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let glob = v
        .get("glob")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let base = PathBuf::from(v.get("base").and_then(Value::as_str).unwrap_or(""));
    let base_display = v
        .get("base_display")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let roots = roots_of(v);
    let files = match v.get("files") {
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .filter_map(|i| i.as_str().map(PathBuf::from))
                .collect::<Vec<_>>(),
        ),
        _ => None,
    };

    let mut matches = Vec::new();
    let mut scanned = 0usize;
    let mut skipped = 0usize;
    let mut truncated = false;
    let mut files_matched = 0usize;

    let nodes: Vec<PathBuf> = if let Some(files) = files {
        files
    } else {
        walk(&base, &roots, include_hidden, true)
            .into_iter()
            .filter(|n| !n.is_dir && !n.is_link)
            .map(|n| n.path)
            .collect()
    };

    for path in nodes {
        if scanned >= max_files {
            truncated = true;
            break;
        }
        let rel = rel_to(&path, &base);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if glob.is_some_and(|glob| !fnmatch(&name, glob) && !fnmatch(&rel, glob)) {
            continue;
        }
        scanned += 1;
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        if meta.len() > max_bytes {
            skipped += 1;
            continue;
        }
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        if raw.iter().take(8192).any(|b| *b == 0) {
            skipped += 1;
            continue;
        }
        let text = String::from_utf8_lossy(&raw);
        let lines = split_lines(&text);
        let mut seen_hit = false;
        for (i, line) in lines.iter().enumerate() {
            let Ok(Some(found)) = regex.find(line) else {
                continue;
            };
            if matches.len() >= limit {
                truncated = true;
                break;
            }
            if !seen_hit {
                files_matched += 1;
                seen_hit = true;
            }
            let mut item = json!({
                "path": rel,
                "line": i + 1,
                "column": char_index(line, found.start()) + 1,
                "text": take_chars(line, 500),
            });
            if context > 0 {
                let before: Vec<String> = lines[i.saturating_sub(context)..i]
                    .iter()
                    .map(|ln| take_chars(ln, 500))
                    .collect();
                let after: Vec<String> = lines[i + 1..(i + 1 + context).min(lines.len())]
                    .iter()
                    .map(|ln| take_chars(ln, 500))
                    .collect();
                item["before"] = json!(before);
                item["after"] = json!(after);
            }
            matches.push(item);
        }
        if truncated {
            break;
        }
    }

    Ok(json!({
        "pattern": pattern,
        "path": base_display,
        "matches": matches,
        "count": matches.len(),
        "files_matched": files_matched,
        "files_scanned": scanned,
        "files_skipped": skipped,
        "truncated": truncated,
        "error": null,
    }))
}

fn file_list(v: &Value) -> Result<Value, String> {
    let base = PathBuf::from(v.get("base").and_then(Value::as_str).unwrap_or(""));
    let base_display = v
        .get("base_display")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pattern = v
        .get("pattern")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let recursive = v.get("recursive").and_then(Value::as_bool).unwrap_or(false);
    let include_hidden = v
        .get("include_hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let limit = v
        .get("max_entries")
        .and_then(Value::as_u64)
        .unwrap_or(500)
        .clamp(1, 10_000) as usize;
    let roots = roots_of(v);
    let nodes = walk(&base, &roots, include_hidden, recursive);

    let mut entries = Vec::new();
    let mut truncated = false;
    let mut total = 0usize;
    for node in nodes {
        let rel = rel_to(&node.path, &base);
        if !recursive && rel.contains('/') {
            continue;
        }
        let name = node
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if pattern.is_some_and(|pattern| !fnmatch(&name, pattern) && !fnmatch(&rel, pattern)) {
            continue;
        }
        total += 1;
        if entries.len() >= limit {
            truncated = true;
            if !recursive && total > limit * 4 {
                break;
            }
            continue;
        }
        let meta = if node.is_link {
            fs::symlink_metadata(&node.path)
        } else {
            fs::metadata(&node.path)
        };
        let Ok(meta) = meta else { continue };
        let modified = meta.modified().ok().map(iso_utc);
        let path = if node.is_dir && !node.is_link {
            format!("{rel}/")
        } else {
            rel
        };
        let kind = if node.is_link {
            "symlink"
        } else if node.is_dir {
            "dir"
        } else {
            "file"
        };
        entries.push(json!({
            "path": path,
            "type": kind,
            "size": if node.is_dir { Value::Null } else { json!(meta.len()) },
            "modified": modified,
        }));
        if !recursive && total > limit * 4 {
            break;
        }
    }
    Ok(json!({
        "path": base_display,
        "pattern": pattern,
        "recursive": recursive,
        "entries": entries,
        "count": entries.len(),
        "matched": total,
        "truncated": truncated,
        "error": null,
    }))
}

fn walk(base: &Path, roots: &[PathBuf], include_hidden: bool, skip_noise: bool) -> Vec<Node> {
    let mut stack = vec![base.to_path_buf()];
    let mut out = Vec::new();
    while let Some(current) = stack.pop() {
        let mut entries: Vec<DirEntry> = match fs::read_dir(&current) {
            Ok(rd) => rd.filter_map(Result::ok).collect(),
            Err(_) => continue,
        };
        entries.sort_by_key(|entry| entry.file_name());
        let mut dirs = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !include_hidden && name_str.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                let Ok(real) = fs::canonicalize(&path) else {
                    continue;
                };
                if !roots.is_empty() && !under_root(&real, roots) {
                    continue;
                }
                out.push(Node {
                    path,
                    is_dir: real.is_dir(),
                    is_link: true,
                });
                continue;
            }
            let is_dir = ft.is_dir();
            if is_dir && skip_noise && SKIP_DIRS.iter().any(|s| name_str == *s) {
                continue;
            }
            if is_dir {
                dirs.push(path.clone());
            }
            out.push(Node {
                path,
                is_dir,
                is_link: false,
            });
        }
        for dir in dirs.into_iter().rev() {
            stack.push(dir);
        }
    }
    out
}

fn roots_of(v: &Value) -> Vec<PathBuf> {
    v.get("roots")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(PathBuf::from))
                .collect()
        })
        .unwrap_or_default()
}

fn under_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

fn rel_to(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn fnmatch(text: &str, pattern: &str) -> bool {
    fn rec(text: &[u8], pattern: &[u8]) -> bool {
        let mut ti = 0;
        let mut pi = 0;
        while pi < pattern.len() {
            match pattern[pi] {
                b'*' => {
                    if pi + 1 == pattern.len() {
                        return true;
                    }
                    while ti <= text.len() {
                        if rec(&text[ti..], &pattern[pi + 1..]) {
                            return true;
                        }
                        if ti == text.len() {
                            break;
                        }
                        ti += 1;
                    }
                    return false;
                }
                b'?' => {
                    if ti >= text.len() {
                        return false;
                    }
                    ti += 1;
                    pi += 1;
                }
                b'[' => {
                    let Some((class_end, ok)) = class_match(&pattern[pi..], text.get(ti).copied())
                    else {
                        return false;
                    };
                    if !ok {
                        return false;
                    }
                    ti += 1;
                    pi += class_end;
                }
                other => {
                    if ti >= text.len() || text[ti] != other {
                        return false;
                    }
                    ti += 1;
                    pi += 1;
                }
            }
        }
        ti == text.len()
    }
    rec(text.as_bytes(), pattern.as_bytes())
}

fn escape_literal(pattern: &str) -> String {
    const SPECIAL: &[u8] = b"()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c";
    let mut out = String::new();
    for ch in pattern.chars() {
        if (ch as u32) < 128 && SPECIAL.contains(&(ch as u8)) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// `[abc]`, `[a-z]`, `[!abc]` as Python fnmatch. Returns (bytes consumed, matched).
fn class_match(pattern: &[u8], ch: Option<u8>) -> Option<(usize, bool)> {
    if pattern.first() != Some(&b'[') {
        return None;
    }
    let mut i = 1;
    let neg = matches!(pattern.get(i), Some(b'!') | Some(b'^'));
    if neg {
        i += 1;
    }
    let start = i;
    while i < pattern.len() && pattern[i] != b']' {
        i += 1;
    }
    if i >= pattern.len() || start == i {
        return None;
    }
    let body = &pattern[start..i];
    let Some(ch) = ch else {
        return Some((i + 1, false));
    };
    let mut hit = false;
    let mut j = 0;
    while j < body.len() {
        if j + 2 < body.len() && body[j + 1] == b'-' {
            hit |= ch >= body[j] && ch <= body[j + 2];
            j += 3;
        } else {
            hit |= ch == body[j];
            j += 1;
        }
    }
    Some((i + 1, if neg { !hit } else { hit }))
}

fn char_index(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            lines.push(&text[start..i]);
            if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn iso_utc(time: SystemTime) -> String {
    DateTime::<Utc>::from(time)
        .format("%Y-%m-%dT%H:%M:%S+00:00")
        .to_string()
}
