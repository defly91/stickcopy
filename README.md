# StickCopy

[![CI](https://github.com/defly91/stickcopy/actions/workflows/ci.yml/badge.svg)](https://github.com/defly91/stickcopy/actions/workflows/ci.yml)


App desktop Windows (Rust + egui) per clonare una selezione di file su molte chiavette
USB, con auto-mode: inserisci la chiavetta vuota → copia → espulsione automatica.

![Interfaccia di StickCopy](docs/stickcopy.png)

Scarica `StickCopy.exe` dalla pagina **Releases** (nessuna installazione, nessun runtime
da aggiungere) oppure compilalo come qui sotto.

## Compilare

```powershell
cd stickcopy
cargo test          # 3 test: piano di copia, nomi duplicati, copia reale su cartella
cargo build --release
```

Eseguibile: `C:\Users\<utente>\AppData\Local\stickcopy-target\release\stickcopy.exe`
(il `target/` è fuori da OneDrive, vedi `.cargo/config.toml`).

Per spostarlo altrove basta copiare l'exe: non ha dipendenze, non installa nulla.

## Come si usa

1. **Sorgente** — `+ File` (uno o più file) e `+ Cartella` (una o più cartelle).
   - i file scelti finiscono nella **radice** della chiavetta;
   - le cartelle ricreano la loro struttura (sottocartelle comprese);
   - se due file hanno lo stesso nome diventa `report.pdf` / `report (2).pdf`.
2. **Preset** — dai un nome alla sessione e premi `Salva preset`. Un click su un preset
   ricarica quella selezione anche dopo aver chiuso l'app.
3. **Modalità manuale** — `Copia su tutte le vuote`, poi `ESPelli le completate`.
4. **AUTO-MODE** — ogni chiavetta **vuota** che inserisci viene copiata ed espulsa da sola.
   Le chiavette che contengono altri file *non vengono toccate* (card arancione).
5. **Formattazione** — solo manuale, dal menu `⋯` della card: finestra di conferma con
   scelta del filesystem (exFAT / FAT32 / NTFS / FAT), poi il volume viene smontato e
   formattato. L'esito viene **verificato** rileggendo il filesystem e il serial: se non
   è cambiato nulla, la card diventa rossa invece di dichiarare un falso successo.

## Stati della card

| colore | significato |
|---|---|
| verde acqua | vuota, pronta |
| verde | già copiata (stessi file, stessa dimensione e data) |
| arancione | contiene altri file / copia parziale |
| blu | copia in corso (annullabile) |
| verde scuro | completata |
| rosso | problema (motivo scritto nella card) |

## Note tecniche

- **Nessun file marcatore**: "già copiata" si calcola confrontando nome + dimensione +
  data di modifica (tolleranza 3 s per la granularità di FAT/exFAT).
- **Verifica**: non fa checksum, quindi non rileva la corruzione silenziosa del supporto;
  per quello serve un `fc /b` o una verifica hash (non implementata).
- **Sicurezza dei dati**: i file vengono scritti con `sync_all()` prima dell'espulsione.
- **Espulsione**: `CM_Request_Device_EjectW` sul **nodo del dispositivo USB**
  (`USB\VID_xxxx&PID_yyyy\seriale`), che è la stessa strada di "Rimozione sicura
  dell'hardware". Il nodo si trova così: dal volume si legge l'instance id del disco
  (`STORAGE\VOLUME\_??_USBSTOR#DISK&...`), si risale al devnode del disco e da lì al
  suo genitore `USB\VID_...`. Puntare il *disco* invece del dispositivo USB restituisce
  `CR_REMOVE_VETOED` (23) su molte chiavette: verificato su hardware reale.
  Fallback: lock/dismount + `IOCTL_STORAGE_EJECT_MEDIA` (molti firmware lo ignorano).
  Dopo il comando l'app aspetta fino a 3 s che la lettera sparisca davvero: se resta,
  la card diventa rossa con il motivo.
- **Formattazione**: usa `FormatEx` da `fmifs.dll` (l'API del "Formatta…" di Esplora
  risorse) — niente riga di comando, niente prompt, niente sorprese di localizzazione.
  Prima l'app smonta il volume (`FSCTL_LOCK_VOLUME` + `FSCTL_DISMOUNT_VOLUME`) e mette in
  pausa il polling delle chiavette. `format.com` resta solo come ripiego: la sua riga di
  comando veniva rifiutata e l'errore mostrava il dump d'uso (con dentro `/V:`), da cui
  il bug segnalato in prima battuta. Output del ripiego in `%APPDATA%\StickCopyormat.log`.
- **Amministratore**: non c'è un manifest UAC; l'app parte normale e mostra
  `Riavvia come admin`. Serve per la formattazione e per la cache di scrittura.
- **Limiti**: FAT32 non accetta file > 4 GB (bloccato con messaggio prima della copia);
  spazio libero controllato prima di partire.
- **Mappa porte del dongle**: non implementata di proposito. La topologia USB
  (SetupAPI hub/porte) dà una corrispondenza "porta fisica ↔ chiavetta" valida solo per
  quel PC e quel dongle in quella porta; spostando l'hub la mappa si rompe. Le chiavette
  sono invece riconosciute per volume serial (stabile finché non le riformatti).

## Verificato su hardware reale (26/11)

- Rilevamento e classificazione di una chiavetta FAT32 da 3.7 GB con file estranei: ok.
- Espulsione su due controller diversi (`General UDisk`, `VendorCo ProductCode`): ok,
  ~120 ms, lettera di unità rimossa.
- Scoperta che conta: puntando il nodo del *disco* Windows risponde `CR_REMOVE_VETOED`
  (23); puntando il nodo del *dispositivo USB* la rimozione riesce. Da qui il codice di
  `eject_target()`.
- Nota: dopo l'espulsione, alla reinserzione Windows può assegnare una lettera diversa
  (visto G: -> E:). L'app enumera a ogni ciclo, quindi non se ne accorge nessuno.
- Formattazione con `FormatEx` (fmifs.dll): FAT32 -> exFAT in **0,98 s**, etichetta
  preservata, filesystem e serial verificati; scrittura/lettura su exFAT ok; ritorno a
  FAT32 ok. Il ripiego `format.com` non è mai stato usato (`format.log` non creato).
- Chiavetta con solo `System Volume Information` riconosciuta come **vuota** (prima
  risultava "copia parziale": era un bug, la cartella la crea Windows da solo).

## Preferenze

`%APPDATA%\StickCopy\store.json`: preset, ultima selezione, nome sessione,
numero di copie in parallelo (default 7, quante le porte del dongle), auto-mode.

## Rigenerare gli screenshot

Le immagini in `docs/` sono generate dall'app stessa, con dati finti, dalla feature
opzionale `demo` (non entra nel binario di release):

```powershell
cargo build --release --features demo
$env:STICKCOPY_DEMO="1"; $env:STICKCOPY_SHOT="docs/stickcopy.png"
target/release\stickcopy.exe

$env:STICKCOPY_DEMO="help"; $env:STICKCOPY_SHOT="docs/stickcopy-help.png"
target/release\stickcopy.exe
```

`STICKCOPY_SHOT` fa salvare uno screenshot della finestra e chiude: utile anche per
controllare la grafica senza toccare il desktop.

## Diagnostica da riga di comando (build debug)

```powershell
stickcopy.exe --probe G      # topologia PnP: disco, volume, nodo USB (non tocca nulla)
stickcopy.exe --eject-cm G   # solo la strada PnP
stickcopy.exe --eject G      # espulsione completa con verifica
stickcopy.exe --eject-all E,F,G,H,I,J,K   # lotto in parallelo, con i tempi
```

Ogni espulsione scrive una riga in `%APPDATA%\StickCopy\eject.log` con il tempo di
ogni tappa (controllo, topologia PnP, `CM_Request_Device_Eject`, eventuale ripiego
sul media, verifica). Con `--eject-all` i tempi delle sette chiavette si confrontano
direttamente: se la voce «topologia» pesa su più righe, l'enumerazione è stata
ripetuta invece di essere presa dalla mappa condivisa.

## Debug


## Licenza

Doppia licenza **MIT OR Apache-2.0**, a tua scelta: vedi [LICENSE-MIT](LICENSE-MIT) e
[LICENSE-APACHE](LICENSE-APACHE).

Le dipendenze di terze parti e le **licenze dei font incorporati nel binario** sono in
[THIRD-PARTY.md](THIRD-PARTY.md); i testi delle licenze dei font sono in
[`licenses/fonts/`](licenses/fonts/), da allegare alle release.
