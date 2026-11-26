use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Vec2};

use crate::engine::{Engine, EngineEvent};
use crate::persist::{Preset, Store};
use crate::plan::Plan;
use crate::theme::{self, *};
use crate::volumes::{self, Verify, VolumeInfo};
use crate::winutil;

const POLL_MS: u64 = 400;

#[derive(Clone, PartialEq)]
enum Phase {
    Idle,
    Queued,
    Copying,
    Done,
    Problem(String),
}

#[derive(Clone)]
struct Stick {
    info: VolumeInfo,
    phase: Phase,
    done: u64,
    file: String,
}

#[derive(Clone, Copy)]
enum Action {
    Queue(char),
    Cancel(char),
    Eject(char),
    Format(char),
    Reveal(char),
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Info,
    Ok,
    Warn,
    Err,
}

struct Toast {
    text: String,
    level: Level,
    at: Instant,
}

pub struct App {
    // sorgente
    items: Vec<PathBuf>,
    session_name: String,
    plan: Plan,
    plan_shared: Arc<RwLock<(u64, Plan)>>,
    plan_tx: Sender<(u64, Plan)>,
    plan_rx: Receiver<(u64, Plan)>,
    plan_gen: u64,
    plan_busy: bool,

    // chiavette
    vol_rx: Receiver<Vec<VolumeInfo>>,
    sticks: Vec<Stick>,

    // motore
    engine: Engine,
    queue: VecDeque<char>,
    max_parallel: usize,

    // espulsione
    eject_tx: Sender<(char, Result<String, String>)>,
    eject_rx: Receiver<(char, Result<String, String>)>,
    ejecting: HashSet<char>,

    // formattazione
    format_tx: Sender<(char, Result<(), String>)>,
    format_rx: Receiver<(char, Result<(), String>)>,
    format_confirm: Option<char>,
    format_fs: String,
    scan_paused: Arc<std::sync::atomic::AtomicBool>,

