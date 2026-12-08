//! Portable equation decoding and conversion.
mod filters;
mod fontmaps;
mod mathml;
mod mathtools;
mod mtef;
mod tree;
use crate::*;
pub(crate) use mathtools::{
    native as native_mathtools, remove_declaration as remove_mathtools_declaration,
};
pub use mtef::decode_wmf_mtef;
pub(crate) use mtef::equation_comment;
use tree::{Namespace, Node, R};

pub fn convert_equation(
    input: EquationInput,
    fontmaps: &[FontMap],
    options: MathOptions,
) -> EngineResult<MathMlResult> {
    let source = input.source;
    let result = match input.content {
        EquationContent::EmbeddedWmf(bytes) => {
            convert_wmf(&bytes, fontmaps, &options, &input.limits, &source)
        }
        EquationContent::MathTools(xml) => mathtools::convert(&xml, &input.limits, &source),
    };
    located(result, &source)
}

/// The projection has positively identified this specific WMF comment in its native record.
pub(crate) fn convert_native_wmf(
    comment: &[u8],
    resource_len: usize,
    limits: &Limits,
    source: &SourceRef,
) -> EngineResult<MathMlResult> {
    let result = mtef::check_resource_size(resource_len, limits)
        .and_then(|()| convert_wmf(comment, &[], &MathOptions::default(), limits, source));
    located(result, source)
}
fn located(result: EngineResult<MathMlResult>, source: &SourceRef) -> EngineResult<MathMlResult> {
    result.map_err(|e| {
        let mut e = e.in_part(&source.part);
        e.set_locator(Some(source.locator));
        e
    })
}
fn convert_wmf(
    bytes: &[u8],
    fontmaps: &[FontMap],
    options: &MathOptions,
    limits: &Limits,
    source: &SourceRef,
) -> EngineResult<MathMlResult> {
    let mut snapshots = vec![];
    let mut remaining = limits.max_artifact_bytes.get();
    let mut capture = |stage, root: &Node, ns| -> R<()> {
        tree::check(root, limits)?;
        if options.snapshots.contains(&stage) {
            let xml = tree::serialize(root, ns, limits, remaining)?;
            remaining -= xml.len() as u64;
            snapshots.push(MathSnapshot { stage, xml });
        }
        Ok(())
    };
    let decoded = decode_wmf_mtef(bytes, limits)?;
    let mut root = tree::parse(&decoded, limits)?;
    capture(MathStage::MtefXml, &root, Namespace::Plain)?;
    root = mathml::color_range(root);
    fn number(n: &mut Node, next: &mut usize) {
        n.id = *next;
        *next += 1;
        for c in &mut n.kids {
            number(c, next)
        }
    }
    number(&mut root, &mut 0);
    capture(MathStage::ColorRange, &root, Namespace::Plain)?;
    let (mut math, messages) = mathml::project(&root, limits, options.debug)?;
    capture(MathStage::Xml2mml, &math, Namespace::Stage)?;
    let maps = fontmaps::Maps::new(fontmaps, limits)?;
    let mut fuel = filters::Fuel::new(limits);
    filters::map_fonts(&mut math, &maps, &mut fuel)?;
    capture(MathStage::MapFonts, &math, Namespace::Stage)?;
    filters::whitespace(&mut math, options, &mut fuel)?;
    capture(MathStage::HandleWhitespace, &math, Namespace::Stage)?;
    filters::operators(&mut math)?;
    capture(MathStage::OperatorElements, &math, Namespace::Stage)?;
    filters::combine(&mut math, &mut fuel)?;
    capture(MathStage::CombineElements, &math, Namespace::Stage)?;
    filters::split(&mut math, &mut fuel)?;
    capture(MathStage::SplitElements, &math, Namespace::Stage)?;
    filters::repair(&mut math, &mut fuel)?;
    capture(MathStage::RepairSubsup, &math, Namespace::Stage)?;
    filters::cleanup(&mut math)?;
    capture(MathStage::CleanUp, &math, Namespace::Clean)?;
    let display = if math.get("display") == "block" {
        MathDisplay::Block
    } else {
        MathDisplay::Inline
    };
    for (code, message) in &messages {
        let cost = 128usize
            .saturating_add(code.len())
            .saturating_add(message.len())
            .saturating_add(source.part.len());
        remaining = remaining.checked_sub(cost as u64).ok_or_else(tree::limit)?;
    }
    let mathml = tree::serialize(&math, Namespace::Public, limits, remaining)?;
    let mut result = OperationOutput::new(MathMlResult {
        mathml,
        source: source.clone(),
        display,
        snapshots,
    });
    for (code, message) in messages {
        result.diagnostics.push(Diagnostic {
            phase: "math".into(),
            code: code.into(),
            severity: Severity::Info,
            message,
            locator: Some(source.locator),
            part: Some(source.part.clone()),
        })
    }
    Ok(result)
}
