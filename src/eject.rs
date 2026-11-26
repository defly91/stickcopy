//! Espulsione sicura delle chiavette.
//!
//! Strategia: prima `CM_Request_Device_EjectW` sul devnode del dispositivo USB
//! (e' la stessa strada di "Rimozione sicura dell'hardware", quindi rispetta i
//! veto delle applicazioni che hanno file aperti). Se non e' disponibile, si
//! ripiega su un lock/dismount del volume + `IOCTL_STORAGE_EJECT_MEDIA`.
//!
//! L'espulsione di piu' chiavette insieme gira su un thread per lettera, ma la
//! ricerca del devnode costa un giro di `SetupDi*` e un'apertura per ogni volume
//! del sistema: la si fa una volta sola e la si condivide (vedi `disk_map`),
//! altrimenti ogni thread apre anche i volumi che gli altri stanno rimuovendo.
//! I tempi di ogni tappa finiscono in `%APPDATA%\StickCopy\eject.log`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_IDW, CM_Get_Parent, CM_LOCATE_DEVNODE_FLAGS, CM_Locate_DevNodeW,
    CM_Request_Device_EjectW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW,
    SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, GUID_DEVINTERFACE_VOLUME, IOCTL_STORAGE_EJECT_MEDIA,
    IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_MEDIA_REMOVAL, PREVENT_MEDIA_REMOVAL,
    STORAGE_DEVICE_NUMBER,
};
use windows::core::PCWSTR;

const GENERIC_READ_WRITE: u32 = 0xC000_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Espelle l'intero dispositivo che contiene `drive`, poi verifica che la lettera
/// sia davvero sparita. Ritorna una descrizione della strada usata, o un errore
/// leggibile (compreso il nome dell'app che blocca la rimozione, se Windows lo dice).
pub fn eject(drive: char) -> Result<String, String> {
    let mut laps = Laps::start();
    let res = eject_timed(drive, &mut laps);
    log_eject(drive, &res, &laps);
    res
}

/// Espelle piu' unita' in parallelo e riporta `(lettera, esito, millisecondi)`.
/// E' lo scenario "sette chiavette insieme", ed e' il caso peggiore per il costo
/// dell'enumerazione: serve alla diagnosi da riga di comando (`--eject-all`).
pub fn eject_all(drives: &[char]) -> Vec<(char, Result<String, String>, u128)> {
    // Un solo giro di enumerazione *prima* di partire: nessun thread deve aprire
    // i volumi mentre il PnP sta gia' rimuovendo i dispositivi.
    prewarm_topology();

    let mut handles = Vec::new();
    for &drive in drives {
        handles.push(std::thread::spawn(move || {
            let t = Instant::now();
            let res = eject(drive);
            (drive, res, t.elapsed().as_millis())
        }));
    }
    handles.into_iter().filter_map(|h| h.join().ok()).collect()
}

