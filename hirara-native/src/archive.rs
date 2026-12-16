//! zip and tar listing and extraction. Entry names are checked before any
//! write, and every directory step uses O_NOFOLLOW so a symlink inside the
//! destination cannot carry a file outside it. Byte and file caps count what
//! was actually written.
use crate::text;
use flate2::read::GzDecoder;
use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, open, openat, unlinkat};
use rustix::io::Errno;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use tar::EntryType;

const CHUNK: usize = 1 << 16;

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "archive_list" => list(v),
        "archive_extract" => extract(v),
        _ => Err("unknown native action".into()),
    }
}

fn kind_of(path: &Path) -> Result<&'static str, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 6];
    let n = file.read(&mut magic).unwrap_or(0);
    if n >= 2 && magic.starts_with(b"PK") {
        return Ok("zip");
    }
    if is_tar(path) {
        return Ok("tar");
    }
    Err("not a zip or tar archive (tar may be .gz, .bz2 or .xz compressed)".into())
}

fn is_tar(path: &Path) -> bool {
    let Ok(mut archive) = open_tar(path) else {
        return false;
    };
    match archive.entries() {
        Ok(mut it) => matches!(it.next(), None | Some(Ok(_))),
        Err(_) => false,
    }
}

fn open_tar(path: &Path) -> Result<tar::Archive<Box<dyn Read>>, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 6];
    let n = file.read(&mut magic).unwrap_or(0);
    file.seek(SeekFrom::Start(0)).ok();
    let reader: Box<dyn Read> = if n >= 2 && magic.starts_with(&[0x1f, 0x8b]) {
        Box::new(GzDecoder::new(file))
    } else if n >= 3 && magic.starts_with(b"BZh") {
        Box::new(bzip2::read::BzDecoder::new(file))
    } else if n >= 6 && magic.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        Box::new(xz2::read::XzDecoder::new(file))
    } else {
        Box::new(file)
    };
    Ok(tar::Archive::new(reader))
}

fn unsafe_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("empty name");
    }
    if name.starts_with(['/', '\\']) || (name.len() > 1 && name.as_bytes()[1] == b':') {
        return Some("absolute path");
    }
    if name.replace('\\', "/").split('/').any(|part| part == "..") {
        return Some("path escapes the destination (..)");
    }
    None
}

struct Member {
    name: String,
    kind: String,
    size: u64,
    compressed: Option<u64>,
    modified: Option<String>,
    encrypted: bool,
    link: Option<String>,
}

fn members(path: &Path, kind: &str) -> Result<Vec<Member>, String> {
    if kind == "zip" {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for i in 0..zip.len() {
            let entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let mode = entry.unix_mode().unwrap_or(0);
            let typ = if entry.is_dir() {
                "dir"
            } else if mode & 0o170000 == 0o120000 {
                "symlink"
            } else {
                "file"
            };
            let modified = entry.last_modified().map(|t| {
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                    t.year(),
                    t.month(),
                    t.day(),
                    t.hour(),
                    t.minute(),
                    t.second()
                )
            });
            out.push(Member {
                name: entry.name().to_string(),
                kind: typ.into(),
                size: entry.size(),
                compressed: Some(entry.compressed_size()),
                modified,
                encrypted: entry.encrypted(),
                link: None,
            });
        }
        Ok(out)
    } else {
        let mut archive = open_tar(path)?;
        let entries = archive.entries().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let header = entry.header();
            let typ = match header.entry_type() {
                EntryType::Directory => "dir",
                EntryType::Regular | EntryType::Continuous => "file",
                EntryType::Symlink => "symlink",
                EntryType::Link => "hardlink",
                _ => "special",
            };
            let name = header
                .path()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let link = header
                .link_name()
                .ok()
                .flatten()
                .map(|p| p.to_string_lossy().into_owned());
            let modified = header.mtime().ok().and_then(|secs| {
                chrono::DateTime::<chrono::Utc>::from_timestamp(secs as i64, 0)
                    .map(|t| t.format("%Y-%m-%dT%H:%M:%S+00:00").to_string())
            });
            out.push(Member {
                name,
                kind: typ.into(),
                size: header.size().unwrap_or(0),
                compressed: None,
                modified,
                encrypted: false,
                link: if matches!(typ, "symlink" | "hardlink") {
                    link
                } else {
                    None
                },
            });
        }
        Ok(out)
    }
}

