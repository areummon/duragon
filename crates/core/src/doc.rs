//! Helpers for building and reading TipTap/ProseMirror JSON documents.
use serde_json::{json, Value};

pub fn text_node(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

pub fn title(text: &str) -> Value {
    if text.is_empty() {
        json!({ "type": "title" })
    } else {
        json!({ "type": "title", "content": [text_node(text)] })
    }
}

pub fn paragraph(text: &str) -> Value {
    if text.is_empty() {
        json!({ "type": "paragraph" })
    } else {
        json!({ "type": "paragraph", "content": [text_node(text)] })
    }
}

pub fn blockquote(text: &str) -> Value {
    json!({ "type": "blockquote", "content": [paragraph(text)] })
}

pub fn doc(blocks: Vec<Value>) -> Value {
    json!({ "type": "doc", "content": blocks })
}

/// A textblock of the note. `heading` marks the title and section headings, which give a long note its shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub text: String,
    pub heading: bool,
    /// The file an image block shows, when its attrs name one.
    pub image: Option<ImageAttr>,
}

/// Which stored attachment an image block points at, as its attrs say it. Untrusted until `attachments::path` accepts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAttr {
    pub id: String,
    pub ext: String,
}

fn image_attr(n: &Value) -> Option<ImageAttr> {
    let attrs = n.get("attrs")?;
    let get = |k: &str| attrs.get(k).and_then(Value::as_str).map(str::to_string);
    Some(ImageAttr { id: get("id")?, ext: get("ext")? })
}

fn push_inline(n: &Value, out: &mut String) {
    if let Some(t) = n.get("text").and_then(Value::as_str) {
        out.push_str(t);
    }
    match n.get("type").and_then(Value::as_str) {
        Some("hardBreak") => out.push('\n'),
        Some("noteLink") => {
            if let Some(title) = n.get("attrs").and_then(|a| a.get("title")).and_then(Value::as_str) {
                out.push_str(title);
            }
        }
        _ => {}
    }
    for c in children(n) {
        push_inline(c, out);
    }
}

/// What an image block reads as in every text derivation. AI readers never see pixels, so this is how they learn
/// an image is there; the editor crate keeps an identical copy and the corpus tests hold them equal.
pub fn image_text(n: &Value) -> String {
    match n.get("attrs").and_then(|a| a.get("alt")).and_then(Value::as_str) {
        Some(alt) if !alt.is_empty() => format!("[image: {alt}]"),
        _ => "[image]".into(),
    }
}

/// Block text joined by newlines. The frontend derives `plain` the same way.
pub fn plain_text(doc: &Value) -> String {
    fn walk(n: &Value, out: &mut String, first: &mut bool) {
        let kind = n.get("type").and_then(Value::as_str);
        if kind == Some("image") {
            if !*first {
                out.push('\n');
            }
            *first = false;
            out.push_str(&image_text(n));
            return;
        }
        if matches!(kind, Some("title" | "paragraph" | "heading" | "codeBlock")) {
            if !*first {
                out.push('\n');
            }
            *first = false;
            push_inline(n, out);
        } else {
            for c in children(n) {
                walk(c, out, first);
            }
        }
    }
    let mut out = String::new();
    let mut first = true;
    walk(doc, &mut out, &mut first);
    out
}