fn eject_timed(drive: char, laps: &mut Laps) -> Result<String, String> {
    if !crate::volumes::is_mounted(drive) {
        return Err(format!("{drive}: non e' collegata (o e' gia' espulsa)"));
    }
    laps.lap("controllo");

    let how = match request_eject_cm(drive, laps) {
        Ok(()) => "rimozione sicura".to_string(),
        Err(cm_err) => match eject_media(drive, laps) {
            Ok(()) => "espulsione media".to_string(),
            Err(media_err) => return Err(format!("{cm_err} ({media_err})")),
        },
    };

    // Il comando puo' riuscire senza che il dispositivo venga rimosso davvero
    // (firmware che ignorano l'ordine di espulsione): aspettiamo e controlliamo.
    let t = Instant::now();
    for _ in 0..60 {
        if !crate::volumes::is_mounted(drive) {
            laps.record("verifica", t.elapsed());
            return Ok(how);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    laps.record("verifica (ancora collegata)", t.elapsed());
    Err(format!(
        "{how} richiesta, ma {drive}: risulta ancora collegata: chiudi Esplora risorse e riprova"
    ))
}

// ---------------------------------------------------------------- strada 1: PnP

/// Solo la strada PnP (per diagnostica).
pub fn eject_cm(drive: char) -> Result<(), String> {
    let mut laps = Laps::start();
    let res = request_eject_cm(drive, &mut laps);
    let for_log = match &res {
        Ok(()) => Ok("rimozione sicura".to_string()),
        Err(e) => Err(e.clone()),
    };
    log_eject(drive, &for_log, &laps);
    res
}

fn request_eject_cm(drive: char, laps: &mut Laps) -> Result<(), String> {
    // Il devnode del volume ha come genitore ROOT\VOLMGR, non il disco: il nodo
    // del disco si ricava dall'instance id ("...\_??_USBSTOR#DISK&VEN_...#...").
    let (target, _) = eject_target(drive, laps)
        .ok_or_else(|| "dispositivo non trovato nella topologia PnP".to_string())?;

    let mut veto = 0i32;
    let mut who = [0u16; 260];
    let cr = unsafe {
        CM_Request_Device_EjectW(
            target,
            Some(&mut veto as *mut i32 as *mut _),
            Some(&mut who),
            0,
        )
    };
    laps.lap("CM_Request_Device_Eject");
    if cr.0 == 0 {
        return Ok(());
    }

    let app = {
        let end = who.iter().position(|&c| c == 0).unwrap_or(who.len());
        String::from_utf16_lossy(&who[..end])
    };
    let reason = match veto {
        3 | 4 => format!(
            "bloccata da un programma{}",
            if app.is_empty() {
                String::new()
            } else {
                format!(": {app}")
            }
        ),
        5 => "ci sono file aperti".to_string(),
        6 => "il dispositivo ha rifiutato la rimozione".to_string(),
        7 | 11 => "il driver del dispositivo e' in uso".to_string(),
        12 => "permessi insufficienti (serve amministratore)".to_string(),
        _ => {
            if app.is_empty() {
                format!("richiesta rifiutata (codice {})", cr.0)
            } else {
                format!("richiesta rifiutata da {app} (codice {})", cr.0)
            }
        }
    };
    Err(reason)
}

/// Un giro di enumerazione delle interfacce volume presenti: per ognuna il
/// numero di disco fisico e l'instance id del volume
/// (`STORAGE\VOLUME\_??_USBSTOR#DISK&VEN_...#SERIAL&0#{GUID}`).
///
/// Costa un'apertura di device per interfaccia (e i volumi sono tutti quelli
/// del sistema, non solo le chiavette): e' la parte cara, quindi si chiama una
/// volta e si tiene il risultato (vedi `disk_map`).
fn volume_interfaces(laps: &mut Laps) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let set = match unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_VOLUME),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    } {
        Ok(set) => set,
        Err(_) => {
            laps.lap("enumerazione (fallita)");
            return out;
        }
    };

    let mut idx = 0u32;
    while idx < 64 {
        let mut iface: SP_DEVICE_INTERFACE_DATA = unsafe { core::mem::zeroed() };
        iface.cbSize = core::mem::size_of_val(&iface) as u32;
        if unsafe {
            SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVINTERFACE_VOLUME, idx, &mut iface)
        }
        .is_err()
        {
            break;
        }
        idx += 1;

        let mut req = 0u32;
        let _ =
            unsafe { SetupDiGetDeviceInterfaceDetailW(set, &iface, None, 0, Some(&mut req), None) };
        if req == 0 {
            continue;
        }
        let mut buf = vec![0u8; req as usize];
        let cb = if cfg!(target_pointer_width = "64") {
            8u32
        } else {
            6u32
        };
        unsafe { core::ptr::write_unaligned(buf.as_mut_ptr() as *mut u32, cb) };

        let mut devinfo: SP_DEVINFO_DATA = unsafe { core::mem::zeroed() };
        devinfo.cbSize = core::mem::size_of_val(&devinfo) as u32;
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &iface,
                Some(buf.as_mut_ptr() as *mut _),
                req,
                Some(&mut req),
                Some(&mut devinfo),
            )
        }
        .is_err()
        {
            continue;
        }

        let path = {
            let ptr = unsafe { buf.as_ptr().add(4) } as *const u16;
            unsafe { PCWSTR(ptr).to_string() }.unwrap_or_default()
        };

        // Se il volume sta sparendo (rimozione in corso) l'apertura puo' fallire:
        // si salta e si tiene quello che si e' gia' raccolto.
        let Ok((disk, _)) = device_number_of(&path) else {
            continue;
        };

        let mut id = [0u16; 512];
        if unsafe { SetupDiGetDeviceInstanceIdW(set, &devinfo, Some(&mut id), None) }.is_err() {
            continue;
        }
        let end = id.iter().position(|&c| c == 0).unwrap_or(id.len());
        out.push((disk, String::from_utf16_lossy(&id[..end])));
    }

    unsafe { SetupDiDestroyDeviceInfoList(set as HDEVINFO).ok() };
    out
}

