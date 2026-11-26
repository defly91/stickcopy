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
            Ok(msg) => println!("{drive}: OK
{msg}"),
            Err(e) => println!("{drive}: ERRORE: {e}"),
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
