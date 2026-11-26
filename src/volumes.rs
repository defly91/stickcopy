//! Enumerazione dei volumi rimovibili collegati (le "chiavette").

use std::fs;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::core::PCWSTR;

use crate::plan::{matches_disk, Plan};

const DRIVE_REMOVABLE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verify {
    /// Non c'e' ancora un piano di copia, non so cosa aspettarmi.
    Unknown,
    /// Chiavetta vergine.
    Empty,
    /// Contiene esattamente i file del piano (dimensione + data).
    SameAsPlan,
    /// Contiene solo *alcuni* dei file del piano.
    Subset,
    /// Contiene roba che col piano non c'entra.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickFile {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeInfo {
    pub drive: char,
    pub label: String,
    pub fs: String,
    /// Serial del volume: identifica la chiavetta finche' non viene riformattata.
    pub serial: u32,
    pub total: u64,
    pub free: u64,
    pub verify: Verify,
    pub files: Vec<StickFile>,
    pub file_count: usize,
    pub used_bytes: u64,
}

impl VolumeInfo {
    /// Chiave di identita' della chiavetta in questa sessione.
    pub fn key(&self) -> (char, u32) {
        (self.drive, self.serial)
    }
}

/// Info "economiche" del volume, lette a ogni giro di polling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeBasic {
    pub drive: char,
    pub label: String,
    pub fs: String,
    pub serial: u32,
    pub total: u64,
    pub free: u64,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_str(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Filesystem e serial del volume (identita' che cambia quando lo si formatta).
pub fn ident(drive: char) -> Option<(String, u32)> {
    let root = format!("{drive}:\\");
    let wroot = wide(&root);
    let pcw = PCWSTR(wroot.as_ptr());
    let mut label = [0u16; 128];
    let mut fsname = [0u16; 64];
    let mut serial: u32 = 0;
    let mut maxcomp: u32 = 0;
    let mut flags: u32 = 0;
    let ok = unsafe {
        GetVolumeInformationW(
            pcw,
            Some(&mut label),
            Some(&mut serial),
            Some(&mut maxcomp),
            Some(&mut flags),
            Some(&mut fsname),
        )
    };
    ok.ok()?;
    Some((wide_str(&fsname), serial))
}

/// La lettera e' ancora montata come volume rimovibile?
pub fn is_mounted(drive: char) -> bool {
    let i = match drive.to_ascii_uppercase() {
        c @ 'A'..='Z' => c as u32 - 'A' as u32,
        _ => return false,
    };
    let mask = unsafe { GetLogicalDrives() };
    if mask & (1 << i) == 0 {
        return false;
    }
    let root = format!("{drive}:\\");
    let wroot = wide(&root);
    (unsafe { GetDriveTypeW(PCWSTR(wroot.as_ptr())) }) == DRIVE_REMOVABLE
}

/// Elenco rapido dei volumi rimovibili presenti.
pub fn list_removable() -> Vec<VolumeBasic> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 3..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wroot = wide(&root);
        let pcw = PCWSTR(wroot.as_ptr());
        if unsafe { GetDriveTypeW(pcw) } != DRIVE_REMOVABLE {
            continue;
        }

        let mut label = [0u16; 128];
        let mut fsname = [0u16; 64];
        let mut serial: u32 = 0;
        let mut maxcomp: u32 = 0;
        let mut flags: u32 = 0;
        let ok = unsafe {
            GetVolumeInformationW(
                pcw,
                Some(&mut label),
                Some(&mut serial),
                Some(&mut maxcomp),
                Some(&mut flags),
                Some(&mut fsname),
            )
        };
        // Volumi senza filesystem (lettore di card vuoto) non ci interessano.
        if ok.is_err() {
            continue;
        }

        let mut free_to_caller: u64 = 0;
        let mut total: u64 = 0;
        let mut free_total: u64 = 0;
        let sizes_ok = unsafe {
            GetDiskFreeSpaceExW(
                pcw,
                Some(&mut free_to_caller),
                Some(&mut total),
                Some(&mut free_total),
            )
        };
        if sizes_ok.is_err() {
            continue;
        }

        out.push(VolumeBasic {
            drive: letter,
            label: wide_str(&label),
            fs: wide_str(&fsname),
            serial,
            total,
            free: free_total,
        });
    }
    out
}

/// Legge il contenuto della radice e lo confronta col piano di copia.
/// Costoso (fa stat sui file): va chiamato solo quando il volume appare.
pub fn scan_volume(root: &str, plan: &Plan) -> (Vec<StickFile>, usize, u64, Verify) {
    let rd = match fs::read_dir(root) {
        Ok(rd) => rd,
        Err(_) => return (Vec::new(), 0, 0, Verify::Unknown),
    };

    let mut files = Vec::new();
    let mut count = 0usize;
    let mut used = 0u64;
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        // cartelle che Windows crea da solo: non rendono "occupata" una chiavetta
        if name.eq_ignore_ascii_case("System Volume Information")
            || name.eq_ignore_ascii_case("$RECYCLE.BIN")
        {
            continue;
        }
        count += 1;
        let meta = match fs::symlink_metadata(ent.path()) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        let size = if is_dir { 0 } else { meta.len() };
        used += size;
        if files.len() < 24 {
            files.push(StickFile { name, size, is_dir });
        }
    }

    let verify = compare(root, plan, count, &files);
    (files, count, used, verify)
}

fn compare(root: &str, plan: &Plan, entry_count: usize, files: &[StickFile]) -> Verify {
    if plan.is_empty() {
        return if entry_count == 0 {
            Verify::Empty
        } else {
            Verify::Other
        };
    }
    if entry_count == 0 {
        return Verify::Empty;
    }

    // Quanti file del piano ci sono gia', con dimensione e data giuste?
    let mut present = 0usize;
    for e in &plan.entries {
        let path = Path::new(root).join(&e.rel);
        if let Ok(meta) = fs::metadata(&path) {
            let disk_mtime = crate::plan::mtime_secs(meta.modified().ok());
            if matches_disk(e, meta.len(), disk_mtime) {
                present += 1;
            }
        }
    }

    if present == plan.entries.len() {
        return Verify::SameAsPlan;
    }

    // La radice contiene solo nomi che fanno parte del piano?
    let plan_tops: Vec<String> = plan
        .entries
        .iter()
        .filter_map(|e| e.rel.split('\\').next().map(|s| s.to_lowercase()))
        .collect();
    let all_known = files
        .iter()
        .all(|f| plan_tops.iter().any(|t| *t == f.name.to_lowercase()));

    if all_known {
        Verify::Subset
    } else {
        Verify::Other
    }
}
