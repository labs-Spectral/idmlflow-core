//! Shared glyph formatting after the owning projection has established a counter and system.
pub(crate) fn format_number(number: u64, kind: &str) -> String {
    if number == 0 {
        return "0".into();
    }
    let mut n = number;
    if kind.ends_with("alpha") {
        let mut result = Vec::new();
        let first = if kind.starts_with("upper") {
            b'A'
        } else {
            b'a'
        };
        while n > 0 {
            n -= 1;
            result.push(first + (n % 26) as u8);
            n /= 26;
        }
        result.reverse();
        return String::from_utf8(result).unwrap();
    }
    if kind.ends_with("roman") && n < 4000 {
        let mut result = String::new();
        for (value, glyph) in [
            (1000, "M"),
            (900, "CM"),
            (500, "D"),
            (400, "CD"),
            (100, "C"),
            (90, "XC"),
            (50, "L"),
            (40, "XL"),
            (10, "X"),
            (9, "IX"),
            (5, "V"),
            (4, "IV"),
            (1, "I"),
        ] {
            while n >= value {
                result.push_str(glyph);
                n -= value;
            }
        }
        if kind.starts_with("lower") {
            result.make_ascii_lowercase();
        }
        return result;
    }
    number.to_string()
}
