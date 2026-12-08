//! Private Pandoc node builders. A list item projects its full sequence of child blocks.
use crate::{EngineError, ListAnalysis, ListBlock, SafeInteger};
use serde_json::{Value, json};

pub(crate) fn list(
    analysis: &ListAnalysis,
    index: usize,
    paragraph: &mut impl FnMut(SafeInteger) -> Result<Vec<Value>, EngineError>,
) -> Result<Value, EngineError> {
    let node = &analysis.lists[index];
    let mut items = Vec::with_capacity(node.items.len());
    for item in &node.items {
        let mut blocks = vec![];
        for block in item {
            match *block {
                ListBlock::Paragraph(i) => blocks.extend(paragraph(i)?),
                ListBlock::List(i) => blocks.push(list(analysis, i.get() as usize, paragraph)?),
            }
        }
        items.push(Value::Array(blocks));
    }
    let (kind, content) = match node.attributes {
        None => ("BulletList", Value::Array(items)),
        Some(a) => (
            "OrderedList",
            Value::Array(vec![
                json!([a.start,{"t":a.style},{"t":a.delimiter}]),
                Value::Array(items),
            ]),
        ),
    };
    let mut out = serde_json::Map::new();
    out.insert("t".into(), Value::from(kind));
    out.insert("c".into(), content);
    Ok(Value::Object(out))
}

pub(crate) fn prose(text: &str) -> Vec<Value> {
    let mut inlines = vec![];
    for (i, word) in text.split(' ').enumerate() {
        if i != 0 {
            inlines.push(json!({"t":"Space"}));
        }
        if !word.is_empty() {
            inlines.push(json!({"t":"Str","c":word}));
        }
    }
    inlines
}
