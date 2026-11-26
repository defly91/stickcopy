#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod eject;
mod engine;
mod format;
mod persist;
mod plan;
#[cfg(test)]
mod tests;
mod theme;
mod volumes;
mod winutil;

fn main() -> eframe::Result<()> {
    // diagnostica da riga di comando (build debug, che ha la console)
    let args: Vec<String> = std::env::args().collect();

    // scenario "sette chiavette insieme": le espelle in parallelo e stampa i tempi
    if let Some(cmd) = args.iter().position(|a| a == "--eject-all") {
        let drives: Vec<char> = args[cmd + 1..]
            .iter()
            .flat_map(|s| s.split(','))
            .filter_map(|s| s.trim().trim_end_matches(':').chars().next())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if drives.is_empty() {
            say(format_args!("uso: stickcopy --eject-all E,F,G,H,I,J,K"));
            return Ok(());
        }
        let t = std::time::Instant::now();
        let mut esiti = eject::eject_all(&drives);
        esiti.sort_by_key(|(d, _, _)| *d);
        for (d, res, ms) in esiti {
            match res {
                Ok(how) => say(format_args!("{d}: OK {ms} ms ({how})")),
                Err(e) => say(format_args!("{d}: ERRORE {ms} ms: {e}")),
            }
        }
        say(format_args!(
            "totale {} ms — dettaglio delle tappe in %APPDATA%\\StickCopy\\eject.log",
            t.elapsed().as_millis()
        ));
        return Ok(());
    }

    if let Some(cmd) = args
        .iter()
        .position(|a| {
            a == "--probe" || a == "--eject" || a == "--eject-cm" || a == "--format"
        })
    {
        let mode = args[cmd].clone();
        let drive = args
            .get(cmd + 1)
            .and_then(|s| s.trim_end_matches(':').chars().next())
            .unwrap_or('E')
            .to_ascii_uppercase();
        let res = match mode.as_str() {
            "--probe" => eject::probe(drive),
            "--eject-cm" => eject::eject_cm(drive).map(|()| "rimozione sicura".to_string()),
            "--format" => {
                let fs = args.get(cmd + 2).map(|s| s.as_str()).unwrap_or("exFAT");
                format::format_volume(drive, fs, "USB DISK").map(|()| format!("formattata {fs}"))
            }
            _ => eject::eject(drive),
        };
        match res {
            Ok(msg) => say(format_args!("{drive}: OK\n{msg}")),
            Err(e) => say(format_args!("{drive}: ERRORE: {e}")),
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([940.0, 620.0])
            .with_title("StickCopy — clona su più chiavette"),
        ..Default::default()
    };
    eframe::run_native(
        "StickCopy",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}

/// Stampa di diagnostica. Nella build release l'eseguibile e' di sottosistema
/// grafico e non ha console: un `println!` li' fallirebbe, quindi l'errore di
/// scrittura viene ignorato (il dettaglio resta comunque in `eject.log`).
fn say(msg: std::fmt::Arguments) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout(), "{msg}");
}
