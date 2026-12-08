use super::*;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Pantone {
    entries: Vec<(String, [u8; 3])>,
}
static PANTONE: LazyLock<BTreeMap<String, [u8; 3]>> = LazyLock::new(|| {
    serde_json::from_str::<Pantone>(include_str!("../../data/pantone.json"))
        .expect("audited Pantone data")
        .entries
        .into_iter()
        .collect()
});

// XML Schema double lexical space, including its special values.
// The engine's finite, safe numeric domain is checked separately after the cast.
fn xml_double(s: &str) -> Option<f64> {
    let s = s.trim_matches([' ', '\t', '\n', '\r']);
    match s {
        "NaN" => Some(f64::NAN),
        "INF" | "+INF" => Some(f64::INFINITY),
        "-INF" => Some(f64::NEG_INFINITY),
        _ if s
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E')) =>
        {
            s.parse().ok()
        }
        _ => None,
    }
}
pub(super) fn number(s: &str) -> Result<f64> {
    bounded(xml_double(s).ok_or_else(|| invalid("Expected a finite numeric property"))?)
}
fn bounded(n: f64) -> Result<f64> {
    if !n.is_finite() || n.abs() > MAX_SAFE_INTEGER as f64 {
        return Err(invalid("Property outside the finite safe numeric domain"));
    }
    Ok(n)
}
fn check_scaled(n: f64) -> Result<f64> {
    if n.abs() > MAX_SAFE_INTEGER as f64 {
        return Err(invalid("Scaled property outside safe numeric domain"));
    }
    Ok(n)
}
fn decimal(n: f64) -> String {
    if n == 0. { "0".into() } else { n.to_string() }
}
pub(super) fn length(v: &str, fixed: bool) -> Result<String> {
    if !fixed && matches!(v, "" | "NaN") {
        return Ok(String::new());
    }
    let (n, factor) = if fixed {
        let n = number(v.trim_end_matches(char::is_alphabetic))?;
        ((check_scaled(n * 1000.)? + 0.5).floor(), 1000.)
    } else {
        (check_scaled(number(v)? * 20.)?.trunc(), 20.)
    };
    Ok(format!("{}pt", decimal(n / factor)))
}
pub(super) fn percentage(v: &str) -> Result<Option<String>> {
    // The source gates this branch on castability, and treats -1 as unspecified.
    let Some(cast) = xml_double(v) else {
        return Ok(None);
    };
    let n = bounded(cast)?;
    if n == -1. {
        return Ok(None);
    }
    let mut formatted = format!("{:.5}", n * 0.01);
    while formatted.ends_with('0') && formatted.split_once('.').unwrap().1.len() > 2 {
        formatted.pop();
    }
    Ok(Some(formatted))
}
pub(super) fn tracking(v: &str) -> Result<String> {
    let value = number(v)? * 0.001;
    if value != 0. && !(0.000001..1_000_000.).contains(&value.abs()) {
        let sci = format!("{value:E}");
        let (mantissa, exponent) = sci.split_once('E').unwrap();
        let point = if mantissa.contains('.') { "" } else { ".0" };
        return Ok(format!("{mantissa}{point}E{exponent}em"));
    }
    let mut s = decimal(value);
    if let Some((prefix, decimals)) = s.split_once('.')
        && decimals.len() >= 2
    {
        s = format!("{prefix}.{}", &decimals[..2]);
    }
    if s == "0.00" {
        s = "0".into()
    }
    Ok(format!("{s}em"))
}
fn rgb(channels: [f64; 3], factor: f64) -> Result<String> {
    let mut out = String::from("#");
    for c in channels {
        let v = (255. - (255. - c) * factor + 0.5).floor();
        if !(0.0..=255.).contains(&v) {
            return Err(invalid("RGB tint outside byte range"));
        }
        use std::fmt::Write;
        write!(out, "{:02X}", v as u8).unwrap();
    }
    Ok(out)
}
fn color_value(ctx: &Context<'_>, i: usize, factor: f64, b: &mut Budget) -> Result<String> {
    let s = &ctx.source;
    let raw = s.attr(i, "ColorValue").unwrap_or("");
    let name = s.attr(i, "Name").unwrap_or("");
    b.charge(raw.len().saturating_add(name.len()).saturating_add(80))?;
    match s.attr(i, "Space") {
        Some("RGB") => {
            let a = channels::<3>(raw)?;
            rgb(a, factor)
        }
        Some("CMYK") => {
            let c = channels::<4>(raw)?;
            let mut values = Vec::with_capacity(4);
            for v in c {
                values.push(decimal(
                    check_scaled(v * 10000. * factor)?.trunc() / 1_000_000.,
                ))
            }
            Ok(format!("device-cmyk({})", values.join(",")))
        }
        _ => {
            if let Some(key) = name.strip_prefix("PANTONE ")
                && let Some(bytes) = PANTONE.get(key)
            {
                rgb(bytes.map(f64::from), factor)
            } else {
                Ok(raw.into())
            }
        }
    }
}
fn channels<const N: usize>(raw: &str) -> Result<[f64; N]> {
    let mut vals = raw.split_ascii_whitespace();
    let mut out = [0.; N];
    for v in &mut out {
        *v = number(
            vals.next()
                .ok_or_else(|| invalid("Missing color channel"))?,
        )?
    }
    if vals.next().is_some() {
        return Err(invalid("Excess color channels"));
    }
    Ok(out)
}
fn tint_key(key: &str) -> &'static str {
    match key {
        "idml2xml:StartRowFillColor" => "idml2xml:StartRowFillTint",
        "idml2xml:EndRowFillColor" => "idml2xml:EndRowFillTint",
        "css:border-top-color" => "border-top-tint",
        "css:border-right-color" => "border-right-tint",
        "css:border-bottom-color" => "border-bottom-tint",
        "css:border-left-color" => "border-left-tint",
        "hub:para-border-color" => "hub:para-border-tint",
        "hub:para-border-gap-color" => "hub:para-border-gap-tint",
        "hub:para-background-color" => "hub:para-background-tint",
        "css:border-color" => "border-tint",
        _ => "fill-value",
    }
}
pub(super) fn color(
    ctx: &Context<'_>,
    key: &str,
    v: &str,
    factor: f64,
    a: &mut properties::EmittedAttributes,
    b: &mut Budget,
) -> Result<()> {
    let s = &ctx.source;
    if v.starts_with("Gradient/") {
        if key != "css:background-color" {
            a.insert(key.into(), "?".into());
            return Ok(());
        }
        let mut stops = vec![];
        let mut kind = String::new();
        if let Some(&grad) = s.graphics.get(&("Gradient", v)) {
            let gradient_type = s.attr(grad, "Type").unwrap_or("");
            b.charge(gradient_type.len().saturating_mul(4))?;
            kind = gradient_type.to_lowercase();
            for &i in &s.children[grad] {
                b.charge(32)?;
                if s.name(i) == "GradientStop" {
                    stops.push((number(s.attr(i, "Location").unwrap_or("0"))?, i))
                }
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut colors = Vec::new();
        for (_, i) in stops {
            let mut emitted = properties::EmittedAttributes::default();
            let v = s.attr(i, "StopColor").unwrap_or("");
            if v.starts_with("Gradient/") {
                return Err(invalid("Gradient stop cannot reference another gradient"));
            }
            color(ctx, key, v, 1., &mut emitted, b)?;
            let mut stop = Attrs::new();
            emitted.overlay(&mut stop);
            if let Some(mut c) = stop.remove(key) {
                if let Some(t) = stop.get("fill-tint") {
                    c.push(' ');
                    c.push_str(t)
                }
                b.charge(c.len().saturating_mul(3) + 32)?;
                colors.push(c);
            }
        }
        a.insert(
            "css:background-image".into(),
            format!("{kind}-gradient({})", colors.join(", ")),
        );
    } else if v.starts_with("Color") || v.starts_with("StopColor") || v.starts_with("Tint") {
        let mut color_id = v;
        if v.starts_with("Tint") {
            let &i = s
                .graphics
                .get(&("Tint", v))
                .ok_or_else(|| invalid("Unresolved tint"))?;
            color_id = s.attr(i, "BaseColor").unwrap_or("");
            if let Some(t) = s.attr(i, "TintValue")
                && let Some(n) = percentage(t)?
            {
                let marker = tint_key(key);
                if marker == "fill-value" || t.trim().parse::<i64>().is_ok() {
                    a.insert(marker.into(), n.clone());
                }
                if matches!(
                    key,
                    "idml2xml:StartRowFillColor" | "idml2xml:EndRowFillColor"
                ) {
                    a.insert("fill-value".into(), n);
                }
            }
        }
        let c = s
            .graphics
            .get(&("Color", color_id))
            .map(|&i| color_value(ctx, i, factor, b))
            .transpose()?
            .unwrap_or_default();
        a.insert(key.into(), c);
    } else if v.starts_with("Swatch/None") || v == "n" {
        if key.starts_with("css:border-") && key != "css:border-color" {
            a.insert(key.into(), "transparent".into());
        } else {
            a.remove(key);
        }
    } else if v == "Text Color" {
        a.insert(format!("{key}-text-color"), "true".into());
    } else {
        a.insert(key.into(), "?".into());
    }
    Ok(())
}
pub(super) fn finish_colors(a: &mut Attrs, style: &Attrs) -> Result<()> {
    let attr = |k: &str| a.get(k).or_else(|| style.get(k));
    let mut updates = vec![];
    for key in [
        "css:color",
        "css:background-color",
        "css:border-color",
        "css:border-top-color",
        "css:border-right-color",
        "css:border-bottom-color",
        "css:border-left-color",
        "idml2xml:StartRowFillColor",
        "idml2xml:EndRowFillColor",
        "hub:para-border-color",
        "hub:para-border-gap-color",
        "hub:para-background-color",
    ] {
        let Some(value) = a.get(key) else { continue };
        let tk = tint_key(key);
        let t = if matches!(tk, "fill-value" | "border-tint") {
            attr("border-tint")
                .or_else(|| attr("fill-value"))
                .or_else(|| attr("fill-tint"))
        } else {
            attr(tk)
        };
        if let Some(hex) = value.strip_prefix('#')
            && hex.len() == 6
            && hex.bytes().all(|c| c.is_ascii_hexdigit())
        {
            let factor = t
                .and_then(|v| v.split_ascii_whitespace().next_back())
                .and_then(xml_double)
                .map(bounded)
                .transpose()?
                .unwrap_or(1.);
            let c = [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64);
            updates.push((key, rgb(c, factor)?));
        } else if let Some(rest) = value
            .strip_prefix("device-cmyk(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let factor = t
                .and_then(|v| v.split_ascii_whitespace().next())
                .map(number)
                .transpose()?
                .unwrap_or(1.);
            let c = rest
                .split(',')
                .map(|n| {
                    Ok(decimal(
                        check_scaled(number(n)? * if factor < 0. { 1. } else { factor } * 100000.)?
                            .trunc()
                            / 100000.,
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            updates.push((key, format!("device-cmyk({})", c.join(","))));
        }
    }
    for (k, v) in updates {
        a.insert(k.into(), v);
    }
    for k in ["css:border-top-color", "css:border-bottom-color"] {
        if a.remove(&format!("{k}-text-color")).is_some()
            && let Some(c) = a.get("css:color").cloned()
        {
            a.insert(k.into(), c);
        }
    }
    a.remove("css:text-decoration-color-text-color");
    Ok(())
}
pub(super) fn tint_attribute(k: &str) -> bool {
    matches!(
        k,
        "fill-tint"
            | "fill-value"
            | "border-tint"
            | "border-top-tint"
            | "border-left-tint"
            | "border-right-tint"
            | "border-bottom-tint"
            | "hub:para-border-tint"
            | "hub:para-border-gap-tint"
            | "hub:para-background-tint"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumes_grouped_tint_values_by_color_space() {
        let mut attrs = Attrs::from([
            ("fill-tint".into(), "0.25 0.50".into()),
            ("css:color".into(), "#000000".into()),
            ("css:background-color".into(), "device-cmyk(0,0,0,1)".into()),
        ]);
        finish_colors(&mut attrs, &Attrs::new()).unwrap();
        assert_eq!(attrs["css:color"], "#808080");
        assert_eq!(attrs["css:background-color"], "device-cmyk(0,0,0,0.25)");
    }
}