fn list(v: &Value) -> Result<Value, String> {
    let display = v.get("display_path").and_then(Value::as_str).unwrap_or("");
    let path = PathBuf::from(text(v, "path")?);
    let limit =
        (v.get("max_entries").and_then(Value::as_u64).unwrap_or(1000) as usize).clamp(1, 20_000);
    let kind = match kind_of(&path) {
        Ok(kind) => kind,
        Err(error) => return Ok(json!({"error": error})),
    };
    let found = match members(&path, kind) {
        Ok(found) => found,
        Err(error) => return Ok(json!({"error": error})),
    };
    let mut entries = Vec::new();
    let mut total = 0u64;
    let mut unsafe_entries = 0u64;
    for member in &found {
        total += member.size;
        let mut reason = unsafe_name(&member.name).map(str::to_string);
        if matches!(member.kind.as_str(), "symlink" | "hardlink" | "special") {
            reason = reason.or_else(|| Some(format!("{} (not extracted)", member.kind)));
        }
        if reason.is_some() {
            unsafe_entries += 1;
        }
        if entries.len() < limit {
            let mut item = json!({
                "name": member.name,
                "type": member.kind,
                "size": member.size,
                "compressed_size": member.compressed,
                "modified": member.modified,
                "encrypted": member.encrypted,
            });
            if let Some(link) = &member.link {
                item["link_target"] = json!(link);
            }
            if let Some(reason) = reason {
                item["unsafe"] = json!(reason);
            }
            entries.push(item);
        }
    }
    let compressed = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let ratio = if compressed == 0 {
        Value::Null
    } else {
        json!(((total as f64 / compressed as f64) * 10.0).round() / 10.0)
    };
    Ok(json!({
        "path": display,
        "format": kind,
        "entries": entries,
        "count": found.len(),
        "total_size": total,
        "archive_size": compressed,
        "ratio": ratio,
        "unsafe_entries": unsafe_entries,
        "truncated": found.len() > entries.len(),
        "error": null,
    }))
}

fn descend(out: &Path, parts: &[&str]) -> Result<OwnedFd, String> {
    let mut fd = open(
        out,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|_| "parent is a symlink or a file".to_string())?;
    for part in parts {
        if part.is_empty() || *part == "." || *part == ".." || part.contains(['/', '\\']) {
            return Err("invalid extraction directory".into());
        }
        match mkdirat(&fd, *part, Mode::from_raw_mode(0o755)) {
            Ok(()) => {}
            Err(Errno::EXIST) => {}
            Err(_) => return Err("parent is a symlink or a file".into()),
        }
        fd = openat(
            &fd,
            *part,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|_| "parent is a symlink or a file".to_string())?;
    }
    Ok(fd)
}

fn extract(v: &Value) -> Result<Value, String> {
    let display = v.get("display_path").and_then(Value::as_str).unwrap_or("");
    let src = PathBuf::from(text(v, "path")?);
    let out = PathBuf::from(text(v, "dest")?);
    let overwrite = v.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
    let max_bytes = v
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(1 << 30);
    let max_files = v.get("max_files").and_then(Value::as_u64).unwrap_or(10_000);
    let wanted: Option<Vec<String>> = v.get("members").and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(|i| i.as_str().map(str::to_string))
            .collect()
    });
    let kind = match kind_of(&src) {
        Ok(kind) => kind,
        Err(error) => return Ok(json!({"error": error})),
    };
    let mut extracted = Vec::new();
    let mut skipped = Vec::new();
    let mut written = 0u64;
    let mut files = 0u64;
    let result = if kind == "zip" {
        extract_zip(
            &src,
            &out,
            overwrite,
            max_bytes,
            max_files,
            wanted.as_deref(),
            &mut extracted,
            &mut skipped,
            &mut written,
            &mut files,
        )
    } else {
        extract_tar(
            &src,
            &out,
            overwrite,
            max_bytes,
            max_files,
            wanted.as_deref(),
            &mut extracted,
            &mut skipped,
            &mut written,
            &mut files,
        )
    };
    if let Err(error) = result {
        return Ok(json!({"error": error}));
    }
    if let Some(wanted) = &wanted {
        let found: std::collections::HashSet<&str> = extracted
            .iter()
            .filter_map(|e| e.get("name").and_then(Value::as_str))
            .chain(
                skipped
                    .iter()
                    .filter_map(|e| e.get("name").and_then(Value::as_str)),
            )
            .collect();
        let mut missing: Vec<&str> = wanted
            .iter()
            .map(String::as_str)
            .filter(|n| !found.contains(n))
            .collect();
        missing.sort_unstable();
        for name in missing {
            skipped.push(json!({"name": name, "reason": "not in archive"}));
        }
    }
    Ok(json!({
        "path": display,
        "dest": out.to_string_lossy(),
        "format": kind,
        "extracted": extracted.iter().take(2000).cloned().collect::<Vec<_>>(),
        "extracted_count": extracted.len(),
        "bytes_written": written,
        "skipped": skipped.iter().take(2000).cloned().collect::<Vec<_>>(),
        "skipped_count": skipped.len(),
        "error": null,
    }))
}

