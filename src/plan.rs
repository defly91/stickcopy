//! Piano di copia: cosa va scritto sulla chiavetta, con che percorso relativo.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Tolleranza di confronto mtime: FAT/exFAT memorizzano i secondi con granularita' 2s.
pub const MTIME_TOLERANCE_SECS: u64 = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct PlanEntry {
    /// Percorso relativo alla radice della chiavetta, con separatore `\`.
    pub rel: String,
    pub src: PathBuf,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub entries: Vec<PlanEntry>,
    pub warnings: Vec<String>,
    /// Numero di file totali e byte totali (comodita' per la UI)
    pub total_bytes: u64,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn build(items: &[PathBuf]) -> Plan {
        let mut plan = Plan::default();
        let mut used: HashSet<String> = HashSet::new();

        for item in items {
            let meta = match fs::symlink_metadata(item) {
                Ok(m) => m,
                Err(e) => {
                    plan.warnings
                        .push(format!("{}: non leggibile ({e})", item.display()));
                    continue;
                }
            };
            if meta.file_type().is_symlink() {
                plan.warnings
                    .push(format!("{}: collegamento ignorato", item.display()));
                continue;
            }
            if meta.is_file() {
                let base = item
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "file".into());
                let base = uniquify(&mut used, &base);
                push_file(&mut plan, &base, item);
            } else if meta.is_dir() {
                let dir = item
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "cartella".into());
                let dir = uniquify(&mut used, &dir);
                walk(&mut plan, item, Path::new(&dir), 0);
            } else {
                plan.warnings
                    .push(format!("{}: tipo non gestito", item.display()));
            }
        }

        plan.total_bytes = plan.entries.iter().map(|e| e.size).sum();
        plan
    }
}

fn uniquify(used: &mut HashSet<String>, name: &str) -> String {
    let key = name.to_lowercase();
    if used.insert(key) {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    for n in 2..10_000 {
        let cand = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        if used.insert(cand.to_lowercase()) {
            return cand;
        }
    }
    name.to_string()
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

fn walk(plan: &mut Plan, dir: &Path, rel: &Path, depth: usize) {
    if depth > 48 {
        plan.warnings
            .push(format!("{}: profondita' eccessiva, troncata", dir.display()));
        return;
    }
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            plan.warnings.push(format!("{}: {e}", dir.display()));
            return;
        }
    };
    for ent in rd.flatten() {
        let path = ent.path();
        let name = ent.file_name();
        let name = name.to_string_lossy();
        let child_rel = rel.join(name.as_ref());
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                plan.warnings.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            plan.warnings.push(format!("{}: collegamento ignorato", path.display()));
        } else if meta.is_dir() {
            walk(plan, &path, &child_rel, depth + 1);
        } else if meta.is_file() {
            push_file(plan, &rel_str(&child_rel), &path);
        }
    }
}

fn push_file(plan: &mut Plan, rel: &str, src: &Path) {
    let meta = match fs::metadata(src) {
        Ok(m) => m,
        Err(e) => {
            plan.warnings.push(format!("{}: {e}", src.display()));
            return;
        }
    };
    plan.entries.push(PlanEntry {
        rel: rel.to_string(),
        src: src.to_path_buf(),
        size: meta.len(),
        mtime: mtime_secs(meta.modified().ok()),
    });
}

pub fn rel_str(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("\\")
}

pub fn mtime_secs(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// true se il file sul disco ha dimensione e data compatibili con quelli attesi.
pub fn matches_disk(entry: &PlanEntry, disk_size: u64, disk_mtime: u64) -> bool {
    disk_size == entry.size
        && disk_mtime.abs_diff(entry.mtime) <= MTIME_TOLERANCE_SECS
}
