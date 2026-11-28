//! Parcours des dossiers, regroupement par album et réécriture sûre des fichiers.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const AUDIO_EXTENSIONS: [&str; 8] = ["mp3", "flac", "m4a", "m4b", "ogg", "oga", "opus", "wav"];
pub const MAX_FILES: usize = 20_000;

pub fn is_audio(path: &Path) -> bool {
    let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    !hidden
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// Fichiers audio d'un dossier et de ses sous-dossiers (raccourcis symboliques ignorés).
pub fn scan(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(folder, &mut out);
    out
}

fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            walk(&path, out);
        } else if kind.is_file() && is_audio(&path) {
            out.push(path);
        }
    }
}

/// Comparaison « naturelle » : « 2 » avant « 10 », sans tenir compte des majuscules.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (x, y) = (number(&mut a), number(&mut b));
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => match x.to_lowercase().cmp(y.to_lowercase()) {
                Ordering::Equal => {
                    a.next();
                    b.next();
                }
                other => return other,
            },
        }
    }
}

/// « CD1 », « Disque 2 », « disc-3 »
fn is_disc_folder(name: &str) -> bool {
    let n = name.to_lowercase();
    ["cd", "disc", "disk", "disque"].iter().any(|p| {
        n.strip_prefix(p).is_some_and(|rest| {
            let rest = rest.trim_start_matches([' ', '.', '_', '-']);
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
        })
    })
}

#[derive(Debug, Clone)]
pub struct Group {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
}

/// Un groupe par dossier ; les sous-dossiers « CD1 », « Disque 2 »… rejoignent leur album.
pub fn group_by_folder(files: &[PathBuf]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut sorted = files.to_vec();
    sorted.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    for file in sorted {
        let mut folder = file.parent().unwrap_or(Path::new("")).to_path_buf();
        if folder.file_name().is_some_and(|n| is_disc_folder(&n.to_string_lossy())) {
            folder.pop();
        }
        match groups.iter_mut().find(|g| g.folder == folder) {
            Some(g) => g.files.push(file),
            None => groups.push(Group { folder, files: vec![file] }),
        }
    }
    groups.sort_by(|a, b| natural_cmp(&a.folder.to_string_lossy(), &b.folder.to_string_lossy()));
    groups
}

/// Remplace un fichier d'un seul coup : le nouveau contenu est écrit à côté puis renommé.
/// Il n'y a jamais de fichier à moitié écrit ; les droits d'accès sont conservés.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let permissions = fs::metadata(path)?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "fichier en lecture seule"));
    }
    let name = path.file_name().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let temp = path.with_file_name(format!(".{}.{}.sillon-tmp", name.to_string_lossy(), std::process::id()));
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        // certains supports (clés USB) n'ont pas de droits : ce n'est pas bloquant
        let _ = fs::set_permissions(&temp, permissions);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Crée un fichier sans jamais en écraser un ; faux s'il existait déjà.
pub fn create_new(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    match fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(bytes).map(|()| true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}
