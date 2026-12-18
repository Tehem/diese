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
    // Un fichier uniquement en CR n'a aucun `\n` : il ne faut pas l'étiqueter LF.
    let line_ending = if text.contains('\r') && crlf == 0 && newlines == 0 {
        "CR"
    } else {
        match (crlf, newlines - crlf) {
            (0, _) => "LF",
            (_, 0) => "CRLF",
            _ => "LF + CRLF",
        }
    };
    let (breaks, terminated) = if line_ending == "CR" {
        (text.bytes().filter(|&b| b == b'\r').count(), text.ends_with('\r'))
    } else {
        (newlines, text.ends_with('\n'))
    };
    let unterminated = !text.is_empty() && !terminated;
    Source { lines: breaks + usize::from(unterminated), text, encoding, line_ending }
}

/// Forme d'édition : un seul type de saut, `\n`. L'étiquette d'origine sert à réécrire.
pub fn normalize(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// Réécrit le texte dans l'encodage et les fins de ligne d'origine.
/// Un caractère absent de Windows-1252 fait basculer le fichier en UTF-8.
pub fn encode(text: &str, encoding: &str, ending: &str) -> (Vec<u8>, &'static str) {
    let body = match ending {
        "CRLF" => text.replace('\n', "\r\n"),
        "CR" => text.replace('\n', "\r"),
        _ => text.to_owned(),
    };
    match encoding {
        "UTF-16 LE" => (utf16_bytes(&body, true), "UTF-16 LE"),
        "UTF-16 BE" => (utf16_bytes(&body, false), "UTF-16 BE"),
        "UTF-8 BOM" => {
            let mut bytes = vec![0xef, 0xbb, 0xbf];
            bytes.extend(body.as_bytes());
            (bytes, "UTF-8 BOM")
        }
        "Windows-1252" => match cp1252_encode(&body) {
            Some(bytes) => (bytes, "Windows-1252"),
            None => (body.into_bytes(), "UTF-8"),
        },
        _ => (body.into_bytes(), "UTF-8"),
    }
}

fn utf16_bytes(text: &str, le: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.extend_from_slice(if le { &[0xff, 0xfe] } else { &[0xfe, 0xff] });
    for unit in text.encode_utf16() {
        out.extend_from_slice(&if le { unit.to_le_bytes() } else { unit.to_be_bytes() });
    }
    out
}

fn cp1252_encode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let b = if (c as u32) < 0x80 || ((c as u32) >= 0xA0 && (c as u32) <= 0xFF) {
            c as u8
        } else {
            0x80_u8 + u8::try_from(CP1252.iter().position(|&ch| ch == c)?).ok()?
        };
        out.push(b);
    }
    Some(out)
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
        assert_eq!(decode(b"a\rb\r".to_vec()).line_ending, "CR");
    }

    #[test]
    fn normalize_and_encode_roundtrip() {
        let s = decode(b"a\r\nb\r\n".to_vec());
        let text = normalize(&s.text);
        assert_eq!(text, "a\nb\n");
        let (bytes, encoding) = encode(&text, s.encoding, s.line_ending);
        assert_eq!(encoding, "UTF-8");
        assert_eq!(decode(bytes).text, "a\r\nb\r\n");

        let s = decode(b"\xef\xbb\xbf# x\n".to_vec());
        let (bytes, encoding) = encode(&normalize(&s.text), s.encoding, s.line_ending);
        assert_eq!((encoding, decode(bytes).text.as_str()), ("UTF-8 BOM", "# x\n"));

        let s = decode(vec![0xff, 0xfe, 0xe9, 0, b'\n', 0]);
        let (bytes, encoding) = encode(&s.text, s.encoding, s.line_ending);
        assert_eq!(encoding, "UTF-16 LE");
        assert_eq!(decode(bytes).text, "é\n");

        let s = decode(vec![0xfe, 0xff, 0, 0xe9, 0, b'\n']);
        let (bytes, encoding) = encode(&s.text, s.encoding, s.line_ending);
        assert_eq!(encoding, "UTF-16 BE");
        assert_eq!(decode(bytes).text, "é\n");

        let s = decode(b"\xe9t\xe9 \x80\n".to_vec());
        let (bytes, encoding) = encode(&normalize(&s.text), s.encoding, "LF");
        assert_eq!(encoding, "Windows-1252");
        assert_eq!(bytes, b"\xe9t\xe9 \x80\n");

        let (bytes, encoding) = encode("a\nb\n", "UTF-8", "CR");
        assert_eq!((encoding, bytes.as_slice()), ("UTF-8", &b"a\rb\r"[..]));
        assert_eq!(decode(bytes).line_ending, "CR");

        let (bytes, encoding) = encode("a\nb\n", "UTF-8", "LF + CRLF");
        assert_eq!((encoding, bytes.as_slice()), ("UTF-8", &b"a\nb\n"[..]));

        let (bytes, encoding) = encode("你好\n", "Windows-1252", "LF");
        assert_eq!((encoding, bytes.as_slice()), ("UTF-8", "你好\n".as_bytes()));
    }
}
