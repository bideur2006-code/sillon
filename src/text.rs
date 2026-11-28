//! Comparaison de textes.

use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Minuscules sans accents.
pub fn fold(s: &str) -> String {
    s.nfd().filter(|&c| !is_combining_mark(c)).flat_map(char::to_lowercase).collect()
}

/// Retire les passages entre parenthèses ou crochets.
pub fn strip_brackets(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                out.push(' ');
            }
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Mots séparés par une seule espace (tout le reste est une séparation).
pub fn words(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}
