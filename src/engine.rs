//! Motore di copia: un thread per chiavetta, con progresso e annullamento.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use crate::plan::Plan;

#[derive(Clone, Debug)]
pub enum EngineEvent {
    Progress {
        drive: char,
        done: u64,
        file: String,
    },
    Finished {
        drive: char,
        ok: bool,
        message: String,
    },
}

pub struct Engine {
    tx: Sender<EngineEvent>,
    rx: Receiver<EngineEvent>,
    running: HashMap<char, Arc<AtomicBool>>,
    pub max_parallel: usize,
}

impl Engine {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            running: HashMap::new(),
            max_parallel: 4,
        }
    }

    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    pub fn is_running(&self, drive: char) -> bool {
        self.running.contains_key(&drive)
    }

    /// Svuota la coda di eventi prodotti dai thread di copia.
    pub fn poll(&mut self) -> Vec<EngineEvent> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            if let EngineEvent::Finished { drive, .. } = &e {
                self.running.remove(drive);
            }
            out.push(e);
        }
        out
    }

    pub fn start(&mut self, drive: char, plan: Arc<Plan>) -> Result<(), String> {
        if self.running.contains_key(&drive) {
            return Err("copia gia' in corso".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.insert(drive, cancel.clone());
        let tx = self.tx.clone();
        thread::spawn(move || worker(drive, plan, cancel, tx));
        Ok(())
    }

    pub fn cancel(&self, drive: char) {
        if let Some(c) = self.running.get(&drive) {
            c.store(true, Ordering::Relaxed);
        }
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn worker(drive: char, plan: Arc<Plan>, cancel: Arc<AtomicBool>, tx: Sender<EngineEvent>) {
    let root = format!("{drive}:\\");
    let total = plan.total_bytes;
    let mut done = 0u64;

    let result = copy_plan(&root, &plan, &cancel, &mut |rel, delta| {
        done += delta;
        let _ = tx.send(EngineEvent::Progress {
            drive,
            done,
            file: rel.to_string(),
        });
    });

    let (ok, message) = match result {
        Ok(()) if done == total => (true, String::new()),
        Ok(()) => (false, format!("scritti {done} byte su {total} attesi")),
        Err(e) => (false, e),
    };
    let _ = tx.send(EngineEvent::Finished { drive, ok, message });
}

/// Copia tutto il piano sotto `root`. `on_progress` riceve (file relativo, byte scritti).
pub fn copy_plan(
    root: &str,
    plan: &Plan,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str, u64),
) -> Result<(), String> {
    for entry in &plan.entries {
        if cancel.load(Ordering::Relaxed) {
            return Err("annullato".into());
        }
        let dst = std::path::Path::new(root).join(&entry.rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        copy_one(entry, &dst, cancel, &mut |delta| on_progress(&entry.rel, delta))
            .map_err(|e| format!("{}: {e}", entry.rel))?;
    }
    Ok(())
}

/// Variante sincrona usata dai test.
#[cfg(test)]
pub fn copy_plan_for_test(root: &str, plan: &Plan) -> Result<(), String> {
    copy_plan(root, plan, &AtomicBool::new(false), &mut |_, _| {})
}

fn copy_one(
    entry: &crate::plan::PlanEntry,
    dst: &std::path::Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64),
) -> std::io::Result<()> {
    let mut src = File::open(&entry.src)?;
    let mut out = File::create(dst)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = fs::remove_file(dst);
            return Err(std::io::Error::other("annullato"));
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        on_progress(n as u64);
    }
    out.flush()?;
    // Forza i dati sul supporto: l'espulsione subito dopo deve essere sicura.
    out.sync_all()?;
    let t = UNIX_EPOCH + Duration::from_secs(entry.mtime);
    let _ = out.set_modified(t);
    Ok(())
}
