use std::collections::BTreeMap;
use xml::reader::{ParserConfig, XmlEvent};
type Attrs = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Open(String, Attrs),
    Close,
    Text(String),
    Comment(String),
    Pi(String, Option<String>),
}
fn events(bytes: &[u8], root: &str) -> Vec<Event> {
    let mut out = vec![];
    let mut stack = Vec::<String>::new();
    let mut metadata_depth = None;
    let mut math_depth = 0;
    let qualify = |q: &xml::name::OwnedName| {
        format!(
            "{{{}}}{}",
            q.namespace.as_deref().unwrap_or(""),
            q.local_name
        )
    };
    for e in ParserConfig::new()
        .ignore_comments(false)
        .create_reader(bytes)
    {
        match e.unwrap() {
            XmlEvent::StartElement {
                name,
                attributes,
                namespace,
            } => {
                if math_depth > 0
                    || name.namespace.as_deref() == Some("http://www.w3.org/1998/Math/MathML")
                {
                    math_depth += 1;
                }
                let mut attrs = Attrs::new();
                for a in attributes {
                    let q = qualify(&a.name);
                    if math_depth > 0
                        && let Some((prefix, _)) = a.value.split_once(':')
                        && let Some(uri) = namespace.get(prefix)
                    {
                        attrs.insert(format!("binding:{prefix}"), uri.into());
                    }
                    if math_depth > 0
                        && q == "{http://www.w3.org/2001/XMLSchema-instance}type"
                        && !a.value.contains(':')
                    {
                        attrs.insert("binding:".into(), namespace.get("").unwrap_or("").into());
                    }
                    let root_doc = stack.is_empty()
                        && (name.namespace.is_none() && name.local_name == "Document"
                            || name.namespace.as_deref() == Some("http://transpect.io/idml2xml")
                                && name.local_name == "doc");
                    let package_context = matches!(
                        stack.first().map(String::as_str),
                        Some("{}Document" | "{http://transpect.io/idml2xml}doc")
                    ) && (stack.len() == 1
                        || stack.len() == 2
                            && stack[1] == "{http://transpect.io/idml2xml}tags"
                            && name.local_name == "Tags")
                        && name.namespace.as_deref()
                            == Some("http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging");
                    let value = if q == "{http://www.w3.org/XML/1998/namespace}base"
                        && (root_doc || package_context)
                        && let Some(suffix) = a.value.strip_prefix(root)
                        && ((root_doc && suffix == "designmap.xml")
                            || package_context && package_part(&name.local_name, suffix))
                    {
                        format!("idml:/{suffix}")
                    } else {
                        a.value
                    };
                    attrs.insert(q, value);
                }
                let exact_path = stack.len() == 3
                    && matches!(
                        stack[0].as_str(),
                        "{http://docbook.org/ns/docbook}hub"
                            | "{http://docbook.org/ns/docbook}Body"
                    )
                    && stack[1] == db("info")
                    && stack[2] == db("keywordset")
                    && name.namespace.as_deref() == Some("http://docbook.org/ns/docbook")
                    && name.local_name == "keyword"
                    && metadata_depth == Some(3)
                    && attrs.get("{}role").is_some_and(|v| v == "source-dir-uri");
                if stack.len() == 2
                    && name.namespace.as_deref() == Some("http://docbook.org/ns/docbook")
                    && name.local_name == "keywordset"
                    && attrs.get("{}role").is_some_and(|v| v == "hub")
                {
                    metadata_depth = Some(3);
                }
                stack.push(if exact_path {
                    "#source-dir-uri".into()
                } else {
                    qualify(&name)
                });
                out.push(Event::Open(qualify(&name), attrs));
            }
            XmlEvent::EndElement { .. } => {
                if metadata_depth == Some(stack.len()) {
                    metadata_depth = None;
                }
                stack.pop();
                math_depth = usize::saturating_sub(math_depth, 1);
                out.push(Event::Close);
            }
            XmlEvent::Characters(v) | XmlEvent::Whitespace(v) | XmlEvent::CData(v) => {
                let text = if stack.last().is_some_and(|n| n == "#source-dir-uri") && v == root {
                    "idml:/".into()
                } else {
                    v
                };
                if let Some(Event::Text(old)) = out.last_mut() {
                    old.push_str(&text);
                } else {
                    out.push(Event::Text(text));
                }
            }
            XmlEvent::ProcessingInstruction { name, data } => out.push(Event::Pi(name, data)),
            XmlEvent::Comment(v) => out.push(Event::Comment(v)),
            _ => (),
        }
    }
    out
}

