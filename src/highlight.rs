//! Petit colorateur syntaxique : une passe linéaire, sans dépendance.
//! Il vise la lisibilité, pas l'exactitude d'un compilateur.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Token {
    #[default]
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
    /// Types, clés de configuration, attributs.
    Name,
    Added,
    Removed,
}

/// Jeton reconnu : plage d'octets `start..end` du code.
pub type Span = (usize, usize, Token);

/// Au-delà, le bloc reste monochrome.
const MAX_BYTES: usize = 500_000;

#[derive(Default)]
struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [u8],
    /// Les chaînes peuvent s'étendre sur plusieurs lignes.
    multiline: bool,
    /// `"""` et `'''` (Python, TOML).
    triple: bool,
    keywords: &'static str,
    /// Un mot commençant par une majuscule est un type.
    types: bool,
    /// Un mot ou une chaîne suivi de ce caractère est une clé.
    key: Option<u8>,
    /// Caractères admis dans un mot en plus des lettres, chiffres et `_`.
    word_extra: &'static [u8],
    ignore_case: bool,
}

const RUST: &str = "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while";
const JS: &str = "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface keyof let new null number of private protected public readonly return set static string super switch this throw true try type typeof undefined var void while with yield";
const PYTHON: &str = "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return self True try while with yield";
const SHELL: &str = "case cd do done elif else esac eval exec exit export fi for function if in local read readonly return set shift source then trap unset until while echo";
const GO: &str = "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var";
const C: &str = "abstract auto bool boolean break byte case catch char class const constexpr continue default delete do double else enum extends extern false final finally float for fun func goto guard if implements import in include inline instanceof int interface internal let long namespace new nil null nullptr object operator override package private protected protocol public return self short signed sizeof static struct super switch synchronized template this throw throws true try typedef typename union unsigned using val var virtual void volatile when while";
const SQL: &str = "add all alter and as asc begin between by case cascade check column commit constraint create cross default delete desc distinct drop else end exists foreign from full group having in index inner insert into is join key left like limit not null offset on or order outer primary references returning right rollback select set table then union unique update values view when where with true false integer text varchar timestamp boolean";
const DATA: &str = "true false null yes no on off";
const RUBY: &str = "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require";

fn language(name: &str) -> Option<Lang> {
    let c_like = Lang {
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        quotes: b"\"'",
        types: true,
        ..Lang::default()
    };
    let hash = Lang { line_comments: &["#"], quotes: b"\"'", ..Lang::default() };
    Some(match name.to_ascii_lowercase().as_str() {
        "rust" | "rs" => Lang { keywords: RUST, multiline: true, ..c_like },
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "mjs" | "cjs" => {
            Lang { keywords: JS, quotes: b"\"'`", ..c_like }
        }
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "java" | "kotlin" | "kt" | "swift" | "objc" | "cs" | "csharp"
        | "dart" | "scala" | "php" | "proto" => Lang { keywords: C, ..c_like },
        "go" | "golang" => Lang { keywords: GO, quotes: b"\"'`", ..c_like },
        "css" | "scss" | "less" => Lang {
            line_comments: &[],
            key: Some(b':'),
            word_extra: b"-",
            types: false,
            ..c_like
        },
        "json" | "json5" | "jsonc" => Lang { keywords: DATA, key: Some(b':'), types: false, ..c_like },
        "python" | "py" => Lang { keywords: PYTHON, triple: true, types: true, ..hash },
        "ruby" | "rb" => Lang { keywords: RUBY, types: true, ..hash },
        "sh" | "bash" | "shell" | "zsh" | "console" | "dockerfile" | "makefile" | "make" => {
            Lang { keywords: SHELL, multiline: true, word_extra: b"-", ..hash }
        }
        "yaml" | "yml" => Lang { keywords: DATA, key: Some(b':'), word_extra: b"-.", ..hash },
        "toml" | "ini" | "conf" | "env" | "properties" => {
            Lang { keywords: DATA, key: Some(b'='), word_extra: b"-.", triple: true, ..hash }
        }
        "sql" => Lang {
            line_comments: &["--"],
            keywords: SQL,
            quotes: b"\"'`",
            ignore_case: true,
            types: false,
            ..c_like
        },
        _ => return None,
    })
}

