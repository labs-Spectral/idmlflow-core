use super::*;
use std::io::Write;

fn write_rule(
    writer: &mut impl Write,
    role: &str,
    signature: &PropertySignature,
) -> io::Result<()> {
    // The adopted names are class tokens. Escape punctuation and leading digits.
    for token in role.split_whitespace() {
        template::class(writer, token)?;
    }
    writeln!(writer, " {{")?;
    for (name, value) in signature {
        if matches!(name.as_str(), "name" | "native-name" | "remap" | "role") {
            continue;
        }
        // CSSa may carry technical keys that aren't valid CSS property names.
        if !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            || name.is_empty()
            || name.as_bytes()[0].is_ascii_digit()
        {
            continue;
        }
        write!(writer, "  {name}: ")?;
        let quoted = name == "font-family";
        if quoted {
            writer.write_all(b"\"")?;
        }
        let mut start = 0;
        for (index, ch) in value.char_indices() {
            let escape = matches!(ch, '\\' | '\r' | '\n' | '\x0c')
                || quoted && ch == '"'
                || !quoted && (matches!(ch, ';' | '{' | '}') || value[index..].starts_with("/*"));
            if escape {
                writer.write_all(value[start..index].as_bytes())?;
                write!(writer, "\\{:x} ", ch as u32)?;
                start = index + ch.len_utf8();
            }
        }
        writer.write_all(value[start..].as_bytes())?;
        if quoted {
            writer.write_all(b"\"")?;
        }
        writeln!(writer, ";")?;
    }
    writeln!(writer, "}}\n")
}

fn write(writer: &mut impl Write, catalog: &OverrideCatalog) -> io::Result<()> {
    writeln!(writer, "/* Auto-generated CSS from IDMLFlow */\n")?;
    for (layout, label) in [("para", "Paragraph styles"), ("inline", "Character styles")] {
        let styles = named_styles(catalog, layout);
        if !styles.is_empty() {
            writeln!(writer, "/* {label} */")?;
            for style in styles {
                write_rule(writer, &style.projected_role, &style.signature)?;
            }
        }
    }
    for (category, label) in [
        (OverrideCategory::Paragraph, "Paragraph style overrides"),
        (OverrideCategory::Character, "Character style overrides"),
        (OverrideCategory::Object, "Object style overrides"),
    ] {
        let mut rules = catalog
            .overrides
            .iter()
            .filter(|r| r.category == category)
            .peekable();
        if rules.peek().is_some() {
            writeln!(writer, "/* {label} */")?;
            for rule in rules {
                write_rule(writer, &rule.role, &rule.signature)?;
            }
        }
    }
    Ok(())
}

pub(super) fn export(catalog: &OverrideCatalog, limit: u64) -> Result<Vec<u8>, EngineError> {
    let mut writer = Output::new(limit);
    let result = write(&mut writer, catalog);
    writer.result(result)?;
    Ok(writer.finish())
}