/// The textblocks in reading order; a hard break inside one becomes a newline in its text.
pub fn blocks(doc: &Value) -> Vec<Block> {
    fn walk(n: &Value, out: &mut Vec<Block>) {
        let kind = n.get("type").and_then(Value::as_str);
        if kind == Some("image") {
            out.push(Block { text: image_text(n), heading: false, image: image_attr(n) });
            return;
        }
        if matches!(kind, Some("title" | "paragraph" | "heading" | "codeBlock")) {
            let mut text = String::new();
            push_inline(n, &mut text);
            out.push(Block { text, heading: matches!(kind, Some("title" | "heading")), image: None });
        } else {
            for c in children(n) {
                walk(c, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(doc, &mut out);
    out
}

pub fn children(n: &Value) -> &[Value] {
    n.get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The `(id, ext)` of every image block in reading order, repeats removed. Attrs are untrusted: resolve them through
/// `attachments::path`, which refuses anything that is not a hash and a known extension.
pub fn image_refs(doc: &Value) -> Vec<(String, String)> {
    fn walk(n: &Value, out: &mut Vec<(String, String)>) {
        if n.get("type").and_then(Value::as_str) == Some("image") {
            let attr = |k| n.get("attrs").and_then(|a| a.get(k)).and_then(Value::as_str);
            if let (Some(id), Some(ext)) = (attr("id"), attr("ext")) {
                let r = (id.to_string(), ext.to_string());
                if !out.contains(&r) {
                    out.push(r);
                }
            }
        }
        for c in children(n) {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(doc, &mut out);
    out
}

/// Deduplicated `attrs.id` values from all `noteLink` nodes in reading order.
pub fn linked_note_ids(doc: &Value) -> Vec<String> {
    fn walk(n: &Value, out: &mut Vec<String>) {
        if n.get("type").and_then(Value::as_str) == Some("noteLink") {
            if let Some(id) = n.get("attrs").and_then(|a| a.get("id")).and_then(Value::as_str) {
                if !id.is_empty() && !out.iter().any(|seen| seen == id) {
                    out.push(id.to_string());
                }
            }
        }
        for c in children(n) {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(doc, &mut out);
    out
}

/// Streaming extractor for deduplicated `attrs.id` values from `noteLink` nodes
/// without building a `serde_json::Value` DOM.
pub fn linked_note_ids_from_json(doc_json: &str) -> Result<Vec<String>, serde_json::Error> {
    use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

    struct IsNoteLink;
    impl<'de> Visitor<'de> for IsNoteLink {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a node type")
        }
        fn visit_str<E>(self, v: &str) -> Result<bool, E> {
            Ok(v == "noteLink")
        }
        fn visit_bool<E>(self, _: bool) -> Result<bool, E> { Ok(false) }
        fn visit_i64<E>(self, _: i64) -> Result<bool, E> { Ok(false) }
        fn visit_u64<E>(self, _: u64) -> Result<bool, E> { Ok(false) }
        fn visit_f64<E>(self, _: f64) -> Result<bool, E> { Ok(false) }
        fn visit_unit<E>(self) -> Result<bool, E> { Ok(false) }
        fn visit_none<E>(self) -> Result<bool, E> { Ok(false) }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(false)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(false)
        }
    }
    struct IsNoteLinkSeed;
    impl<'de> DeserializeSeed<'de> for IsNoteLinkSeed {
        type Value = bool;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
            d.deserialize_any(IsNoteLink)
        }
    }

    struct OptStr;
    impl<'de> Visitor<'de> for OptStr {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an optional string")
        }
        fn visit_str<E>(self, v: &str) -> Result<Option<String>, E> {
            Ok((!v.is_empty()).then(|| v.to_owned()))
        }
        fn visit_string<E>(self, v: String) -> Result<Option<String>, E> {
            Ok((!v.is_empty()).then_some(v))
        }
        fn visit_bool<E>(self, _: bool) -> Result<Option<String>, E> { Ok(None) }
        fn visit_i64<E>(self, _: i64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_u64<E>(self, _: u64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_f64<E>(self, _: f64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Option<String>, E> { Ok(None) }
        fn visit_none<E>(self) -> Result<Option<String>, E> { Ok(None) }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<String>, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<String>, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    struct OptStrSeed;
    impl<'de> DeserializeSeed<'de> for OptStrSeed {
        type Value = Option<String>;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Option<String>, D::Error> {
            d.deserialize_any(OptStr)
        }
    }

    enum AttrKey {
        Id,
        Other,
    }
    impl<'de> serde::Deserialize<'de> for AttrKey {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = AttrKey;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("attr key")
                }
                fn visit_str<E>(self, v: &str) -> Result<AttrKey, E> {
                    Ok(if v == "id" { AttrKey::Id } else { AttrKey::Other })
                }
            }
            d.deserialize_identifier(V)
        }
    }

    struct AttrsId;
    impl<'de> Visitor<'de> for AttrsId {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("attrs map")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<String>, A::Error> {
            let mut id = None;
            while let Some(k) = map.next_key::<AttrKey>()? {
                match k {
                    AttrKey::Id => id = map.next_value_seed(OptStrSeed)?,
                    AttrKey::Other => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(id)
        }
        fn visit_bool<E>(self, _: bool) -> Result<Option<String>, E> { Ok(None) }
        fn visit_i64<E>(self, _: i64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_u64<E>(self, _: u64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_f64<E>(self, _: f64) -> Result<Option<String>, E> { Ok(None) }
        fn visit_str<E>(self, _: &str) -> Result<Option<String>, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Option<String>, E> { Ok(None) }
        fn visit_none<E>(self) -> Result<Option<String>, E> { Ok(None) }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<String>, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    struct AttrsIdSeed;
    impl<'de> DeserializeSeed<'de> for AttrsIdSeed {
        type Value = Option<String>;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Option<String>, D::Error> {
            d.deserialize_any(AttrsId)
        }
    }

    enum NodeKey {
        Type,
        Attrs,
        Content,
        Other,
    }
    impl<'de> serde::Deserialize<'de> for NodeKey {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = NodeKey;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("node key")
                }
                fn visit_str<E>(self, v: &str) -> Result<NodeKey, E> {
                    Ok(match v {
                        "type" => NodeKey::Type,
                        "attrs" => NodeKey::Attrs,
                        "content" => NodeKey::Content,
                        _ => NodeKey::Other,
                    })
                }
            }
            d.deserialize_identifier(V)
        }
    }

    struct ContentSeq<'a>(&'a mut Vec<String>);
    impl<'de> DeserializeSeed<'de> for ContentSeq<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
            struct V<'a>(&'a mut Vec<String>);
            impl<'de> Visitor<'de> for V<'_> {
                type Value = ();
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("content array")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                    while seq.next_element_seed(NodeSeed(self.0))?.is_some() {}
                    Ok(())
                }
                fn visit_bool<E>(self, _: bool) -> Result<(), E> { Ok(()) }
                fn visit_i64<E>(self, _: i64) -> Result<(), E> { Ok(()) }
                fn visit_u64<E>(self, _: u64) -> Result<(), E> { Ok(()) }
                fn visit_f64<E>(self, _: f64) -> Result<(), E> { Ok(()) }
                fn visit_str<E>(self, _: &str) -> Result<(), E> { Ok(()) }
                fn visit_unit<E>(self) -> Result<(), E> { Ok(()) }
                fn visit_none<E>(self) -> Result<(), E> { Ok(()) }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(())
                }
            }
            d.deserialize_any(V(self.0))
        }
    }

    struct NodeSeed<'a>(&'a mut Vec<String>);
    impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
            struct V<'a>(&'a mut Vec<String>);
            impl<'de> Visitor<'de> for V<'_> {
                type Value = ();
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("document node")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                    let mut is_link = false;
                    let mut attrs_id: Option<String> = None;
                    while let Some(k) = map.next_key::<NodeKey>()? {
                        match k {
                            NodeKey::Type => is_link = map.next_value_seed(IsNoteLinkSeed)?,
                            NodeKey::Attrs => attrs_id = map.next_value_seed(AttrsIdSeed)?,
                            NodeKey::Content => map.next_value_seed(ContentSeq(self.0))?,
                            NodeKey::Other => {
                                map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    if is_link {
                        if let Some(id) = attrs_id {
                            if !self.0.iter().any(|seen| seen == &id) {
                                self.0.push(id);
                            }
                        }
                    }
                    Ok(())
                }
                fn visit_bool<E>(self, _: bool) -> Result<(), E> { Ok(()) }
                fn visit_i64<E>(self, _: i64) -> Result<(), E> { Ok(()) }
                fn visit_u64<E>(self, _: u64) -> Result<(), E> { Ok(()) }
                fn visit_f64<E>(self, _: f64) -> Result<(), E> { Ok(()) }
                fn visit_str<E>(self, _: &str) -> Result<(), E> { Ok(()) }
                fn visit_unit<E>(self) -> Result<(), E> { Ok(()) }
                fn visit_none<E>(self) -> Result<(), E> { Ok(()) }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(())
                }
            }
            d.deserialize_any(V(self.0))
        }
    }

    let mut out = Vec::new();
    let mut de = serde_json::Deserializer::from_str(doc_json);
    NodeSeed(&mut out).deserialize(&mut de)?;
    de.end()?;
    Ok(out)
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn an_image_reads_as_a_placeholder_block() {
        let d = doc(vec![
            title("T"),
            json!({"type": "image", "attrs": {"id": "a", "ext": "png", "alt": "a cat", "width": 1, "height": 1}}),
            json!({"type": "image", "attrs": {"id": "b", "ext": "png", "alt": "", "width": 1, "height": 1}}),
            paragraph("after"),
        ]);
        assert_eq!(plain_text(&d), "T\n[image: a cat]\n[image]\nafter");
        let b = blocks(&d);
        assert_eq!(b.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["T", "[image: a cat]", "[image]", "after"]);
        assert!(b.iter().all(|b| !b.heading || b.text == "T"));
    }
}