fn word_byte(b: u8, extra: &[u8]) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80 || extra.contains(&b)
}

fn find(code: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    code.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| from + i)
}

/// Fin (exclue) de la chaîne ouverte par `quote` en `start`.
fn string_end(code: &[u8], start: usize, lang: &Lang) -> usize {
    let quote = code[start];
    if lang.triple && code[start..].starts_with(&[quote; 3]) {
        return find(code, start + 3, &[quote; 3]).map_or(code.len(), |i| i + 3);
    }
    let multiline = lang.multiline || quote == b'`';
    let mut i = start + 1;
    while i < code.len() {
        match code[i] {
            b'\\' => i += 1,
            b'\n' if !multiline => return i,
            c if c == quote => return i + 1,
            _ => {}
        }
        i += 1;
    }
    code.len()
}

/// En Rust, `'a` est une durée de vie et `'a'` un caractère.
fn rust_char(code: &str, start: usize) -> bool {
    let mut chars = code[start + 1..].chars();
    match chars.next() {
        Some('\\') => true,
        Some(_) => chars.next() == Some('\''),
        None => false,
    }
}

fn generic(code: &str, lang: &Lang, rust: bool, out: &mut Vec<Span>) {
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let rest = &bytes[i..];
        if let Some((open, close)) = lang.block_comment
            && rest.starts_with(open.as_bytes())
        {
            let end = find(bytes, i + open.len(), close.as_bytes()).map_or(bytes.len(), |e| e + close.len());
            out.push((i, end, Token::Comment));
            i = end;
        } else if lang.line_comments.iter().any(|c| rest.starts_with(c.as_bytes()))
            // `#` ne commente qu'en début de mot (`$#`, `url#ancre`).
            && (b != b'#' || i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            let end = find(bytes, i, b"\n").unwrap_or(bytes.len());
            out.push((i, end, Token::Comment));
            i = end;
        } else if lang.quotes.contains(&b) && !(rust && b == b'\'' && !rust_char(code, i)) {
            let end = string_end(bytes, i, lang);
            let key = lang.key.is_some_and(|k| next_is(bytes, end, k));
            out.push((i, end, if key { Token::Name } else { Token::Str }));
            i = end;
        } else if b.is_ascii_digit() {
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'.' | b'_')) {
                end += 1;
            }
            out.push((i, end, Token::Number));
            i = end;
        } else if word_byte(b, &[]) {
            let mut end = i + 1;
            while end < bytes.len() && word_byte(bytes[end], lang.word_extra) {
                end += 1;
            }
            let word = &code[i..end];
            let keyword = lang.keywords.split(' ').any(|k| {
                if lang.ignore_case { k.eq_ignore_ascii_case(word) } else { k == word }
            });
            if lang.key.is_some_and(|k| next_is(bytes, end, k)) {
                out.push((i, end, Token::Name));
            } else if keyword {
                out.push((i, end, Token::Keyword));
            } else if lang.types && b.is_ascii_uppercase() {
                out.push((i, end, Token::Name));
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

fn next_is(bytes: &[u8], from: usize, wanted: u8) -> bool {
    bytes[from..].iter().find(|&&b| b != b' ' && b != b'\t') == Some(&wanted)
}

/// HTML et XML : commentaires, noms de balises, attributs et valeurs.
fn markup(code: &str, out: &mut Vec<Span>) {
    let bytes = code.as_bytes();
    let (mut i, mut in_tag) = (0, false);
    while i < bytes.len() {
        let b = bytes[i];
        if bytes[i..].starts_with(b"<!--") {
            let end = find(bytes, i + 4, b"-->").map_or(bytes.len(), |e| e + 3);
            out.push((i, end, Token::Comment));
            i = end;
        } else if b == b'<' {
            let mut end = i + 1;
            while end < bytes.len() && (word_byte(bytes[end], b"-:/!?")) {
                end += 1;
            }
            out.push((i, end, Token::Keyword));
            (i, in_tag) = (end, true);
        } else if in_tag && b == b'>' {
            out.push((i, i + 1, Token::Keyword));
            (i, in_tag) = (i + 1, false);
        } else if in_tag && (b == b'"' || b == b'\'') {
            let end = find(bytes, i + 1, &[b]).map_or(bytes.len(), |e| e + 1);
            out.push((i, end, Token::Str));
            i = end;
        } else if in_tag && word_byte(b, &[]) {
            let mut end = i + 1;
            while end < bytes.len() && word_byte(bytes[end], b"-:.") {
                end += 1;
            }
            out.push((i, end, Token::Name));
            i = end;
        } else {
            i += 1;
        }
    }
}

fn diff(code: &str, out: &mut Vec<Span>) {
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let token = match line.as_bytes().first() {
            Some(b'+') => Some(Token::Added),
            Some(b'-') => Some(Token::Removed),
            Some(b'@') => Some(Token::Comment),
            _ => None,
        };
        if let Some(token) = token {
            out.push((start, start + line.trim_end_matches(['\n', '\r']).len(), token));
        }
        start += line.len();
    }
}

/// Jetons du code, triés et sans chevauchement. Langage inconnu : aucun.
pub fn highlight(name: &str, code: &str) -> Vec<Span> {
    let mut out = Vec::new();
    if code.len() > MAX_BYTES {
        return out;
    }
    match name.to_ascii_lowercase().as_str() {
        "diff" | "patch" => diff(code, &mut out),
        "html" | "xml" | "svg" | "plist" | "vue" => markup(code, &mut out),
        lower => {
            if let Some(lang) = language(lower) {
                generic(code, &lang, matches!(lower, "rust" | "rs"), &mut out);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Token::*;
    use super::*;

    fn tokens<'a>(lang: &str, code: &'a str) -> Vec<(&'a str, Token)> {
        highlight(lang, code).into_iter().map(|(a, b, t)| (&code[a..b], t)).collect()
    }

    #[test]
    fn rust() {
        assert_eq!(
            tokens("rust", "fn f<'a>(x: &'a Str) { 'é'; 42 } // fin \"x\""),
            [("fn", Keyword), ("Str", Name), ("'é'", Str), ("42", Number), ("// fin \"x\"", Comment)]
        );
        assert_eq!(tokens("rs", "/* a\nb */ \"c\\\"d\""), [("/* a\nb */", Comment), ("\"c\\\"d\"", Str)]);
    }

    #[test]
    fn other_languages() {
        assert_eq!(
            tokens("bash", "echo $# a#b # c's"),
            [("echo", Keyword), ("# c's", Comment)]
        );
        assert_eq!(tokens("json", "{\"a\": \"b\", \"n\": true}"), [
            ("\"a\"", Name),
            ("\"b\"", Str),
            ("\"n\"", Name),
            ("true", Keyword),
        ]);
        assert_eq!(tokens("py", "x = \"\"\"a\nb\"\"\""), [("\"\"\"a\nb\"\"\"", Str)]);
        assert_eq!(tokens("SQL", "Select 1 -- x"), [("Select", Keyword), ("1", Number), ("-- x", Comment)]);
        assert_eq!(tokens("yaml", "a-b: yes"), [("a-b", Name), ("yes", Keyword)]);
        assert_eq!(tokens("diff", "+a\n-b\n c\n"), [("+a", Added), ("-b", Removed)]);
        assert_eq!(tokens("html", "<a href=\"x\">l'a</a>"), [
            ("<a", Keyword),
            ("href", Name),
            ("\"x\"", Str),
            (">", Keyword),
            ("</a", Keyword),
            (">", Keyword),
        ]);
        assert!(tokens("inconnu", "if x").is_empty());
    }

    #[test]
    fn broken_input_stays_on_char_boundaries() {
        let nasty = "\"é\\é\n'\\é /* é <!-- é <é a='é \"\"\"é\\";
        for lang in ["rust", "js", "py", "sh", "json", "yaml", "toml", "sql", "css", "html", "diff", "go"] {
            let mut last = 0;
            for (start, end, _) in highlight(lang, nasty) {
                assert!(start >= last && end > start, "{lang}");
                assert!(nasty.get(start..end).is_some(), "{lang}");
                last = end;
            }
        }
    }
}
