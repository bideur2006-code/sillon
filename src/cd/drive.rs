//! Lecteurs de CD du système : Linux (/dev/sr0…) et Windows (D:, E:…).

use super::{SectorReader, Toc, TocTrack, SECTOR_BYTES};
use std::io;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    /// chemin passé au système : « /dev/sr0 » ou « D: »
    pub path: String,
    /// nom affiché : « /dev/sr0 · ASUS DRW-24D5MT »
    pub name: String,
}

/// Un lecteur ouvert.
pub trait Drive: SectorReader + Send {
    fn toc(&mut self) -> io::Result<Toc>;
    fn eject(&mut self) -> io::Result<()>;
}

/// Lecteur imaginaire (variable d'environnement SILLON_CD_SIMULE) : il permet d'essayer
/// l'interface sans lecteur. Il présente un CD connu de MusicBrainz et joue des notes.
pub const SIMULATED: &str = "simulé";

pub fn simulated_enabled() -> bool {
    std::env::var_os("SILLON_CD_SIMULE").is_some()
}

pub fn list() -> Vec<DriveInfo> {
    let mut drives = platform::list();
    if simulated_enabled() {
        drives.push(DriveInfo { path: SIMULATED.into(), name: "Lecteur simulé (essais)".into() });
    }
    drives
}

pub fn open(path: &str) -> io::Result<Box<dyn Drive>> {
    if path == SIMULATED {
        return Ok(Box::new(Simulated::default()));
    }
    platform::open(path)
}

/// Faux lecteur : chaque piste est une note différente, légèrement plus lente qu'un vrai.
#[derive(Default)]
pub struct Simulated {
    pub toc: Option<Toc>,
    /// secteurs qui échouent toujours (pour essayer la gestion des rayures)
    pub scratched: Vec<u32>,
}

impl Simulated {
    fn table(&self) -> Toc {
        self.toc.clone().unwrap_or_else(|| {
            // disque 2 de « Saturday Sessions: The Dermot O’Leary Show »
            let offsets = [
                150, 14026, 26562, 42056, 59530, 80433, 97163, 110918, 126612, 139963, 165879, 181799, 194133,
                209245, 229221, 242664, 257677, 268373, 286175, 301158, 317643, 339424,
            ];
            Toc {
                tracks: offsets
                    .iter()
                    .enumerate()
                    .map(|(i, &o)| TocTrack { number: i as u8 + 1, start: o - 150, data: false })
                    .collect(),
                leadout: 349_450 - 150,
            }
        })
    }
}

impl SectorReader for Simulated {
    fn read_sectors(&mut self, lba: u32, count: u32, buffer: &mut [u8]) -> io::Result<()> {
        if (lba..lba + count).any(|s| self.scratched.contains(&s)) {
            return Err(io::Error::other("secteur illisible"));
        }
        let toc = self.table();
        let track = toc.tracks.iter().rposition(|t| t.start <= lba).unwrap_or(0);
        let freq = 220.0 * 2f64.powf(track as f64 / 12.0);
        for (i, frame) in buffer[..count as usize * SECTOR_BYTES].chunks_exact_mut(4).enumerate() {
            let t = (lba as f64 * 588.0 + i as f64) / 44_100.0;
            let v = ((t * freq * std::f64::consts::TAU).sin() * 8000.0) as i16;
            frame[..2].copy_from_slice(&v.to_le_bytes());
            frame[2..].copy_from_slice(&v.to_le_bytes());
        }
        if std::env::var_os("SILLON_CD_SIMULE").is_some_and(|v| v.to_string_lossy().contains("lent")) {
            std::thread::sleep(std::time::Duration::from_millis(count as u64));
        }
        Ok(())
    }
}