    // preferenze e stato UI
    store: Store,
    store_dirty: bool,
    last_save: Instant,
    auto_mode: bool,
    auto_pause: bool,
    toasts: Vec<Toast>,
    admin: bool,
    show_help: bool,
    frames: u32,
    dnd_hover: bool,
    #[cfg(feature = "demo")]
    demo: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);

        let store = Store::load();
        let items = store.last_items.clone();
        let plan_shared = Arc::new(RwLock::new((0u64, Plan::default())));
        let (plan_tx, plan_rx) = channel();
        let (eject_tx, eject_rx) = channel();
        let (format_tx, format_rx) = channel();
        let scan_paused = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let mut app = Self {
            items,
            session_name: store.session_name.clone(),
            plan: Plan::default(),
            plan_shared: plan_shared.clone(),
            plan_tx,
            plan_rx,
            plan_gen: 0,
            plan_busy: false,
            vol_rx: spawn_watcher(plan_shared, scan_paused.clone()),
            sticks: Vec::new(),
            engine: Engine::new(),
            queue: VecDeque::new(),
            max_parallel: store.max_parallel.clamp(1, 8),
            eject_tx,
            eject_rx,
            ejecting: HashSet::new(),
            format_tx,
            format_rx,
            format_confirm: None,
            format_fs: "exFAT".into(),
            scan_paused: scan_paused.clone(),
            auto_mode: store.auto_mode,
            auto_pause: false,
            store,
            store_dirty: false,
            last_save: Instant::now(),
            toasts: Vec::new(),
            admin: winutil::is_elevated(),
            show_help: false,
            frames: 0,
            dnd_hover: false,
            #[cfg(feature = "demo")]
            demo: false,
        };
        app.engine.max_parallel = app.max_parallel;
        app.rebuild_plan();
        #[cfg(feature = "demo")]
        {
            app.demo = std::env::var("STICKCOPY_DEMO").is_ok();
            if app.demo {
                app.demo_seed();
            }
        }
        app
    }

    /// True solo con `--features demo` e `STICKCOPY_DEMO` impostata.
    fn demo_on(&self) -> bool {
        #[cfg(feature = "demo")]
        {
            self.demo
        }
        #[cfg(not(feature = "demo"))]
        {
            false
        }
    }

    /// Chiavette e sorgente finte, per gli screenshot della documentazione.
    #[cfg(feature = "demo")]
    fn demo_seed(&mut self) {
        use crate::plan::PlanEntry;

        let mk = |drive: char, label: &str, serial: u32, verify: Verify, n: usize| Stick {
            info: VolumeInfo {
                drive,
                label: label.into(),
                fs: "exFAT".into(),
                serial,
                total: 32 * 1024 * 1024 * 1024,
                free: 31 * 1024 * 1024 * 1024,
                verify,
                files: (0..n)
                    .map(|i| volumes::StickFile {
                        name: format!("vecchio_{i}.pdf"),
                        size: 1000,
                        is_dir: false,
                    })
                    .collect(),
                file_count: n,
                used_bytes: (n as u64) * 1000,
            },
            phase: Phase::Idle,
            done: 0,
            file: String::new(),
        };

        let mut v = vec![
            mk('E', "FORNITORE-01", 11, Verify::SameAsPlan, 6),
            mk('F', "FORNITORE-02", 12, Verify::SameAsPlan, 6),
            mk('G', "FORNITORE-03", 13, Verify::SameAsPlan, 6),
            mk('H', "FORNITORE-04", 14, Verify::Empty, 0),
            mk('I', "FORNITORE-05", 15, Verify::Empty, 0),
            mk('J', "PENNA-MIA", 16, Verify::Other, 4),
            mk('K', "FORNITORE-07", 17, Verify::Empty, 0),
        ];
        for s in v.iter_mut().take(3) {
            s.phase = Phase::Done;
            s.done = 300 * 1024 * 1024;
        }
        v[3].phase = Phase::Copying;
        v[3].done = 192 * 1024 * 1024;
        v[3].file = "Manuale_martinetto.pdf".into();
        v[5].phase = Phase::Idle;

        self.sticks = v;
        self.plan_gen += 1; // il piano calcolato in background non deve sovrascrivere
        self.plan_busy = false;
        self.plan = Plan {
            entries: [
                ("Manuale_uso.pdf", 61),
                ("Manuale_manutenzione.pdf", 74),
                ("Garanzia_2026.pdf", 12),
                ("Schede_tecniche/fresatrice.pdf", 88),
                ("Schede_tecniche/tornio.pdf", 65),
            ]
            .iter()
            .map(|(rel, mb)| PlanEntry {
                rel: rel.to_string(),
                src: PathBuf::from(format!("C:/Documenti/Manuali/{rel}")),
                size: mb * 1024 * 1024,
                mtime: 1_700_000_000,
            })
            .collect(),
            warnings: vec![],
            total_bytes: 300 * 1024 * 1024,
        };
        if let Ok(mut g) = self.plan_shared.write() {
            *g = (self.plan_gen, self.plan.clone());
        }
        self.session_name = "manuali tornio".into();
        self.store.presets = vec![
            Preset {
                name: "manuali tornio".into(),
                items: vec![],
            },
            Preset {
                name: "garanzie 2026".into(),
                items: vec![],
            },
        ];

        // sorgente vera su disco: cosi' la UI distingue file e cartelle
        let base = std::env::temp_dir().join("stickcopy-demo");
        for rel in [
            "Manuale_uso.pdf",
            "Manuale_manutenzione.pdf",
            "Garanzia_2026.pdf",
            "Schede_tecniche/fresatrice.pdf",
            "Schede_tecniche/tornio.pdf",
        ] {
            let p = base.join(rel);
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&p, b"demo");
        }
        self.items = vec![
            base.join("Manuale_uso.pdf"),
            base.join("Manuale_manutenzione.pdf"),
            base.join("Schede_tecniche"),
        ];
        self.auto_mode = true;
        self.admin = true;
        self.max_parallel = 7;
        self.engine.max_parallel = 7;
        if std::env::var("STICKCOPY_DEMO").as_deref() == Ok("help") {
            self.show_help = true;
        } else {
            self.toast(Level::Ok, "G: completata ed espulsa".into());
            self.toast(Level::Info, "Auto-mode attivo: inserisci le chiavette".into());
        }
    }

    // ------------------------------------------------------------- logica

    fn rebuild_plan(&mut self) {
        self.plan_gen += 1;
        let generation = self.plan_gen;
        let tx = self.plan_tx.clone();
        let items = self.items.clone();
        self.plan_busy = true;
        std::thread::spawn(move || {
            let plan = Plan::build(&items);
            let _ = tx.send((generation, plan));
        });
    }

    fn add_items(&mut self, paths: Vec<PathBuf>) {
        let mut changed = false;
        for p in paths {
            if self.items.iter().any(|x| x == &p) {
                continue;
            }
            // se ho gia' selezionato un genitore, il figlio e' superfluo
            if self.items.iter().any(|x| p.starts_with(x)) {
                continue;
            }
            self.items.retain(|x| !x.starts_with(&p));
            self.items.push(p);
            changed = true;
        }
        if changed {
            self.rebuild_plan();
            self.store_dirty = true;
        }
    }

    fn remove_item(&mut self, idx: usize) {
        if idx < self.items.len() {
            self.items.remove(idx);
            self.rebuild_plan();
            self.store_dirty = true;
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        // 1. volumi (in demo la lista e' finta e congelata)
        let demo = self.demo_on();
        while let Ok(vols) = self.vol_rx.try_recv() {
            if !demo {
                self.merge_volumes(vols);
            }
        }

        // 2. piano pronto
        while let Ok((generation, plan)) = self.plan_rx.try_recv() {
            if generation == self.plan_gen {
                let plan_changed = self.plan.total_bytes != plan.total_bytes
                    || self.plan.entries.len() != plan.entries.len();
                self.plan = plan;
                self.plan_busy = false;
                if plan_changed {
                    for s in &mut self.sticks {
                        if matches!(s.phase, Phase::Done) {
                            s.phase = Phase::Idle;
                            s.done = 0;
                        }
                    }
                }
                if let Ok(mut g) = self.plan_shared.write() {
                    *g = (generation, self.plan.clone());
                }
            }
        }
        if self.plan_busy {
            ctx.request_repaint();
        }

        // 3. eventi di copia
        for ev in self.engine.poll() {
            match ev {
                EngineEvent::Progress { drive, done, file } => {
                    if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == drive) {
                        s.done = done;
                        s.file = file;
                        s.phase = Phase::Copying;
                    }
                }
                EngineEvent::Finished { drive, ok, message } => {
                    let auto = self.auto_mode;
                    if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == drive) {
                        if ok {
                            s.phase = Phase::Done;
                            s.done = self.plan.total_bytes;
                            self.queue.retain(|d| *d != drive);
                            let label = if s.info.label.is_empty() {
                                format!("{}:", drive)
                            } else {
                                s.info.label.clone()
                            };
                            if auto {
                                self.toast(Level::Ok, format!("{label} completata, espulsione…"));
                            } else {
                                self.toast(Level::Ok, format!("{label} completata"));
                            }
                        } else {
                            s.phase = Phase::Problem(message.clone());
                            let label = format!("{}:", drive);
                            self.toast(Level::Err, format!("{label} {message}"));
                        }
                    }
                    if ok && auto {
                        self.spawn_eject(drive);
                    }
                }
            }
        }

        // 4. esiti espulsione
        while let Ok((drive, res)) = self.eject_rx.try_recv() {
            self.ejecting.remove(&drive);
            match res {
                Ok(_) => {
                    if let Some(pos) = self.sticks.iter().position(|s| s.info.drive == drive) {
                        let label = self.sticks[pos].info.label.clone();
                        self.sticks.remove(pos);
                        let name = if label.is_empty() {
                            format!("{drive}:")
                        } else {
                            format!("{label} ({drive}:)")
                        };
                        self.toast(Level::Ok, format!("{name} espulsa, puoi staccarla"));
                    }
                }
                Err(e) => {
                    if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == drive) {
                        s.phase = Phase::Problem(format!("espulsione: {e}"));
                        let label = format!("{}:", drive);
                        self.toast(Level::Err, format!("{label} {e}"));
                    }
                }
            }
        }

        // 5. esiti formattazione
        while let Ok((drive, res)) = self.format_rx.try_recv() {
            match res {
                Ok(()) => self.toast(Level::Ok, format!("{drive}: formattata")),
                Err(e) => self.toast(Level::Err, format!("{drive}: {e}")),
            }
        }

        // 6. auto-mode: accoda ogni chiavetta vuota appena appare
        if self.auto_mode && !self.auto_pause && !self.plan.is_empty() && !demo {
            let ready: Vec<char> = self
                .sticks
                .iter()
                .filter(|s| {
                    s.phase == Phase::Idle
                        && s.info.verify == Verify::Empty
                        && stick_block(&s.info, &self.plan).is_none()
                        && !self.queue.contains(&s.info.drive)
                })
                .map(|s| s.info.drive)
                .collect();
            for d in ready {
                self.queue.push_back(d);
                if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == d) {
                    s.phase = Phase::Queued;
                }
            }
        }

        // se la sorgente e' stata svuotata, non parte piu' nulla
        if self.plan.is_empty() {
            self.queue.clear();
            for s in &mut self.sticks {
                if s.phase == Phase::Queued {
                    s.phase = Phase::Idle;
                }
            }
        }

        // 7. avvio dei lavori in coda
        while self.engine.running_count() < self.max_parallel && !demo {
            let Some(drive) = self.queue.pop_front() else { break };
            let ok = self.sticks.iter().any(|s| s.info.drive == drive);
            if !ok || self.engine.is_running(drive) {
                continue;
            }
            match self.engine.start(drive, Arc::new(self.plan.clone())) {
                Ok(()) => {}
                Err(e) => {
                    if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == drive) {
                        s.phase = Phase::Problem(e.clone());
                    }
                    self.toast(Level::Err, format!("{drive}: {e}"));
                }
            }
        }

        // 8. salvataggio preferenze (debounce)
        if self.store_dirty && self.last_save.elapsed() > Duration::from_millis(800) {
            self.save_store();
        }

        self.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(7));

        if !self.sticks.is_empty() || self.engine.running_count() > 0 {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    fn merge_volumes(&mut self, vols: Vec<VolumeInfo>) {
        let mut next: Vec<Stick> = Vec::new();
        for v in vols {
            let existing = self
                .sticks
                .iter_mut()
                .find(|s| s.info.key() == v.key())
                .map(|old| {
                    let mut keep = old.clone();
                    keep.info.free = v.free;
                    keep.info.total = v.total;
                    keep.info.label = v.label.clone();
                    keep.info.fs = v.fs.clone();
                    // se non ho ancora confermato lo stato, aggiorna la verifica
                    if keep.phase == Phase::Idle {
                        keep.info.verify = v.verify;
                        keep.info.files = v.files.clone();
                        keep.info.file_count = v.file_count;
                        keep.info.used_bytes = v.used_bytes;
                    }
                    keep
                });
            match existing {
                Some(s) => next.push(s),
                None => next.push(Stick {
                    info: v,
                    phase: Phase::Idle,
                    done: 0,
                    file: String::new(),
                }),
            }
        }
        // tieni le chiavette in espulsione finche' il thread non risponde
        for s in &self.sticks {
            if self.ejecting.contains(&s.info.drive)
                && !next.iter().any(|n| n.info.drive == s.info.drive)
            {
                next.push(s.clone());
            }
        }
        next.sort_by_key(|s| s.info.drive);
        self.sticks = next;
    }

    fn spawn_eject(&mut self, drive: char) {
        if self.ejecting.contains(&drive) {
            return;
        }
        self.ejecting.insert(drive);
        let tx = self.eject_tx.clone();
        std::thread::spawn(move || {
            let res = crate::eject::eject(drive);
            let _ = tx.send((drive, res));
        });
    }

    fn spawn_format(&mut self, drive: char) {
        let info = self.sticks.iter().find(|s| s.info.drive == drive).cloned();
        let fs = self.format_fs.clone();
        let toast_fs = fs.clone();
        let label = info.as_ref().map(|s| s.info.label.clone()).unwrap_or_default();
        let tx = self.format_tx.clone();
        let paused = self.scan_paused.clone();
        // mentre format.com lavora nessuno deve tenere aperta la radice del volume
        paused.store(true, std::sync::atomic::Ordering::SeqCst);
        std::thread::spawn(move || {
            let res = crate::format::format_volume(drive, &fs, &label);
            paused.store(false, std::sync::atomic::Ordering::SeqCst);
            let _ = tx.send((drive, res));
        });
        self.toast(Level::Warn, format!("{drive}: formattazione in {toast_fs} avviata"));
    }

    fn toast(&mut self, level: Level, text: String) {
        self.toasts.push(Toast {
            text,
            level,
            at: Instant::now(),
        });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    fn save_store(&mut self) {
        self.store.last_items = self.items.clone();
        self.store.session_name = self.session_name.clone();
        self.store.max_parallel = self.max_parallel;
        self.store.auto_mode = self.auto_mode;
        let _ = self.store.save();
        self.store_dirty = false;
        self.last_save = Instant::now();
    }

    fn save_preset(&mut self) {
        let name = self.session_name.trim().to_string();
        if name.is_empty() || self.items.is_empty() {
            self.toast(Level::Warn, "Serve un nome e almeno un file".into());
            return;
        }
        let preset = Preset {
            name: name.clone(),
            items: self.items.clone(),
        };
        if let Some(p) = self.store.presets.iter_mut().find(|p| p.name == name) {
            *p = preset;
        } else {
            self.store.presets.push(preset);
        }
        self.store.presets.sort_by(|a, b| a.name.cmp(&b.name));
        self.save_store();
        self.toast(Level::Ok, format!("Preset «{name}» salvato"));
    }

    fn load_preset(&mut self, name: &str) {
        if let Some(p) = self.store.presets.iter().find(|p| p.name == name).cloned() {
            self.items = p.items;
            self.session_name = p.name;
            self.rebuild_plan();
            self.store_dirty = true;
        }
    }

    fn apply_actions(&mut self, actions: Vec<Action>) {
        for a in actions {
            match a {
                Action::Queue(d) => {
                    if !self.queue.contains(&d) && !self.engine.is_running(d) {
                        let block = self
                            .sticks
                            .iter()
                            .find(|s| s.info.drive == d)
                            .and_then(|s| stick_block(&s.info, &self.plan));
                        match block {
                            Some(reason) => {
                                if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == d)
                                {
                                    s.phase = Phase::Problem(reason.clone());
                                }
                                self.toast(Level::Warn, format!("{d}: {reason}"));
                            }
                            None => {
                                self.queue.push_back(d);
                                if let Some(s) = self.sticks.iter_mut().find(|s| s.info.drive == d)
                                {
                                    s.phase = Phase::Queued;
                                }
                            }
                        }
                    }
                }
                Action::Cancel(d) => {
                    self.queue.retain(|q| *q != d);
                    self.engine.cancel(d);
                }
                Action::Eject(d) => self.spawn_eject(d),
                Action::Format(d) => {
                    let current = self
                        .sticks
                        .iter()
                        .find(|s| s.info.drive == d)
                        .map(|s| s.info.fs.clone())
                        .unwrap_or_default();
                    self.format_fs = match current.to_ascii_uppercase().as_str() {
                        "FAT32" => "FAT32".into(),
                        "NTFS" => "NTFS".into(),
                        "EXFAT" => "exFAT".into(),
                        "FAT" => "FAT".into(),
                        _ => "exFAT".into(),
                    };
                    self.format_confirm = Some(d);
                }
                Action::Reveal(d) => winutil::reveal_in_explorer(&format!("{d}:\\")),
            }
        }
    }

    /// File e cartelle trascinati nella finestra finiscono nella sorgente.
    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        self.dnd_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());

        if dropped.is_empty() {
            return;
        }
        let before = self.items.len();
        self.add_items(dropped);
        let added = self.items.len() - before;
        if added > 0 {
            self.toast(
                Level::Ok,
                if added == 1 {
                    "1 elemento aggiunto".to_string()
                } else {
                    format!("{added} elementi aggiunti")
                },
            );
        } else {
            self.toast(Level::Warn, "Gli elementi trascinati erano già in elenco".into());
        }
    }

    /// Cornice che compare mentre si trascina qualcosa sulla finestra.
    fn dnd_overlay(&self, ctx: &egui::Context) {
        if !self.dnd_hover {
            return;
        }
        let rect = ctx.content_rect().shrink(10.0);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("dnd-layer"),
        ));
        painter.rect_filled(rect, egui::CornerRadius::same(14), ACCENT.gamma_multiply(0.08));
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(14),
            egui::Stroke::new(2.0, ACCENT),
            egui::StrokeKind::Inside,
        );
        let galley = painter.layout_no_wrap(
            "Rilascia per aggiungere alla sorgente".to_string(),
            egui::FontId::proportional(16.0),
            ACCENT,
        );
        let pos = rect.center() - galley.size() / 2.0;
        painter.galley(pos, galley, ACCENT);
    }

    /// Con `STICKCOPY_SHOT=<file.png>` salva uno screenshot dopo qualche frame e
    /// chiude: serve a verificare la grafica senza toccare il desktop.
    fn debug_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = std::env::var_os("STICKCOPY_SHOT") else {
            return;
        };
        let path = PathBuf::from(path);
        self.frames += 1;
        if self.frames == 30 {
            ctx.request_screenshot(move |image| {
                let [w, h] = image.size;
                let mut buf = Vec::with_capacity(w * h * 4);
                for p in &image.pixels {
                    buf.extend_from_slice(&[p.r(), p.g(), p.b(), p.a()]);
                }
                if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                    let _ = img.save(&path);
                }
                std::process::exit(0);
            });
        }
    }

    // --------------------------------------------------------------- UI

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .exact_size(62.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new("StickCopy")
                            .size(20.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("clona i file su tutte le chiavette")
                            .size(12.0)
                            .color(DIM),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let plan_ready = !self.plan.is_empty();
                        let (fill, label) = if self.auto_mode {
                            (ACCENT, "AUTO-MODE  ON")
                        } else {
                            (CARD_SOFT, "AUTO-MODE  OFF")
                        };
                        let ink = if self.auto_mode { INK } else { DIM };
                        let resp = theme::solid_button(ui, Vec2::new(170.0, 34.0), label, fill, ink);
                        let resp = if plan_ready {
                            resp.on_hover_text(
                                "Ogni chiavetta vuota che inserisci viene copiata e poi espulsa da sola",
                            )
                        } else {
                            resp.on_hover_text("Scegli prima i file da copiare")
                        };
                        if resp.clicked() && plan_ready {
                            self.auto_mode = !self.auto_mode;
                            self.auto_pause = false;
                            self.store_dirty = true;
                            let msg = if self.auto_mode {
                                "Auto-mode attivo: inserisci le chiavette"
                            } else {
                                "Auto-mode spento"
                            };
                            let lvl = if self.auto_mode { Level::Ok } else { Level::Info };
                            self.toast(lvl, msg.into());
                        }

                        if self.auto_mode {
                            let lbl = if self.auto_pause { "Riprendi" } else { "Pausa" };
                            if ui.button(lbl).clicked() {
                                self.auto_pause = !self.auto_pause;
                            }
                        }

                        ui.add_space(8.0);
                        if self.admin {
                            theme::pill(ui, "amministratore", INK, OK);
                        } else if ui
                            .button(RichText::new("Riavvia come admin").size(12.0))
                            .on_hover_text("Serve per formattare e per la cache di scrittura")
                            .clicked()
                        {
                            winutil::relaunch_elevated();
                        }

                        ui.add_space(8.0);
                        if ui.button("?").on_hover_text("Come si usa").clicked() {
                            self.show_help = !self.show_help;
                        }
                    });
                });
            });
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("bottom")
            .exact_size(66.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let done = self
                        .sticks
                        .iter()
                        .filter(|s| s.phase == Phase::Done)
                        .count();
                    let total = self.sticks.len();
                    ui.label(
                        RichText::new(format!("{done}/{total} chiavette"))
                            .size(15.0)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    let written: u64 = self
                        .sticks
                        .iter()
                        .map(|s| match s.phase {
                            Phase::Done => self.plan.total_bytes,
                            _ => s.done,
                        })
                        .sum();
                    ui.label(
                        RichText::new(format!(
                            "{} scritti · piano {} per chiavetta",
                            human(written),
                            human(self.plan.total_bytes)
                        ))
                        .size(12.0)
                        .color(DIM),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let done_drives: Vec<char> = self
                            .sticks
                            .iter()
                            .filter(|s| s.phase == Phase::Done)
                            .map(|s| s.info.drive)
                            .collect();
                        let enabled = !done_drives.is_empty();
                        let fill = if enabled { INFO } else { CARD_SOFT };
                        let ink = if enabled { INK } else { DIM };
                        if theme::solid_button(
                            ui,
                            Vec2::new(210.0, 38.0),
                            "ESPelli le completate",
                            fill,
                            ink,
                        )
                        .clicked()
                            && enabled
                        {
                            for d in done_drives {
                                self.spawn_eject(d);
                            }
                        }

                        ui.add_space(8.0);
                        let empty_drives: Vec<char> = self
                            .sticks
                            .iter()
                            .filter(|s| {
                                s.phase == Phase::Idle && s.info.verify == Verify::Empty
                            })
                            .map(|s| s.info.drive)
                            .collect();
                        let can = !self.plan.is_empty() && !empty_drives.is_empty();
                        let fill = if can { ACCENT } else { CARD_SOFT };
                        let ink = if can { INK } else { DIM };
                        if theme::solid_button(
                            ui,
                            Vec2::new(210.0, 38.0),
                            "Copia su tutte le vuote",
                            fill,
                            ink,
                        )
                        .clicked()
                            && can
                        {
                            let acts: Vec<Action> =
                                empty_drives.into_iter().map(Action::Queue).collect();
                            self.apply_actions(acts);
                        }
                    });
                });
            });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("src")
            .resizable(false)
            .exact_size(344.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                ui.label(RichText::new("SORGENTE").size(11.0).color(DIM));

                // preset
                let presets: Vec<String> =
                    self.store.presets.iter().map(|p| p.name.clone()).collect();
                if !presets.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for name in presets {
                            let selected = self.session_name == name;
                            let fill = if selected { ACCENT } else { CARD_SOFT };
                            let ink = if selected { INK } else { TEXT };
                            let r = ui.add(
                                egui::Button::new(RichText::new(&name).size(12.5).color(ink))
                                    .fill(fill)
                                    .corner_radius(egui::CornerRadius::same(12)),
                            );
                            if r.clicked() {
                                self.load_preset(&name);
                            }
                            r.context_menu(|ui| {
                                if ui.button("Carica").clicked() {
                                    self.load_preset(&name);
                                    ui.close();
                                }
                                if ui.button("Elimina preset").clicked() {
                                    self.store.presets.retain(|p| p.name != name);
                                    self.save_store();
                                    ui.close();
                                }
                            });
                        }
                    });
                    ui.add_space(4.0);
                }

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.session_name)
                            .hint_text("nome sessione (es. manuali tornio)")
                            .desired_width(220.0),
                    );
                    if ui
                        .button("Salva preset")
                        .on_hover_text("Memorizza questa selezione con il suo nome")
                        .clicked()
                    {
                        self.save_preset();
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([110.0, 30.0], egui::Button::new("+  File"))
                        .clicked()
                        && let Some(paths) = rfd::FileDialog::new()
                            .set_title("Scegli i file da copiare")
                            .pick_files()
                    {
                        self.add_items(paths);
                    }
                    if ui
                        .add_sized([120.0, 30.0], egui::Button::new("+  Cartella"))
                        .clicked()
                        && let Some(dirs) = rfd::FileDialog::new()
                            .set_title("Scegli le cartelle da copiare")
                            .pick_folders()
                    {
                        self.add_items(dirs);
                    }
                    if !self.items.is_empty() && ui.add_sized([70.0, 30.0], egui::Button::new("Svuota")).clicked() {
                        self.items.clear();
                        self.rebuild_plan();
                        self.store_dirty = true;
                    }
                });

                ui.label(
                    RichText::new("oppure trascina qui file e cartelle")
                        .size(11.0)
                        .color(DIM),
                );

                ui.add_space(4.0);
                ui.separator();

                let mut remove: Option<usize> = None;
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height() - 150.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.items.is_empty() {
                            ui.add_space(18.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Nessun file selezionato")
                                        .size(13.0)
                                        .color(DIM),
                                );
                                ui.label(
                                    RichText::new(
                                        "I file scelti finiscono nella radice della\nchiavetta, le cartelle mantengono la struttura.",
                                    )
                                    .size(11.5)
                                    .color(DIM),
                                );
                            });
                        }
                        for (i, item) in self.items.iter().enumerate() {
                            theme::card_frame(CARD, LINE).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let is_dir = item.is_dir();
                                    ui.label(
                                        RichText::new(if is_dir { "📁" } else { "📄" })
                                            .size(14.0),
                                    );
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(
                                                item.file_name()
                                                    .map(|s| s.to_string_lossy().to_string())
                                                    .unwrap_or_else(|| item.display().to_string()),
                                            )
                                            .size(13.0)
                                            .strong(),
                                        );
                                        if is_dir {
                                            // i percorsi lunghi non devono andare a capo
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(item.display().to_string())
                                                        .size(10.5)
                                                        .color(DIM),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    });
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button(RichText::new("✕").color(DIM))
                                                .clicked()
                                            {
                                                remove = Some(i);
                                            }
                                            if is_dir {
                                                theme::pill(ui, "cartella", TEXT, CARD_SOFT);
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                if let Some(i) = remove {
                    self.remove_item(i);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let n = self.plan.entries.len();
                    ui.label(
                        RichText::new(format!("{n} file · {}", human(self.plan.total_bytes)))
                            .size(13.0)
                            .strong()
                            .color(TEXT),
                    );
                    if self.plan_busy {
                        ui.spinner();
                    }
                });
                if !self.plan.warnings.is_empty() {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{} avvisi", self.plan.warnings.len()))
                            .size(12.0)
                            .color(WARN),
                    )
                    .show(ui, |ui| {
                        for w in &self.plan.warnings {
                            ui.label(RichText::new(format!("• {w}")).size(11.0).color(WARN));
                        }
                    });
                }
            });
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CHIAVETTE").size(11.0).color(DIM));
                    ui.label(
                        RichText::new(format!("· {} collegate", self.sticks.len()))
                            .size(11.0)
                            .color(DIM),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut mp = self.max_parallel as i32;
                        egui::ComboBox::from_id_salt("parallel")
                            .width(110.0)
                            .selected_text(format!("{mp} in parallelo"))
                            .show_ui(ui, |ui| {
                                for n in [1, 2, 3, 4, 5, 6, 7, 8] {
                                    if ui
                                        .selectable_value(&mut mp, n, format!("{n} in parallelo"))
                                        .clicked()
                                    {
                                        self.store_dirty = true;
                                    }
                                }
                            });
                        if mp as usize != self.max_parallel {
                            self.max_parallel = mp.clamp(1, 8) as usize;
                            self.engine.max_parallel = self.max_parallel;
                        }
                    });
                });
                ui.add_space(4.0);

                if self.sticks.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        let _ = theme::usb_glyph(ui, CARD_SOFT, LINE);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Collega una chiavetta")
                                .size(17.0)
                                .strong()
                                .color(DIM),
                        );
                        ui.label(
                            RichText::new("le chiavette sul dongle compaiono qui automaticamente")
                                .size(12.0)
                                .color(DIM),
                        );
                    });
                    return;
                }

                let cards: Vec<Stick> = self.sticks.clone();
                let plan = self.plan.clone();
                let mut actions = Vec::new();

                let avail = ui.available_width();
                const GAP: f32 = 10.0;
                let cols = (((avail + GAP) / (246.0 + GAP)).floor() as usize).clamp(1, 4);
                let card_w = ((avail - GAP * (cols as f32 - 1.0)) / cols as f32).floor();

                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for chunk in cards.chunks(cols) {
                        ui.horizontal_top(|ui| {
                            for stick in chunk {
                                draw_card(
                                    ui,
                                    card_w,
                                    stick,
                                    &plan,
                                    self.ejecting.contains(&stick.info.drive),
                                    &mut actions,
                                );
                            }
                        });
                        ui.add_space(10.0);
                    }
                });
                self.apply_actions(actions);
            });
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("stickcopy-toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -80.0))
            .interactable(false)
            .show(ctx, |ui| {
                for t in self.toasts.iter().rev() {
                    let (fg, bg) = match t.level {
                        Level::Ok => (INK, OK),
                        Level::Warn => (INK, WARN),
                        Level::Err => (INK, ERR),
                        Level::Info => (INK, INFO),
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.label(RichText::new(&t.text).size(12.5).color(fg).strong());
                        });
                    ui.add_space(4.0);
                }
            });
    }

    fn modals(&mut self, ctx: &egui::Context) {
        if let Some(drive) = self.format_confirm {
            let mut open = true;
            let mut do_it = false;
            egui::Window::new("Formattare la chiavetta?")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Tutti i dati su {drive}: andranno persi. L'operazione non e' annullabile."
                        ))
                        .color(WARN),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Nuovo formato:").size(13.0));
                        egui::ComboBox::from_id_salt("format-fs")
                            .width(120.0)
                            .selected_text(self.format_fs.clone())
                            .show_ui(ui, |ui| {
                                for fs in ["exFAT", "FAT32", "NTFS", "FAT"] {
                                    ui.selectable_value(&mut self.format_fs, fs.to_string(), fs);
                                }
                            });
                        if self.format_fs == "FAT32" {
                            ui.label(
                                RichText::new("max 4 GB per file").size(11.0).color(DIM),
                            );
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if theme::solid_button(
                            ui,
                            Vec2::new(140.0, 32.0),
                            "Formatta",
                            ERR,
                            INK,
                        )
                        .clicked()
                        {
                            do_it = true;
                        }
                        if ui.add_sized([120.0, 32.0], egui::Button::new("Annulla")).clicked() {
                            self.format_confirm = None;
                        }
                    });
                });
            if do_it {
                self.spawn_format(drive);
                self.format_confirm = None;
            } else if !open {
                self.format_confirm = None;
            }
        }

        if self.show_help {
            let mut open = self.show_help;
            egui::Window::new("Come si usa")
                .collapsible(false)
                .resizable(true)
                .default_width(460.0)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .open(&mut open)
                .show(ctx, |ui| {
                    for (t, d) in [
                        ("1. Scegli la sorgente", "«+ File» o «+ Cartella» (anche più cartelle). Le cartelle mantengono la loro struttura, i file finiscono nella radice della chiavetta."),
                        ("2. Salva un preset", "Dai un nome alla sessione e premi «Salva preset»: la prossima volta basta un click."),
                        ("3. Modalità manuale", "Inserisci le chiavette, premi «Copia su tutte le vuote», poi «ESPelli le completate»."),
                        ("4. Auto-mode", "Attiva AUTO-MODE: ogni chiavetta vuota inserita viene copiata ed espulsa da sola. Le chiavette con altri file non vengono toccate."),
                        ("5. Sicurezza", "Prima di espellere l'app forza i dati su disco. Se un file è aperto in Esplora risorse l'espulsione fallisce: la card resta rossa con il motivo."),
                    ] {
                        ui.add_space(6.0);
                        ui.label(RichText::new(t).strong().size(13.5).color(ACCENT));
                        ui.label(RichText::new(d).size(12.5).color(TEXT));
                    }
                });
            self.show_help = open;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.debug_screenshot(&ctx);
        self.handle_drops(&ctx);
        self.tick(&ctx);
        self.top_bar(ui);
        self.bottom_bar(ui);
        self.side_panel(ui);
        self.central(ui);
        self.dnd_overlay(&ctx);
        self.toasts(&ctx);
        self.modals(&ctx);
    }

    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.store_dirty && self.last_save.elapsed() > Duration::from_millis(800) {
            self.save_store();
        }
    }
}

