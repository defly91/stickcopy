//! Formattazione del volume: azione sempre esplicita e confermata.
//!
//! Usa `FormatEx` da `fmifs.dll`, la stessa API che chiama il "Formatta…" di
//! Esplora risorse: nessun parametro da indovinare, nessun prompt, nessuna
//! localizzazione da indovinare. `format.com` resta solo come ripiego (con tutto
//! l'output salvato in `%APPDATA%\StickCopy\format.log`), perché il suo parser
//! rifiuta facilmente la riga di comando e stampa il dump d'uso.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{PCSTR, PCWSTR};

const TIMEOUT: Duration = Duration::from_secs(180);
const MEDIA_REMOVABLE: u32 = 11;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `stdcall` callback: `BOOLEAN (CALLBACKCOMMAND, DWORD, PVOID)`.
/// Qualsiasi cosa risponda, va bene: accettiamo tutto e verifichiamo il risultato.
unsafe extern "system" fn callback(_command: u32, _sub: u32, _info: *mut c_void) -> u8 {
    1
}

type FormatExFn = unsafe extern "system" fn(
    drive_root: *const u16,
    media_type: u32,
    fs_name: *const u16,
    label: *const u16,
    quick_format: u8,
    cluster_size: u32,
    callback: Option<unsafe extern "system" fn(u32, u32, *mut c_void) -> u8>,
);

pub fn format_volume(drive: char, fs: &str, label: &str) -> Result<(), String> {
    if !crate::volumes::is_mounted(drive) {
        return Err(format!("{drive}: non e' collegata"));
    }
    let fs = normalise_fs(fs);
    let label = sanitize_label(label);
    let before = crate::volumes::ident(drive);

    // nessuno deve tenere aperta la radice del volume mentre si formatta
    let unmount = crate::eject::unmount(drive);

    let mut errors = Vec::new();
    match format_ex(drive, &fs, &label) {
        Ok(()) => {
            if verified(drive, &fs, &before) {
                return Ok(());
            }
            errors.push("FormatEx non ha prodotto il filesystem richiesto".to_string());
        }
        Err(e) => errors.push(format!("FormatEx: {e}")),
    }

    // ripiego: format.com
    match format_com(drive, &fs, &label) {
        Ok(()) => {
            if verified(drive, &fs, &before) {
                return Ok(());
            }
            errors.push("format.com e' uscito senza errori ma il volume non e' cambiato".into());
        }
        Err(e) => errors.push(format!("format.com: {e}")),
    }

    let mut msg = errors.join(" · ");
    if let Err(e) = unmount {
        msg = format!("{msg} (smontaggio: {e})");
    }
    Err(msg)
}

// ------------------------------------------------------------------ FormatEx

fn format_ex(drive: char, fs: &str, label: &str) -> Result<(), String> {
    unsafe {
        let libname = wide("fmifs.dll");
        let lib = LoadLibraryW(PCWSTR(libname.as_ptr())).map_err(|e| format!("fmifs.dll: {e}"))?;
        let proc = GetProcAddress(lib, PCSTR(c"FormatEx".as_ptr() as *const u8));
        let Some(proc) = proc else {
            return Err("FormatEx non esportata da fmifs.dll".into());
        };
        let format_ex: FormatExFn = std::mem::transmute(proc);

        let root = wide(&format!("{drive}:\\"));
        let fsname = wide(fs);
        let lbl = wide(label);
        format_ex(
            root.as_ptr(),
            MEDIA_REMOVABLE,
            fsname.as_ptr(),
            lbl.as_ptr(),
            1, // quick
            0, // dimensione cluster predefinita
            Some(callback),
        );
    }
    Ok(())
}

/// Il volume ora ha il filesystem richiesto (o almeno un seriale diverso)?
fn verified(drive: char, fs: &str, before: &Option<(String, u32)>) -> bool {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some((now_fs, now_serial)) = crate::volumes::ident(drive) {
            let fs_ok = now_fs.eq_ignore_ascii_case(fs);
            let changed = before.as_ref().map(|(_, s)| *s != now_serial).unwrap_or(true);
            if fs_ok && changed {
                return true;
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ---------------------------------------------------------------- ripiego: CLI

fn format_com(drive: char, fs: &str, label: &str) -> Result<(), String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("format.com");
    cmd.arg(format!("{drive}:"))
        .arg(format!("/FS:{fs}"))
        .arg("/Q")
        .arg("/Y");
    // /V va sempre passato, anche vuoto: senza, format.com chiede l'etichetta
    // e con stdin chiuso si pianta o annulla.
    cmd.arg(format!("/V:{label}"));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let args = format!("{drive}: /FS:{fs} /Q /Y /V:{label}");
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("avvio impossibile: {e}"))?;

    let mut out = String::new();
    let mut err = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut out);
    }
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut err);
    }

    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(150)),
            Ok(None) => {
                let _ = child.kill();
                return Err(format!("nessuna risposta entro {}s", TIMEOUT.as_secs()));
            }
            Err(e) => return Err(e.to_string()),
        }
    };

    if status.success() {
        return Ok(());
    }
    log_failure(&args, status.code(), &out, &err);
    let mut msg = clean(&err);
    if msg.is_empty() {
        msg = clean(&out);
    }
    if msg.is_empty() {
        msg = format!("codice di uscita {:?}", status.code());
    }
    Err(msg)
}

fn log_failure(args: &str, code: Option<i32>, out: &str, err: &str) {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("StickCopy");
    let _ = std::fs::create_dir_all(&base);
    let line = format!(
        "[{}] format.com {args} -> codice {code:?}\n--- stdout ---\n{out}\n--- stderr ---\n{err}\n\n",
        crate::plan::mtime_secs(Some(std::time::SystemTime::now()))
    );
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(base.join("format.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

// ------------------------------------------------------------------- utility

fn normalise_fs(fs: &str) -> String {
    match fs.to_ascii_uppercase().as_str() {
        "FAT" | "FAT16" => "FAT".into(),
        "FAT32" => "FAT32".into(),
        "NTFS" => "NTFS".into(),
        _ => "exFAT".into(),
    }
}

fn sanitize_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .take(11)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Tiene solo le righe che dicono qualcosa, senza il rumore del copyright.
fn clean(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| {
            !l.is_empty()
                && !l.contains("Microsoft")
                && !l.contains("(C)")
                && !l.to_lowercase().contains("tutti i diritti")
        })
        .collect();
    let mut s = lines.join(" ");
    if s.chars().count() > 220 {
        s = s.chars().take(220).collect::<String>() + "…";
    }
    s
}