fn package_part(name: &str, relative: &str) -> bool {
    match name {
        "Graphic" | "Fonts" | "Styles" | "Preferences" => {
            relative == format!("Resources/{name}.xml")
        }
        "Tags" | "BackingStory" => relative == format!("XML/{name}.xml"),
        "Story" | "Spread" | "MasterSpread" => {
            let dir = if name == "Story" {
                "Stories".into()
            } else {
                format!("{name}s")
            };
            relative
                .strip_prefix(&(dir + "/"))
                .is_some_and(|v| !v.contains('/') && v.ends_with(".xml"))
        }
        _ => false,
    }
}

fn db(local: &str) -> String {
    format!("{{http://docbook.org/ns/docbook}}{local}")
}
fn attr(e: &Event, k: &str) -> Option<String> {
    if let Event::Open(_, a) = e {
        a.get(k).cloned()
    } else {
        None
    }
}
fn paragraph_containing<'a>(events: &'a [Event], needle: &str) -> &'a [Event] {
    let text = events
        .iter()
        .position(|e| matches!(e,Event::Text(s) if s.contains(needle)))
        .unwrap();
    let start = events[..text]
        .iter()
        .rposition(|e| matches!(e,Event::Open(q,_) if *q==db("para")))
        .unwrap();
    let mut depth = 0;
    for (i, e) in events[start..].iter().enumerate() {
        match e {
            Event::Open(..) => depth += 1,
            Event::Close => depth -= 1,
            _ => (),
        };
        if depth == 0 {
            return &events[start..=start + i];
        }
    }
    panic!("incomplete paragraph")
}

fn compare_first_endnote(actual: &[u8], reference: &[u8]) {
    let actual = events(actual, "idml:/");
    let expected = events(reference, "idml:/");
    let id = "{http://www.w3.org/XML/1998/namespace}id";
    for (all, count) in [(&actual, 1), (&expected, 2)] {
        assert_eq!(
            all.iter()
                .filter(|e| attr(e, id).as_deref() == Some("id_en-u1af"))
                .count(),
            count
        );
        assert_eq!(
            all.iter()
                .filter(|e| attr(e, id).as_deref() == Some("id_endnoteAnchor-u1ae")
                    && attr(e, "{}linkend").as_deref() == Some("id_en-u1af"))
                .count(),
            1
        );
    }
    let source = paragraph_containing(&expected, "First endnote");
    let target = paragraph_containing(&actual, "First endnote");
    assert_eq!(target, source, "complete first endnote receiver");
    let mut second = paragraph_containing(&expected, "Second block").to_vec();
    assert_eq!(second[1], source[1]);
    assert_eq!(second[2], Event::Close);
    second.drain(1..3);
    assert_eq!(paragraph_containing(&actual, "Second block"), second);
}

#[test]
fn review_rejects_authored_root_rewrites() {
    for xml in [
        r#"<hub xmlns="http://docbook.org/ns/docbook"><para><keyword role="source-dir-uri">ROOT</keyword></para></hub>"#,
        r#"<hub xmlns="http://docbook.org/ns/docbook"><info><keywordset role="other"><keyword role="source-dir-uri">ROOT</keyword></keywordset></info></hub>"#,
        r#"<foreign xmlns="urn:author" xml:base="ROOTStories/a.xml"/>"#,
        r#"<foreign xmlns="urn:author" srcpath="ROOTStories/a.xml?xpath=/x"/>"#,
    ] {
        assert_ne!(
            events(xml.replace("ROOT", "file:/work/").as_bytes(), "file:/work/"),
            events(xml.replace("ROOT", "idml:/").as_bytes(), "idml:/"),
            "{xml}"
        );
    }
}
#[test]
fn review_rejects_changed_default_qname_binding() {
    let xml = r#"<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:a="urn:annotation" xmlns="URN"><a:item xsi:type="Widget"/></m:math>"#;
    assert_ne!(
        events(xml.replace("URN", "urn:one").as_bytes(), "idml:/"),
        events(xml.replace("URN", "urn:two").as_bytes(), "idml:/")
    );
}
#[test]
fn review_rejects_restructured_first_endnote_receiver() {
    let prefix = r#"<hub xmlns="http://docbook.org/ns/docbook"><para><link xml:id="id_endnoteAnchor-u1ae" linkend="id_en-u1af">1</link></para><para><anchor xml:id="id_en-u1af"/><phrase role="hub:identifier"><link linkend="id_endnoteAnchor-u1ae">1</link></phrase>First endnote</para><para>"#;
    let end = "Second block</para></hub>";
    let reference = format!("{prefix}<anchor xml:id=\"id_en-u1af\"/>{end}");
    let changed = format!("{}{end}", prefix.replace("hub:identifier", "wrong"));
    assert!(
        std::panic::catch_unwind(|| compare_first_endnote(
            changed.as_bytes(),
            reference.as_bytes(),
        ))
        .is_err()
    );
}