// ------------------------------------------------------------------ helper UI

/// Motivi per cui non si puo' copiare su questa chiavetta (None = si puo').
fn stick_block(info: &VolumeInfo, plan: &Plan) -> Option<String> {
    if plan.is_empty() {
        return Some("nessun file selezionato".into());
    }
    if info.free < plan.total_bytes {
        return Some(format!(
            "spazio insufficiente: servono {}",
            human(plan.total_bytes)
        ));
    }
    if info.fs.eq_ignore_ascii_case("FAT32") && plan.entries.iter().any(|e| e.size > 4_294_967_295)
    {
        return Some("FAT32 non gestisce file oltre 4 GB".into());
    }
    None
}

fn human(bytes: u64) -> String {
    const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 || v >= 100.0 {
        format!("{v:.0} {}", U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

fn status_of(stick: &Stick) -> (String, Color32, Color32) {
    match &stick.phase {
        Phase::Copying => ("copia in corso".into(), INK, INFO),
        Phase::Queued => ("in coda".into(), TEXT, CARD_SOFT),
        Phase::Done => ("completata".into(), INK, OK),
        Phase::Problem(_) => ("problema".into(), INK, ERR),
        Phase::Idle => match stick.info.verify {
            Verify::Empty => ("vuota · pronta".into(), INK, ACCENT),
            Verify::SameAsPlan => ("già copiata".into(), INK, OK),
            Verify::Subset => ("copia parziale".into(), INK, WARN),
            Verify::Other => ("contiene altri file".into(), INK, WARN),
            Verify::Unknown => ("in lettura…".into(), DIM, CARD_SOFT),
        },
    }
}

fn status_color(stick: &Stick) -> Color32 {
    match &stick.phase {
        Phase::Done => OK,
        Phase::Copying => INFO,
        Phase::Problem(_) => ERR,
        Phase::Queued => DIM,
        Phase::Idle => match stick.info.verify {
            Verify::Empty => ACCENT,
            Verify::SameAsPlan => OK,
            Verify::Subset | Verify::Other => WARN,
            Verify::Unknown => DIM,
        },
    }
}

fn draw_card(
    ui: &mut egui::Ui,
    width: f32,
    stick: &Stick,
    plan: &Plan,
    ejecting: bool,
    actions: &mut Vec<Action>,
) {
    let (status, sfg, sbg) = status_of(stick);
    let drive = stick.info.drive;
    let accent = status_color(stick);
    const CARD_H: f32 = 182.0;

    ui.allocate_ui_with_layout(
        Vec2::new(width, CARD_H),
        Layout::top_down(Align::Min),
        |ui| {
            theme::card_frame(CARD, accent.gamma_multiply(0.45)).show(ui, |ui| {
                ui.set_width(width - 28.0);

                egui::Sides::new().height(46.0).shrink_left().show(
                    ui,
                    |ui| {
                        ui.horizontal(|ui| {
                            theme::usb_glyph(ui, accent, accent.gamma_multiply(0.8));
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                let label = if stick.info.label.is_empty() {
                                    "chiavetta".to_string()
                                } else {
                                    stick.info.label.clone()
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(label).size(15.0).strong().color(TEXT),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "{}: · {} · {} liberi",
                                            drive,
                                            stick.info.fs,
                                            human(stick.info.free)
                                        ))
                                        .size(11.0)
                                        .color(DIM),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    },
                    |ui| {
                        theme::pill(ui, &status, sfg, sbg);
                    },
                );

                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 46.0),
                    Layout::top_down(Align::Min),
                    |ui| match &stick.phase {
                        Phase::Copying => {
                            let frac = if plan.total_bytes > 0 {
                                stick.done as f32 / plan.total_bytes as f32
                            } else {
                                0.0
                            };
                            theme::bar(ui, frac, INFO, 8.0);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{} / {} · {}",
                                        human(stick.done),
                                        human(plan.total_bytes),
                                        stick.file
                                    ))
                                    .size(11.0)
                                    .color(TEXT),
                                )
                                .truncate(),
                            );
                        }
                        Phase::Done => {
                            theme::bar(ui, 1.0, OK, 8.0);
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} copiati su questo supporto",
                                    human(plan.total_bytes)
                                ))
                                .size(11.0)
                                .color(OK),
                            );
                        }
                        Phase::Problem(msg) => {
                            ui.add(
                                egui::Label::new(RichText::new(msg).size(11.0).color(ERR))
                                    .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if stick.info.file_count == 0 {
                                        "nessun file presente".to_string()
                                    } else {
                                        format!("{} voci sulla chiavetta", stick.info.file_count)
                                    })
                                    .size(11.0)
                                    .color(DIM),
                                )
                                .truncate(),
                            );
                        }
                        _ => {
                            let txt = if stick.info.file_count == 0 {
                                "nessun file presente".to_string()
                            } else if stick.info.files.is_empty() {
                                format!("{} voci non mostrate", stick.info.file_count)
                            } else {
                                let names: Vec<String> = stick
                                    .info
                                    .files
                                    .iter()
                                    .take(3)
                                    .map(|f| {
                                        if f.is_dir {
                                            format!("{}/", f.name)
                                        } else {
                                            f.name.clone()
                                        }
                                    })
                                    .collect();
                                format!(
                                    "{} {}: {}{}",
                                    stick.info.file_count,
                                    if stick.info.file_count == 1 { "voce" } else { "voci" },
                                    names.join(", "),
                                    if stick.info.file_count > 3 { " …" } else { "" }
                                )
                            };
                            ui.add(
                                egui::Label::new(RichText::new(txt).size(11.0).color(DIM))
                                    .truncate(),
                            );
                            if let Some(reason) = stick_block(&stick.info, plan)
                                && !plan.is_empty()
                            {
                                ui.label(RichText::new(reason).size(11.0).color(ERR));
                            }
                        }
                    },
                );

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let busy = matches!(stick.phase, Phase::Copying | Phase::Queued);
                    let can_copy = matches!(stick.phase, Phase::Idle | Phase::Problem(_))
                        && stick_block(&stick.info, plan).is_none()
                        && stick.info.verify != Verify::SameAsPlan;

                    if busy {
                        if theme::solid_button(
                            ui,
                            Vec2::new(112.0, 30.0),
                            "Annulla",
                            CARD_SOFT,
                            TEXT,
                        )
                        .clicked()
                        {
                            actions.push(Action::Cancel(drive));
                        }
                    } else {
                        let (fill, ink) = if can_copy { (ACCENT, INK) } else { (CARD_SOFT, DIM) };
                        if theme::solid_button(ui, Vec2::new(112.0, 30.0), "Copia qui", fill, ink)
                            .clicked()
                            && can_copy
                        {
                            actions.push(Action::Queue(drive));
                        }
                    }

                    let ej_label = if ejecting { "espulsione…" } else { "Espelli" };
                    if theme::ghost_button(ui, Vec2::new(90.0, 30.0), ej_label, TEXT).clicked()
                        && !ejecting
                    {
                        actions.push(Action::Eject(drive));
                    }

                    egui::Sides::new().show(
                        ui,
                        |ui| {
                            ui.menu_button(RichText::new("⋯").size(15.0).color(DIM), |ui| {
                                if ui.button("Apri in Esplora risorse").clicked() {
                                    actions.push(Action::Reveal(drive));
                                    ui.close();
                                }
                                if ui.button("Formatta…").clicked() {
                                    actions.push(Action::Format(drive));
                                    ui.close();
                                }
                            });
                        },
                        |_ui| {},
                    );
                });
            });
        },
    );
}

