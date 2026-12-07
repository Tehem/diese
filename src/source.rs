//! Décodage du fichier et informations affichées dans la barre d'état.

pub struct Source {
    pub text: String,
    pub encoding: &'static str,
    pub line_ending: &'static str,
    pub lines: usize,
}

/// Caractères Windows-1252 de la plage 0x80..=0x9F (le reste suit Latin-1).
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

fn utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|c| read([c[0], c[1]]));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

pub fn decode(bytes: Vec<u8>) -> Source {
    let (text, encoding) = match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => (utf16(rest, u16::from_le_bytes), "UTF-16 LE"),
        [0xfe, 0xff, rest @ ..] => (utf16(rest, u16::from_be_bytes), "UTF-16 BE"),
        [0xef, 0xbb, 0xbf, rest @ ..] => (String::from_utf8_lossy(rest).into_owned(), "UTF-8 BOM"),
        _ => match String::from_utf8(bytes) {
            Ok(text) => (text, "UTF-8"),
            Err(e) => {
                let text = e
                    .as_bytes()
                    .iter()
                    .map(|&b| match b {
                        0x80..=0x9f => CP1252[usize::from(b - 0x80)],
                        _ => char::from(b),
                    })
                    .collect();
                (text, "Windows-1252")
            }
        },
    };
    let newlines = text.bytes().filter(|&b| b == b'\n').count();
    let crlf = text.matches("\r\n").count();
    let line_ending = match (crlf, newlines - crlf) {
        (0, _) => "LF",
        (_, 0) => "CRLF",
        _ => "LF + CRLF",
    };
    let unterminated = !text.is_empty() && !text.ends_with('\n');
    Source { lines: newlines + usize::from(unterminated), text, encoding, line_ending }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_and_line_endings() {
        let s = decode(b"a\r\nb\r\n".to_vec());
        assert_eq!((s.encoding, s.line_ending, s.lines), ("UTF-8", "CRLF", 2));
        let s = decode(b"\xef\xbb\xbf# x".to_vec());
        assert_eq!((s.text.as_str(), s.encoding, s.lines), ("# x", "UTF-8 BOM", 1));
        let s = decode(vec![0xff, 0xfe, 0xe9, 0, b'\n', 0]);
        assert_eq!((s.text.as_str(), s.encoding, s.line_ending), ("é\n", "UTF-16 LE", "LF"));
        let s = decode(b"\xe9t\xe9 \x80\na\r\n".to_vec());
        assert_eq!((s.text.as_str(), s.encoding), ("été €\na\r\n", "Windows-1252"));
        assert_eq!(s.line_ending, "LF + CRLF");
        assert_eq!(decode(Vec::new()).lines, 0);
    }
}