fn target_for(
    out: &Path,
    name: &str,
    overwrite: bool,
    skipped: &mut Vec<Value>,
) -> Option<(OwnedFd, String, PathBuf)> {
    if let Some(reason) = unsafe_name(name) {
        skipped.push(json!({"name": name, "reason": reason}));
        return None;
    }
    let normalized = name.replace('\\', "/");
    let rel: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if rel.is_empty() {
        skipped.push(json!({"name": name, "reason": "empty name"}));
        return None;
    }
    let parent = match descend(out, &rel[..rel.len() - 1]) {
        Ok(fd) => fd,
        Err(_) => {
            skipped.push(json!({"name": name, "reason": "parent is a symlink or a file"}));
            return None;
        }
    };
    let leaf = rel[rel.len() - 1].to_string();
    let final_path = out.join(rel.join("/"));
    match std::fs::symlink_metadata(&final_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            skipped.push(json!({"name": name, "reason": "destination is a symlink"}));
            return None;
        }
        Ok(_) if !overwrite => {
            skipped.push(json!({"name": name, "reason": "exists (set overwrite=true)"}));
            return None;
        }
        _ => {}
    }
    Some((parent, leaf, final_path))
}

#[allow(clippy::too_many_arguments)]
fn copy_entry(
    parent: &OwnedFd,
    leaf: &str,
    final_path: &Path,
    mut reader: impl Read,
    name: &str,
    overwrite: bool,
    max_bytes: u64,
    max_files: u64,
    written: &mut u64,
    files: &mut u64,
    extracted: &mut Vec<Value>,
) -> Result<(), String> {
    if *files >= max_files {
        return Err(format!(
            "more than CFS_MAX_EXTRACT_FILES ({max_files}) files"
        ));
    }
    let tmp = format!(
        ".hirara-{:016x}.part",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let result = (|| {
        let wfd = openat(
            parent,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|e| format!("write failed: {e}"))?;
        let mut file = File::from(wfd);
        let mut size = 0u64;
        let mut buf = [0u8; CHUNK];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("read failed: {e}"))?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if *written + size > max_bytes {
                return Err(format!(
                    "extracted data exceeds CFS_MAX_EXTRACT_BYTES ({max_bytes}); possible archive bomb, stopped"
                ));
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("write failed: {e}"))?;
        }
        drop(file);
        if overwrite {
            rustix::fs::renameat(parent, tmp.as_str(), parent, leaf)
                .map_err(|e| format!("write failed: {e}"))?;
        } else {
            rustix::fs::linkat(parent, tmp.as_str(), parent, leaf, AtFlags::empty())
                .map_err(|e| format!("write failed: {e}"))?;
        }
        Ok(size)
    })();
    let _ = unlinkat(parent, tmp.as_str(), AtFlags::empty());
    let size = result?;
    *written += size;
    *files += 1;
    extracted.push(json!({"name": name, "path": final_path.to_string_lossy(), "size": size}));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn extract_zip(
    src: &Path,
    out: &Path,
    overwrite: bool,
    max_bytes: u64,
    max_files: u64,
    wanted: Option<&[String]>,
    extracted: &mut Vec<Value>,
    skipped: &mut Vec<Value>,
    written: &mut u64,
    files: &mut u64,
) -> Result<(), String> {
    let file = File::open(src).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        if wanted.is_some_and(|w| !w.iter().any(|n| n == &name)) {
            continue;
        }
        let mode = entry.unix_mode().unwrap_or(0);
        if mode & 0o170000 == 0o120000 {
            skipped.push(json!({"name": name, "reason": "symlink (not extracted)"}));
            continue;
        }
        if entry.encrypted() {
            skipped.push(json!({"name": name, "reason": "encrypted"}));
            continue;
        }
        if entry.is_dir() {
            if unsafe_name(&name).is_none() {
                let normalized = name.replace('\\', "/");
                let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
                let _ = descend(out, &parts);
            }
            continue;
        }
        let Some((parent, leaf, final_path)) = target_for(out, &name, overwrite, skipped) else {
            continue;
        };
        copy_entry(
            &parent,
            &leaf,
            &final_path,
            &mut entry,
            &name,
            overwrite,
            max_bytes,
            max_files,
            written,
            files,
            extracted,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn extract_tar(
    src: &Path,
    out: &Path,
    overwrite: bool,
    max_bytes: u64,
    max_files: u64,
    wanted: Option<&[String]>,
    extracted: &mut Vec<Value>,
    skipped: &mut Vec<Value>,
    written: &mut u64,
    files: &mut u64,
) -> Result<(), String> {
    let mut archive = open_tar(src)?;
    let entries = archive.entries().map_err(|e| e.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let header = entry.header().clone();
        let name = header
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if wanted.is_some_and(|w| !w.iter().any(|n| n == &name)) {
            continue;
        }
        if header.entry_type().is_dir() {
            if unsafe_name(&name).is_none() {
                let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
                let _ = descend(out, &parts);
            }
            continue;
        }
        if !header.entry_type().is_file() {
            let kind_name = match header.entry_type() {
                EntryType::Symlink => "symlink",
                EntryType::Link => "hardlink",
                _ => "special file",
            };
            skipped.push(json!({"name": name, "reason": format!("{kind_name} (not extracted)")}));
            continue;
        }
        let Some((parent, leaf, final_path)) = target_for(out, &name, overwrite, skipped) else {
            continue;
        };
        copy_entry(
            &parent,
            &leaf,
            &final_path,
            &mut entry,
            &name,
            overwrite,
            max_bytes,
            max_files,
            written,
            files,
            extracted,
        )?;
    }
    Ok(())
}