/// Trova il devnode del volume montato su `drive` (usato dalla diagnostica).
fn volume_devinst(drive: char) -> Result<u32, String> {
    let disk = volume_disk_number(drive)
        .map_err(|e| format!("impossibile identificare il disco di {drive}: {e}"))?;
    let mut laps = Laps::start();
    for (dn, inst) in volume_interfaces(&mut laps) {
        if dn != disk {
            continue;
        }
        let wid = wide(&inst);
        let mut devinst = 0u32;
        if unsafe {
            CM_Locate_DevNodeW(
                &mut devinst,
                PCWSTR(wid.as_ptr()),
                CM_LOCATE_DEVNODE_FLAGS(0),
            )
        }
        .0 == 0
        {
            return Ok(devinst);
        }
    }
    Err("volume non trovato nella topologia PnP".to_string())
}

/// Instance id ("USBSTOR\\DISK&VEN_...") di un devnode.
fn instance_id(devinst: u32) -> Option<String> {
    let mut id = [0u16; 512];
    if unsafe { CM_Get_Device_IDW(devinst, &mut id, 0) }.0 != 0 {
        return None;
    }
    let end = id.iter().position(|&c| c == 0).unwrap_or(id.len());
    Some(String::from_utf16_lossy(&id[..end]))
}

/// Diagnostica non distruttiva: che dispositivo c'e' dietro a `drive`.
pub fn probe(drive: char) -> Result<String, String> {
    let mut out = String::new();
    let mut laps = Laps::start();
    let (dn, pn) = device_number_of(&volume_device_path(drive))?;
    out.push_str(&format!("volume {drive}: -> disco {dn}, partizione {pn}\n"));
    let vol = volume_devinst(drive)?;
    out.push_str(&format!(
        "devnode volume: {} {}\n",
        vol,
        instance_id(vol).unwrap_or_default()
    ));
    match disk_devinst_fresh(drive, &mut laps) {
        Some((dev, inst)) => {
            out.push_str(&format!("devnode disco:  {dev} {inst}\n"));
            let mut cur = dev;
            for i in 0..6 {
                let mut parent = 0u32;
                if unsafe { CM_Get_Parent(&mut parent, cur, 0) }.0 != 0 {
                    break;
                }
                out.push_str(&format!(
                    "  parent {i}: {parent} {}\n",
                    instance_id(parent).unwrap_or_default()
                ));
                cur = parent;
            }
        }
        None => out.push_str("devnode del disco non trovato\n"),
    }
    Ok(out)
}

/// Risale dal disco al nodo del dispositivo USB (quello che usa "Rimozione sicura").
fn usb_device_ancestor(devinst: u32) -> Option<u32> {
    let mut cur = devinst;
    for _ in 0..6 {
        let id = instance_id(cur)?;
        if id.to_uppercase().starts_with(r"USB\VID_") {
            return Some(cur);
        }
        let mut parent = 0u32;
        if unsafe { CM_Get_Parent(&mut parent, cur, 0) }.0 != 0 {
            return None;
        }
        cur = parent;
    }
    None
}

/// Nodo da espellere: preferibilmente il dispositivo USB, altrimenti il disco.
fn eject_target(drive: char, laps: &mut Laps) -> Option<(u32, String)> {
    let (disk, disk_id) = disk_devinst(drive, laps)?;
    match usb_device_ancestor(disk) {
        Some(usb) => Some((usb, instance_id(usb).unwrap_or_default())),
        None => Some((disk, disk_id)),
    }
}

/// Il devnode del disco che contiene il volume montato su `drive`.
///
/// Il volume (`STORAGE\VOLUME\_??_USBSTOR#DISK&VEN_...#SERIAL&0#{GUID}`) non ha il
/// disco come genitore: il suo parent e' `ROOT\VOLMGR`. Il percorso del disco sta
/// pero' dentro il suo instance id, codificato con `#` al posto di `\`.
///
/// La ricerca passa dalla mappa condivisa: con sette chiavette insieme il costo
/// dell'enumerazione si paga una volta, non una per thread (ed e' importante che
/// nessun thread apra i volumi mentre il PnP li sta gia' rimuovendo).
fn disk_devinst(drive: char, laps: &mut Laps) -> Option<(u32, String)> {
    let disk = volume_disk_number(drive).ok()?;
    laps.lap("numero di disco");
    disk_devinst_by_number(disk, laps)
}

