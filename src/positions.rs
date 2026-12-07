//! Reprise de lecture : la ligne où chaque fichier a été quitté.

use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSString, NSUserDefaults};

const KEY: &str = "positions";
/// Au-delà, les fichiers lus il y a le plus longtemps sont oubliés.
const LIMIT: usize = 200;

/// Une entrée vaut « ligne, tabulation, chemin » ; les plus récentes d'abord.
fn find(entries: &[String], path: &str) -> Option<u32> {
    entries
        .iter()
        .filter_map(|e| e.split_once('\t'))
        .find(|&(_, p)| p == path)
        .and_then(|(line, _)| line.parse().ok())
}

/// Remplace l'entrée du fichier. En début de document, il n'y a rien à retenir.
fn update(entries: &mut Vec<String>, path: &str, line: u32) {
    entries.retain(|e| e.split_once('\t').is_none_or(|(_, p)| p != path));
    if line > 1 {
        entries.insert(0, format!("{line}\t{path}"));
        entries.truncate(LIMIT);
    }
}

fn entries() -> Vec<String> {
    NSUserDefaults::standardUserDefaults()
        .stringArrayForKey(&NSString::from_str(KEY))
        .map_or_else(Vec::new, |a| a.iter().map(|s| s.to_string()).collect())
}

pub fn saved(path: &str) -> Option<u32> {
    find(&entries(), path)
}

pub fn save(path: &str, line: u32) {
    let mut entries = entries();
    update(&mut entries, path, line);
    let strings: Vec<_> = entries.iter().map(|e| NSString::from_str(e)).collect();
    let array = NSArray::from_retained_slice(&strings);
    let value: &AnyObject = &array;
    unsafe {
        NSUserDefaults::standardUserDefaults().setObject_forKey(Some(value), &NSString::from_str(KEY))
    };
}

/// Suit « Effacer le menu » des fichiers récents : plus de trace des lectures.
pub fn clear() {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(KEY));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_latest_line_of_each_file() {
        let mut entries = Vec::new();
        update(&mut entries, "/a.md", 12);
        update(&mut entries, "/b.md", 3);
        update(&mut entries, "/a.md", 40);
        assert_eq!(entries, ["40\t/a.md", "3\t/b.md"]);
        assert_eq!(find(&entries, "/a.md"), Some(40));
        assert_eq!(find(&entries, "/c.md"), None);
    }

    #[test]
    fn forgets_a_file_left_at_the_top() {
        let mut entries = Vec::new();
        update(&mut entries, "/a.md", 12);
        update(&mut entries, "/a.md", 1);
        assert!(entries.is_empty());
    }

    #[test]
    fn keeps_only_the_most_recent_files() {
        let mut entries = Vec::new();
        for i in 0..LIMIT + 5 {
            update(&mut entries, &format!("/{i}.md"), 2);
        }
        assert_eq!(entries.len(), LIMIT);
        assert_eq!(find(&entries, "/0.md"), None);
        assert_eq!(find(&entries, &format!("/{}.md", LIMIT + 4)), Some(2));
    }
}
