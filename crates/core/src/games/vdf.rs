// Tiny reader for Valve's KeyValues text format (libraryfolders.vdf, *.acf).
// We only need flat `"key" "value"` pairs, so nesting is ignored.

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut s = String::new();
                while let Some(ch) = chars.next() {
                    match ch {
                        '\\' => {
                            if let Some(esc) = chars.next() {
                                s.push(match esc {
                                    'n' => '\n',
                                    't' => '\t',
                                    other => other,
                                });
                            }
                        }
                        '"' => break,
                        other => s.push(other),
                    }
                }
                out.push(Tok::Str(s));
            }
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '/' if chars.peek() == Some(&'/') => {
                // line comment
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

// All `"key" "value"` pairs in document order (keys lower-cased).
pub fn pairs(src: &str) -> Vec<(String, String)> {
    let toks = tokenize(src);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < toks.len() {
        if let (Tok::Str(k), Tok::Str(v)) = (&toks[i], &toks[i + 1]) {
            out.push((k.to_lowercase(), v.clone()));
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

pub fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

// Tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders() {
        let src = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
        "apps" { "730" "123" }
    }
    "1"
    {
        "path"      "D:\\SteamLibrary"
    }
}"#;
        let p = pairs(src);
        let paths: Vec<_> = p
            .iter()
            .filter(|(k, _)| k == "path")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(
            paths,
            vec![r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"]
        );
    }

    #[test]
    fn parses_manifest() {
        let src = "\"AppState\"\n{\n\t\"appid\"\t\t\"1091500\"\n\t\"name\"\t\t\"Cyberpunk 2077\"\n\t\"SizeOnDisk\"\t\t\"70000000000\"\n}";
        let p = pairs(src);
        assert_eq!(get(&p, "appid"), Some("1091500"));
        assert_eq!(get(&p, "name"), Some("Cyberpunk 2077"));
        assert_eq!(get(&p, "sizeondisk"), Some("70000000000"));
    }
}
