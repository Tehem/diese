//! Brouillons de secours : les modifications non enregistrées, recopiées sur
//! le disque pour survivre à un plantage ou à un arrêt forcé.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &str = "diese-brouillon-1";
const EXTENSION: &str = "brouillon";

#[derive(Debug, Default, PartialEq)]
pub struct Draft {
    /// Fichier d'origine ; aucun pour un document jamais enregistré.
    pub path: Option<PathBuf>,
    /// Date et taille du fichier au moment de la modification, pour voir s'il
    /// a changé depuis.
    pub base: Option<(SystemTime, u64)>,
    pub encoding: String,
    pub ending: String,
    pub text: String,
}

impl Draft {
    /// Un en-tête d'une ligne par champ, puis le texte tel quel.
    fn serialize(&self) -> String {
        let base = self
            .base
            .and_then(|(time, size)| Some((time.duration_since(UNIX_EPOCH).ok()?.as_nanos(), size)))
            .map_or_else(String::new, |(nanos, size)| format!("{nanos} {size}"));
        let path = self.path.as_ref().and_then(|p| p.to_str()).filter(|p| !p.contains('\n')).unwrap_or("");
        format!("{MAGIC}\n{}\n{}\n{base}\n{path}\n{}", self.encoding, self.ending, self.text)
    }

    fn parse(content: &str) -> Option<Self> {
        let mut parts = content.splitn(6, '\n');
        if parts.next()? != MAGIC {
            return None;
        }
        let encoding = parts.next()?.to_owned();
        let ending = parts.next()?.to_owned();
        let base = parts.next()?.split_once(' ').and_then(|(nanos, size)| {
            let nanos: u128 = nanos.parse().ok()?;
            let since = std::time::Duration::new(
                u64::try_from(nanos / 1_000_000_000).ok()?,
                (nanos % 1_000_000_000) as u32,
            );
            Some((UNIX_EPOCH + since, size.parse().ok()?))
        });
        let path = Some(parts.next()?).filter(|p| !p.is_empty()).map(PathBuf::from);
        let text = parts.next()?.to_owned();
        Some(Self { path, base, encoding, ending, text })
    }
}

pub fn directory() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join("Library/Application Support/net.tehem.diese/Brouillons"))
}

/// Nom inédit. Il porte le processus propriétaire, pour qu'une seconde instance
/// ne prenne pas un brouillon encore en cours pour un abandonné.
pub fn new_file(dir: &Path) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{}-{millis}-{n}.{EXTENSION}", std::process::id()))
}

pub fn owner(file: &Path) -> Option<u32> {
    file.file_name()?.to_str()?.split('-').next()?.parse().ok()
}

/// Écrit d'un bloc, lisible par le seul utilisateur.
pub fn write(file: &Path, draft: &Draft) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let tmp = file.with_extension("tmp");
    let mut out = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    out.write_all(draft.serialize().as_bytes())?;
    out.sync_all()?;
    std::fs::rename(&tmp, file)
}

/// Les brouillons présents, du plus ancien au plus récent. Un fichier illisible
/// est laissé en place.
pub fn list(dir: &Path) -> Vec<(PathBuf, Draft)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == EXTENSION))
        .collect();
    files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    files
        .into_iter()
        .filter_map(|p| {
            let draft = Draft::parse(&std::fs::read_to_string(&p).ok()?)?;
            Some((p, draft))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_draft_survives_the_round_trip() {
        let dir = std::env::temp_dir().join(format!("diese-test-{}", std::process::id()));
        let draft = Draft {
            path: Some("/tmp/é.md".into()),
            base: Some((UNIX_EPOCH + Duration::new(1_700_000_000, 42), 7)),
            encoding: "UTF-16 LE".into(),
            ending: "CRLF".into(),
            text: "# Titre\n\nligne\n".into(),
        };
        let untitled = Draft { encoding: "UTF-8".into(), ending: "LF".into(), ..Draft::default() };
        let (first, second) = (new_file(&dir), new_file(&dir));
        assert_ne!(first, second);
        assert_eq!(owner(&first), Some(std::process::id()));
        write(&first, &draft).unwrap();
        write(&second, &untitled).unwrap();
        let found = list(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|(_, d)| *d == draft));
        assert!(found.iter().any(|(_, d)| *d == untitled));
    }

    #[test]
    fn a_foreign_file_is_ignored() {
        assert_eq!(Draft::parse("# Un fichier quelconque\n"), None);
        assert_eq!(Draft::parse(""), None);
    }
}