/// Come `disk_devinst`, ma senza passare dalla mappa (diagnostica `--probe`).
fn disk_devinst_fresh(drive: char, laps: &mut Laps) -> Option<(u32, String)> {
    let disk = volume_disk_number(drive).ok()?;
    laps.lap("numero di disco");
    let by_disk = enumerate_disks(laps);
    let hit = by_disk.get(&disk).cloned();
    laps.lap("topologia (enumerazione)");
    hit
}

/// Numero di disco -> (devnode del disco, instance id) per i dischi presenti.
fn enumerate_disks(laps: &mut Laps) -> HashMap<u32, (u32, String)> {
    let mut out = HashMap::new();
    for (disk, inst) in volume_interfaces(laps) {
        if out.contains_key(&disk) {
            continue;
        }
        if let Some(hit) = devinst_from_storage_id(&inst) {
            out.insert(disk, hit);
        }
    }
    out
}

/// Ultima enumerazione riuscita, condivisa fra i thread di espulsione.
struct DiskMap {
    at: Instant,
    by_disk: HashMap<u32, (u32, String)>,
}

fn disk_map() -> &'static Mutex<Option<DiskMap>> {
    static MAP: OnceLock<Mutex<Option<DiskMap>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(None))
}

/// Quanto la mappa resta valida: abbastanza per servire tutte le chiavette di un
/// lotto, poco per accorgersi di una chiavetta inserita dopo.
const MAP_TTL: Duration = Duration::from_millis(2000);

fn disk_devinst_by_number(disk: u32, laps: &mut Laps) -> Option<(u32, String)> {
    let mut guard = disk_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = guard.as_ref()
        && map.at.elapsed() < MAP_TTL
        && let Some(hit) = map.by_disk.get(&disk)
    {
        let hit = hit.clone();
        laps.lap("topologia (condivisa)");
        return Some(hit);
    }

    // mappa vecchia, oppure disco appena inserito: un giro di enumerazione, poi
    // la mappa aggiornata resta a disposizione degli altri thread
    let by_disk = enumerate_disks(laps);
    let hit = by_disk.get(&disk).cloned();
    *guard = Some(DiskMap {
        at: Instant::now(),
        by_disk,
    });
    laps.lap("topologia (enumerazione)");
    hit
}

/// Riscalda la mappa prima di espellere un lotto: cosi' il giro di enumerazione
/// non cade mentre i dispositivi stanno gia' sparendo.
fn prewarm_topology() {
    let mut laps = Laps::start();
    let by_disk = enumerate_disks(&mut laps);
    let mut guard = disk_map().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(DiskMap {
        at: Instant::now(),
        by_disk,
    });
}

fn devinst_from_storage_id(vol_id: &str) -> Option<(u32, String)> {
    const BUSES: [&str; 4] = ["USBSTOR#", "USB#", "SCSI#", "SD#"];
    let upper = vol_id.to_uppercase();
    let start = BUSES.iter().filter_map(|b| upper.find(b)).min()?;

    let mut id = vol_id[start..].to_string();
    if let Some(p) = id.rfind('#') {
        id.truncate(p); // via il GUID dell'interfaccia in coda
    }
    let inst = id.replace('#', "\\");

    let w = wide(&inst);
    let mut devinst = 0u32;
    let cr =
        unsafe { CM_Locate_DevNodeW(&mut devinst, PCWSTR(w.as_ptr()), CM_LOCATE_DEVNODE_FLAGS(0)) };
    (cr.0 == 0).then_some((devinst, inst))
}

fn volume_device_path(drive: char) -> String {
    format!(r"\\.\{drive}:")
}

fn volume_disk_number(drive: char) -> Result<u32, String> {
    let (dn, _) = device_number_of(&volume_device_path(drive))?;
    Ok(dn)
}

fn device_number_of(path: &str) -> Result<(u32, u32), String> {
    let h = open_device(path)?;
    let mut sdn = STORAGE_DEVICE_NUMBER::default();
    let mut ret = 0u32;
    let res = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some(&mut sdn as *mut _ as *mut _),
            core::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut ret),
            None,
        )
    };
    unsafe { CloseHandle(h).ok() };
    res.map_err(|e| e.to_string())?;
    Ok((sdn.DeviceNumber, sdn.PartitionNumber))
}