impl Drive for Simulated {
    fn toc(&mut self) -> io::Result<Toc> {
        Ok(self.table())
    }
    fn eject(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    // valeurs de linux/cdrom.h
    const CDROMREADTOCHDR: libc::c_ulong = 0x5305;
    const CDROMREADTOCENTRY: libc::c_ulong = 0x5306;
    const CDROMEJECT: libc::c_ulong = 0x5309;
    const CDROMREADAUDIO: libc::c_ulong = 0x530e;
    const CDROM_DRIVE_STATUS: libc::c_ulong = 0x5326;
    const CDROM_LOCKDOOR: libc::c_ulong = 0x5329;
    const CDROM_LBA: u8 = 0x01;
    const CDROM_LEADOUT: u8 = 0xAA;
    const CDROM_DATA_TRACK: u8 = 0x04;
    const CDS_NO_DISC: libc::c_int = 1;
    const CDS_TRAY_OPEN: libc::c_int = 2;
    const CDS_DRIVE_NOT_READY: libc::c_int = 3;
    const CDSL_CURRENT: libc::c_int = libc::c_int::MAX;

    #[repr(C)]
    #[derive(Default)]
    struct TocHeader {
        first: u8,
        last: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct TocEntry {
        track: u8,
        /// adr (4 bits de poids faible) et ctrl (4 bits de poids fort)
        adr_ctrl: u8,
        format: u8,
        lba: libc::c_int,
        datamode: u8,
    }

    #[repr(C)]
    struct ReadAudio {
        lba: libc::c_int,
        addr_format: u8,
        nframes: libc::c_int,
        buf: *mut u8,
    }

    pub struct Linux {
        file: File,
    }

    fn ioctl<T>(file: &File, request: libc::c_ulong, arg: *mut T) -> io::Result<libc::c_int> {
        // SAFETY : arg pointe vers une structure de la taille attendue par le noyau
        let r = unsafe { libc::ioctl(file.as_raw_fd(), request as _, arg) };
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(r)
        }
    }

    fn read(path: &str) -> String {
        std::fs::read_to_string(path).map(|s| s.trim().to_owned()).unwrap_or_default()
    }

    pub fn list() -> Vec<DriveInfo> {
        let mut names: Vec<String> = std::fs::read_dir("/sys/block")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("sr"))
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|n| {
                let model = format!("{} {}", read(&format!("/sys/block/{n}/device/vendor")), read(&format!("/sys/block/{n}/device/model")));
                let path = format!("/dev/{n}");
                let model = model.trim();
                DriveInfo { name: if model.is_empty() { path.clone() } else { format!("{path} · {model}") }, path }
            })
            .collect()
    }

    pub fn open(path: &str) -> io::Result<Box<dyn Drive>> {
        // O_NONBLOCK : le lecteur s'ouvre même sans disque, pour pouvoir le dire clairement
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        Ok(Box::new(Linux { file }))
    }

    impl SectorReader for Linux {
        fn read_sectors(&mut self, lba: u32, count: u32, buffer: &mut [u8]) -> io::Result<()> {
            assert!(buffer.len() >= count as usize * SECTOR_BYTES);
            let mut request =
                ReadAudio { lba: lba as libc::c_int, addr_format: CDROM_LBA, nframes: count as libc::c_int, buf: buffer.as_mut_ptr() };
            ioctl(&self.file, CDROMREADAUDIO, &mut request).map(|_| ())
        }

        fn max_sectors(&self) -> u32 {
            // le noyau refuse plus de 75 secteurs par demande
            50
        }
    }

    impl Drive for Linux {
        fn toc(&mut self) -> io::Result<Toc> {
            match ioctl(&self.file, CDROM_DRIVE_STATUS, CDSL_CURRENT as usize as *mut u8) {
                Ok(CDS_NO_DISC) => return Err(io::Error::new(io::ErrorKind::NotFound, "pas de disque")),
                Ok(CDS_TRAY_OPEN) => return Err(io::Error::new(io::ErrorKind::NotFound, "tiroir ouvert")),
                Ok(CDS_DRIVE_NOT_READY) => return Err(io::Error::new(io::ErrorKind::WouldBlock, "lecteur pas prêt")),
                _ => {}
            }
            let mut header = TocHeader::default();
            ioctl(&self.file, CDROMREADTOCHDR, &mut header)?;
            let mut tracks = Vec::new();
            let mut leadout = 0;
            for number in (header.first..=header.last).chain([CDROM_LEADOUT]) {
                let mut entry = TocEntry { track: number, format: CDROM_LBA, ..Default::default() };
                ioctl(&self.file, CDROMREADTOCENTRY, &mut entry)?;
                let start = entry.lba.max(0) as u32;
                if number == CDROM_LEADOUT {
                    leadout = start;
                } else {
                    tracks.push(TocTrack { number, start, data: (entry.adr_ctrl >> 4) & CDROM_DATA_TRACK != 0 });
                }
            }
            if tracks.is_empty() || leadout == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "table des matières vide"));
            }
            Ok(Toc { tracks, leadout })
        }

        fn eject(&mut self) -> io::Result<()> {
            let _ = ioctl(&self.file, CDROM_LOCKDOOR, std::ptr::null_mut::<u8>());
            ioctl(&self.file, CDROMEJECT, std::ptr::null_mut::<u8>()).map(|_| ())
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetLogicalDrives, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const GENERIC_READ: u32 = 0x8000_0000;
    const DRIVE_CDROM: u32 = 5;
    const IOCTL_CDROM_READ_TOC: u32 = 0x0002_4000;
    const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E;
    const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808;
    const CDDA: i32 = 2;

    #[repr(C)]
    struct RawReadInfo {
        disk_offset: i64,
        sector_count: u32,
        track_mode: i32,
    }

    pub struct Windows {
        handle: HANDLE,
    }

    // SAFETY : le descripteur n'est utilisé que par un fil à la fois (&mut self)
    unsafe impl Send for Windows {}

    impl Drop for Windows {
        fn drop(&mut self) {
            // SAFETY : descripteur ouvert par CreateFileW
            unsafe { CloseHandle(self.handle) };
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub fn list() -> Vec<DriveInfo> {
        // SAFETY : fonctions sans argument ou avec une chaîne terminée par zéro
        let mask = unsafe { GetLogicalDrives() };
        (0..26u32)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| char::from(b'A' + i as u8))
            .filter(|letter| unsafe { GetDriveTypeW(wide(&format!("{letter}:\\")).as_ptr()) } == DRIVE_CDROM)
            .map(|letter| DriveInfo { path: format!("{letter}:"), name: format!("Lecteur {letter}:") })
            .collect()
    }

    pub fn open(path: &str) -> io::Result<Box<dyn Drive>> {
        let name = wide(&format!("\\\\.\\{path}"));
        // SAFETY : chaîne terminée par zéro, pas d'attributs de sécurité
        let handle = unsafe {
            CreateFileW(name.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Box::new(Windows { handle }))
    }

    impl Windows {
        fn control(&self, code: u32, input: &[u8], output: &mut [u8]) -> io::Result<usize> {
            let mut returned = 0u32;
            // SAFETY : les tampons sont valides pour les tailles indiquées
            let ok = unsafe {
                DeviceIoControl(
                    self.handle,
                    code,
                    if input.is_empty() { std::ptr::null() } else { input.as_ptr() as *const c_void },
                    input.len() as u32,
                    if output.is_empty() { std::ptr::null_mut() } else { output.as_mut_ptr() as *mut c_void },
                    output.len() as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(returned as usize)
            }
        }
    }

    impl SectorReader for Windows {
        fn read_sectors(&mut self, lba: u32, count: u32, buffer: &mut [u8]) -> io::Result<()> {
            let info = RawReadInfo { disk_offset: lba as i64 * 2048, sector_count: count, track_mode: CDDA };
            // SAFETY : structure C simple, lue comme octets
            let input = unsafe {
                std::slice::from_raw_parts(&info as *const RawReadInfo as *const u8, std::mem::size_of::<RawReadInfo>())
            };
            let size = count as usize * SECTOR_BYTES;
            let n = self.control(IOCTL_CDROM_RAW_READ, input, &mut buffer[..size])?;
            if n < size {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "lecture incomplète"));
            }
            Ok(())
        }

        fn max_sectors(&self) -> u32 {
            // les pilotes Windows limitent souvent un transfert à 64 Kio
            26
        }
    }

    impl Drive for Windows {
        fn toc(&mut self) -> io::Result<Toc> {
            let mut raw = [0u8; 804];
            self.control(IOCTL_CDROM_READ_TOC, &[], &mut raw)
                .map_err(|e| io::Error::new(io::ErrorKind::NotFound, format!("pas de disque lisible ({e})")))?;
            let (first, last) = (raw[2], raw[3]);
            let mut tracks = Vec::new();
            let mut leadout = 0;
            for k in 0..=(last.saturating_sub(first) as usize + 1).min(99) {
                let entry = &raw[4 + k * 8..12 + k * 8];
                let start = ((entry[5] as u32 * 60 + entry[6] as u32) * 75 + entry[7] as u32).saturating_sub(150);
                if entry[2] == 0xAA {
                    leadout = start;
                    break;
                }
                tracks.push(TocTrack { number: entry[2], start, data: entry[1] & 0x04 != 0 });
            }
            if tracks.is_empty() || leadout == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "table des matières vide"));
            }
            Ok(Toc { tracks, leadout })
        }

        fn eject(&mut self) -> io::Result<()> {
            self.control(IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []).map(|_| ())
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use super::*;

    pub fn list() -> Vec<DriveInfo> {
        Vec::new()
    }

    pub fn open(_: &str) -> io::Result<Box<dyn Drive>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "copie de CD non disponible sur ce système"))
    }
}