// ------------------------------------------------------------------ watcher

/// (file in radice, numero voci, byte usati, esito del confronto col piano)
type Scan = (Vec<volumes::StickFile>, usize, u64, Verify);

fn spawn_watcher(
    plan: Arc<RwLock<(u64, Plan)>>,
    paused: Arc<std::sync::atomic::AtomicBool>,
) -> Receiver<Vec<VolumeInfo>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut cache: std::collections::HashMap<(char, u32), Scan> =
            std::collections::HashMap::new();
        let mut cached_gen = u64::MAX;

        loop {
            if paused.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            let (generation, plan) = {
                let g = plan.read().unwrap();
                (g.0, g.1.clone())
            };
            if generation != cached_gen {
                cache.clear();
                cached_gen = generation;
            }

            let basics = volumes::list_removable();
            let mut out = Vec::new();
            for b in basics {
                let key = (b.drive, b.serial);
                let entry = cache.entry(key).or_insert_with(|| {
                    volumes::scan_volume(&format!("{}:\\", b.drive), &plan)
                });
                out.push(VolumeInfo {
                    drive: b.drive,
                    label: b.label,
                    fs: b.fs,
                    serial: b.serial,
                    total: b.total,
                    free: b.free,
                    verify: entry.3,
                    files: entry.0.clone(),
                    file_count: entry.1,
                    used_bytes: entry.2,
                });
            }
            let present: HashSet<(char, u32)> = out.iter().map(|v| v.key()).collect();
            cache.retain(|k, _| present.contains(k));

            if tx.send(out).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    });
    rx
}