fn open_device(path: &str) -> Result<HANDLE, String> {
    let w = wide(path);
    unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| format!("{path}: {e}"))
}

fn open_volume_rw(drive: char) -> Result<HANDLE, String> {
    let w = wide(&volume_device_path(drive));
    unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_READ_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| format!("accesso al volume negato: {e}"))
}

// ------------------------------------------------------ strada 2: espulsione media

/// Blocca e smonta il volume, lasciando la lettera di unità libera: serve prima
/// di formattare e come primo passo verso la rimozione.
pub fn unmount(drive: char) -> Result<(), String> {
    let h = open_volume_rw(drive)?;
    let ioctl = |code: u32| -> windows::core::Result<()> {
        let mut ret = 0u32;
        unsafe { DeviceIoControl(h, code, None, 0, None, 0, Some(&mut ret), None) }
    };
    let lock = ioctl(FSCTL_LOCK_VOLUME);
    let dismount = ioctl(FSCTL_DISMOUNT_VOLUME);
    unsafe { CloseHandle(h).ok() };
    lock.map_err(|e| format!("blocco del volume: {e}"))?;
    dismount.map_err(|e| format!("smontaggio: {e}"))?;
    Ok(())
}

fn eject_media(drive: char, laps: &mut Laps) -> Result<(), String> {
    let h = open_volume_rw(drive)?;
    laps.lap("media: apertura");

    let ioctl = |code: u32,
                 inbuf: Option<*const core::ffi::c_void>,
                 inlen: u32,
                 outbuf: Option<*mut core::ffi::c_void>,
                 outlen: u32|
     -> windows::core::Result<()> {
        let mut ret = 0u32;
        unsafe { DeviceIoControl(h, code, inbuf, inlen, outbuf, outlen, Some(&mut ret), None) }
    };

    // 1. blocco del volume (se fallisce perche' qualche file e' aperto, proseguo
    //    comunque: l'espulsione dira' lei se e' il caso)
    let _ = ioctl(FSCTL_LOCK_VOLUME, None, 0, None, 0);
    let _ = ioctl(FSCTL_DISMOUNT_VOLUME, None, 0, None, 0);
    laps.lap("media: smontaggio");

    let pmr = PREVENT_MEDIA_REMOVAL {
        PreventMediaRemoval: false,
    };
    let _ = ioctl(
        IOCTL_STORAGE_MEDIA_REMOVAL,
        Some(&pmr as *const _ as *const _),
        core::mem::size_of::<PREVENT_MEDIA_REMOVAL>() as u32,
        None,
        0,
    );
    let res = ioctl(IOCTL_STORAGE_EJECT_MEDIA, None, 0, None, 0);
    laps.lap("media: eject");

    unsafe { CloseHandle(h).ok() };
    res.map_err(|e| format!("segnalazione di espulsione fallita: {e}"))
}

// ------------------------------------------------------------------ diagnostica

/// Cronometro diagnostico: le tappe di un'espulsione finiscono in
/// `%APPDATA%\StickCopy\eject.log`, una riga per chiavetta. Serve a capire dove
/// va il tempo quando se ne espellono sette insieme.
struct Laps {
    last: Instant,
    steps: Vec<(&'static str, u128)>,
}

impl Laps {
    fn start() -> Self {
        Laps {
            last: Instant::now(),
            steps: Vec::new(),
        }
    }

    fn lap(&mut self, what: &'static str) {
        let d = self.last.elapsed();
        self.record(what, d);
    }

    fn record(&mut self, what: &'static str, d: Duration) {
        self.steps.push((what, d.as_millis()));
        self.last = Instant::now();
    }

    fn render(&self) -> String {
        let parts: Vec<String> = self
            .steps
            .iter()
            .map(|(what, ms)| format!("{what} {ms} ms"))
            .collect();
        let total: u128 = self.steps.iter().map(|(_, ms)| *ms).sum();
        format!("{} ms totali | {}", total, parts.join(", "))
    }
}

fn log_eject(drive: char, res: &Result<String, String>, laps: &Laps) {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("StickCopy");
    let _ = std::fs::create_dir_all(&base);
    let esito = match res {
        Ok(how) => format!("OK ({how})"),
        Err(e) => format!("ERRORE: {e}"),
    };
    let line = format!(
        "[{}] {drive}: {esito} | {}\n",
        crate::plan::mtime_secs(Some(std::time::SystemTime::now())),
        laps.render()
    );
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(base.join("eject.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}
