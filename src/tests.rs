//! Test della logica pura: costruzione del piano e copia su un finto volume.

use std::fs;
use std::path::{Path, PathBuf};

use crate::engine;
use crate::plan::Plan;

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "stickcopy-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, content: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

#[test]
fn piano_mantiene_struttura_e_radice() {
    let src = tmpdir("plan");
    write(&src.join("manuale.pdf"), b"aaa");
    write(&src.join("cartella/garanzia.pdf"), b"bbbb");
    write(&src.join("cartella/sotto/nota.txt"), b"cc");

    let plan = Plan::build(&[
        src.join("manuale.pdf"),
        src.join("cartella"),
    ]);

    let mut rels: Vec<String> = plan.entries.iter().map(|e| e.rel.clone()).collect();
    rels.sort();
    assert_eq!(
        rels,
        vec![
            "cartella\\garanzia.pdf".to_string(),
            "cartella\\sotto\\nota.txt".to_string(),
            "manuale.pdf".to_string(),
        ]
    );
    assert_eq!(plan.total_bytes, 3 + 4 + 2);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    fs::remove_dir_all(&src).unwrap();
}

#[test]
fn nomi_duplicati_vengono_resi_unici() {
    let src = tmpdir("dup");
    write(&src.join("a/report.pdf"), b"1");
    write(&src.join("b/report.pdf"), b"2");

    let plan = Plan::build(&[src.join("a/report.pdf"), src.join("b/report.pdf")]);
    let mut rels: Vec<String> = plan.entries.iter().map(|e| e.rel.clone()).collect();
    rels.sort();
    assert_eq!(rels, vec!["report (2).pdf".to_string(), "report.pdf".to_string()]);
    fs::remove_dir_all(&src).unwrap();
}

#[test]
fn copia_scrive_tutto_e_preserva_le_date() {
    let src = tmpdir("copy-src");
    write(&src.join("manuale.pdf"), &vec![7u8; 300 * 1024]);
    write(&src.join("cartella/sotto/nota.txt"), b"contenuto");

    let plan = Plan::build(&[src.join("manuale.pdf"), src.join("cartella")]);
    let stick = tmpdir("copy-dst");
    let root = format!("{}\\", stick.display());

    engine::copy_plan_for_test(&root, &plan).expect("copia");

    let a = stick.join("manuale.pdf");
    let b = stick.join("cartella/sotto/nota.txt");
    assert_eq!(fs::metadata(&a).unwrap().len(), 300 * 1024);
    assert_eq!(fs::read(&b).unwrap(), b"contenuto");

    // la data del file sorgente deve essere riportata (tolleranza FAT: 3s)
    let src_m = crate::plan::mtime_secs(fs::metadata(src.join("manuale.pdf")).unwrap().modified().ok());
    let dst_m = crate::plan::mtime_secs(fs::metadata(&a).unwrap().modified().ok());
    assert!(src_m.abs_diff(dst_m) <= 3, "{src_m} vs {dst_m}");

    fs::remove_dir_all(&src).unwrap();
    fs::remove_dir_all(&stick).unwrap();
}
