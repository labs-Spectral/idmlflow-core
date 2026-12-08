use std::fmt::Write as _;

fn byte_escape(bytes: &[u8]) -> Option<u8> {
    if let [b'%', high, low, ..] = bytes {
        let digit = |b| char::from(b).to_digit(16).map(|n| n as u8);
        return Some(digit(*high)? * 16 + digit(*low)?);
    }
    None
}

/// Decode URI escapes exactly once. Unescaped Unicode and literal plus signs are retained.
pub(crate) fn decode_uri(value: &str) -> Option<String> {
    let mut bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    while let Some((&head, tail)) = bytes.split_first() {
        if head == b'%' {
            decoded.push(byte_escape(bytes)?);
            bytes = &bytes[3..];
        } else {
            decoded.push(head);
            bytes = tail;
        }
    }
    String::from_utf8(decoded).ok()
}

/// urllib.parse.unquote decodes each valid escape even beside a malformed
/// sequence, leaving literal percent signs and replacing invalid UTF-8.
pub(crate) fn decode_wrapper_uri(input: &str) -> String {
    let mut bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    while let Some((&first, rest)) = bytes.split_first() {
        if let Some(decoded) = byte_escape(bytes) {
            out.push(decoded);
            bytes = &bytes[3..];
        } else {
            out.push(first);
            bytes = rest;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn path_byte_literal(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~/".contains(&b)
}
pub(crate) fn uri_path_len(path: &str) -> u64 {
    path.bytes()
        .map(|b| if path_byte_literal(b) { 1 } else { 3 })
        .sum()
}
pub(crate) fn virtual_uri(path: &str) -> String {
    let mut result = String::from("idml:/");
    for b in path.bytes() {
        if path_byte_literal(b) {
            result.push(char::from(b));
        } else {
            write!(result, "%{b:02X}").expect("writing to String");
        }
    }
    result
}

#[derive(Clone, Copy)]
pub(crate) enum NameIssue {
    InvalidCharacter,
    InvalidUtf8,
}

pub(crate) fn unescape_style(value: &str) -> (String, Vec<NameIssue>) {
    let input = value.as_bytes();
    let mut result = String::with_capacity(value.len());
    let mut issues = Vec::new();
    let mut index = 0;
    while index < input.len() {
        let mut end = index;
        let mut decoded = Vec::new();
        while let Some(byte) = byte_escape(&input[end..]) {
            if matches!(byte, 0..=8 | 11..=12 | 14..=31) {
                if !issues
                    .iter()
                    .any(|issue| matches!(issue, NameIssue::InvalidCharacter))
                {
                    issues.push(NameIssue::InvalidCharacter);
                }
            } else {
                decoded.push(byte);
            }
            end += 3;
        }
        if end == index {
            let character = value[index..].chars().next().expect("nonempty name");
            result.push(character);
            index += character.len_utf8();
            continue;
        }
        match std::str::from_utf8(&decoded) {
            Ok(utf8) => {
                for ch in utf8.chars() {
                    if matches!(ch, '\u{fffe}' | '\u{ffff}') {
                        if !issues
                            .iter()
                            .any(|issue| matches!(issue, NameIssue::InvalidCharacter))
                        {
                            issues.push(NameIssue::InvalidCharacter);
                        }
                    } else {
                        result.push(ch);
                    }
                }
            }
            Err(_) => {
                if !issues
                    .iter()
                    .any(|issue| matches!(issue, NameIssue::InvalidUtf8))
                {
                    issues.push(NameIssue::InvalidUtf8);
                }
                result.push_str(&value[index..end]);
            }
        }
        index = end;
    }
    (result, issues)
}

pub(crate) fn style_name(value: &str) -> (String, Vec<NameIssue>) {
    // X005 removes these IDML markers before decoding. Escaped brackets are literal.
    unescape_style(&remove_style_type(value))
}

pub(crate) fn remove_style_type(value: &str) -> String {
    let value = value.split_once("$ID/").map_or(value, |(_, name)| name);
    let mut name = value.replace(['[', ']'], "");
    for prefix in [
        "ParagraphStyle/",
        "CharacterStyle/",
        "ObjectStyle/",
        "TableStyle/",
        "CellStyle/",
    ] {
        name = name.replace(prefix, "");
    }
    name
}

pub(crate) fn hub_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    if name.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        slug.push('_');
    }
    for ch in name.chars() {
        match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' => slug.push(ch),
            '~' | '\u{2dc}' => slug.push_str("_-_"),
            _ => slug.push('_'),
        }
    }
    slug
}

/// D024 uses canonical decomposition, Unicode alphanumerics and a segment limit.
pub(crate) fn wrapper_slug(value: &str, segments: usize) -> String {
    use unicode_normalization::UnicodeNormalization;
    static WORD: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^[\p{L}\p{N}_-]$").unwrap());
    let mut filtered = String::new();
    let mut encoded = [0; 4];
    for c in value.nfd() {
        if WORD.is_match(c.encode_utf8(&mut encoded)) {
            filtered.push(c);
        } else if c.is_whitespace() || "’°:;,()*".contains(c) {
            filtered.push(' ');
        }
    }
    let mut result = String::new();
    let mut separator = false;
    let mut segment = 1;
    for c in filtered.trim().chars() {
        if c == '_' || c == '-' || c.is_whitespace() {
            if !separator {
                if segment == segments {
                    break;
                }
                segment += 1;
                result.push('_');
            }
            separator = true;
        } else {
            result.push(c);
            separator = false;
        }
    }
    result
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;
    #[test]
    fn matches_python_unicode_word_categories_in_slug_names() {
        assert_eq!(wrapper_slug("בְ", 5), "ב");
        assert_eq!(wrapper_slug("ﬁé", 5), "ﬁe");
        assert_eq!(wrapper_slug("A-B_C D E F", 5), "A_B_C_D_E");
        assert_eq!(wrapper_slug("A-B_C D E F", 100), "A_B_C_D_E_F");
    }
}
