//! Anki templates: `{{Field}}`, `{{cloze:Text}}`, `{{type:Field}}`, and
//! `{{#Field}}` sections.
#![expect(
    clippy::excessive_nesting,
    clippy::shadow_reuse,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::type_complexity,
    reason = "template parsing mirrors Anki's nested sections in one pass"
)]

use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Parsed template node. Anki templates are a tiny language, not general HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Field {
        key: String,
        filters: Vec<String>,
    },
    /// Anki's `{{type:Field}}` filter: the reviewer types this field instead of
    /// reading it.
    Typing {
        key: String,
        combining: bool,
        ignore_case: bool,
    },
    Conditional {
        key: String,
        negated: bool,
        children: Vec<Self>,
    },
}

/// Parses `{{Field}}`, `{{cloze:Text}}` and `{{#Field}}` sections.
#[must_use]
pub fn parse_template(template: &str) -> Vec<TemplateNode> {
    let mut roots = Vec::new();
    let mut stack: Vec<(String, bool, Vec<TemplateNode>)> = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) =
        template.get(cursor..).and_then(|rest| rest.find("{{"))
    {
        let start = cursor.saturating_add(relative);
        let text = template.get(cursor..start).unwrap_or("");
        if !text.is_empty() {
            push_node(
                &mut stack,
                &mut roots,
                TemplateNode::Text(text.to_owned()),
            );
        }
        let after = template.get(start.saturating_add(2)..).unwrap_or("");
        // Triple braces name a field the same way, with the extra brace on
        // each side consumed here rather than becoming part of the key.
        let triple = after.starts_with('{');
        let body = if triple {
            after.get(1..).unwrap_or("")
        } else {
            after
        };
        let Some(end) = body.find(if triple { "}}}" } else { "}}" }) else {
            push_node(
                &mut stack,
                &mut roots,
                TemplateNode::Text(
                    template.get(start..).unwrap_or("").to_owned(),
                ),
            );
            cursor = template.len();
            break;
        };
        let raw = body.get(..end).unwrap_or("").trim();
        cursor = start
            .saturating_add(2)
            .saturating_add(usize::from(triple))
            .saturating_add(end)
            .saturating_add(if triple { 3 } else { 2 });
        if let Some(key) = raw.strip_prefix('/') {
            if let Some((owner, negated, children)) = stack.pop() {
                if owner == key {
                    push_node(
                        &mut stack,
                        &mut roots,
                        conditional_node(owner, negated, children),
                    );
                } else {
                    push_node(
                        &mut stack,
                        &mut roots,
                        conditional_node(owner, negated, children),
                    );
                    if let Some((outer, outer_negated, outer_children)) =
                        stack.pop()
                    {
                        stack.push((outer, outer_negated, outer_children));
                    }
                }
            }
            continue;
        }
        if let Some(key) = raw.strip_prefix('#') {
            stack.push((key.to_owned(), false, Vec::new()));
            continue;
        }
        if let Some(key) = raw.strip_prefix('^') {
            stack.push((key.to_owned(), true, Vec::new()));
            continue;
        }
        if let Some(prompt) = typing_prompt(raw) {
            push_node(&mut stack, &mut roots, prompt);
            continue;
        }
        let (key, filters) = match raw.split_once(':') {
            Some((filter, field))
                if filter.trim().eq_ignore_ascii_case("cloze") =>
            {
                (field.trim().to_owned(), vec![String::from("cloze")])
            }
            _ => {
                let mut parts = raw.split(':');
                let first = parts.next().unwrap_or("").trim().to_owned();
                (first, parts.map(str::trim).map(str::to_owned).collect())
            }
        };
        push_node(&mut stack, &mut roots, TemplateNode::Field { key, filters });
    }
    if let Some(rest) = template.get(cursor..)
        && !rest.is_empty()
    {
        push_node(&mut stack, &mut roots, TemplateNode::Text(rest.to_owned()));
    }
    while let Some((key, negated, children)) = stack.pop() {
        push_node(
            &mut stack,
            &mut roots,
            conditional_node(key, negated, children),
        );
    }
    roots
}

fn push_node(
    stack: &mut [(String, bool, Vec<TemplateNode>)],
    roots: &mut Vec<TemplateNode>,
    node: TemplateNode,
) {
    if let Some((_, _, children)) = stack.last_mut() {
        children.push(node);
    } else {
        roots.push(node);
    }
}

const fn conditional_node(
    key: String,
    negated: bool,
    children: Vec<TemplateNode>,
) -> TemplateNode {
    TemplateNode::Conditional {
        key,
        negated,
        children,
    }
}

/// Parses Anki's `{{type:Field}}` filter, its `nc:` form included.
///
/// The cloze form keeps the old fallback: the cloze field itself, drawn as
/// cloze. Ranki does not extract a cloze answer to type.
fn typing_prompt(raw: &str) -> Option<TemplateNode> {
    let rest = raw.strip_prefix("type:")?;
    if let Some(key) = rest.strip_prefix("cloze:") {
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        return Some(TemplateNode::Field {
            key: key.to_owned(),
            filters: vec![String::from("cloze")],
        });
    }
    // Modifiers sit between `type:` and the field name. `nc:` drops
    // accents, `cm:` and `ci:` ignore case, and `ec:` asks for an exact
    // match, which is the default comparison. An unknown modifier still
    // names a field, so the prompt falls back to that field instead of
    // drawing an empty box.
    let mut segments = rest.rsplit(':');
    let key = segments.next().unwrap_or("").trim();
    if key.is_empty() {
        return None;
    }
    let modifiers = segments.collect::<Vec<_>>();
    Some(TemplateNode::Typing {
        key: key.to_owned(),
        combining: !modifiers.iter().any(|modifier| modifier.trim() == "nc"),
        ignore_case: modifiers
            .iter()
            .any(|modifier| matches!(modifier.trim(), "cm" | "ci")),
    })
}

/// Field names and values, parallel slices straight from the note.
#[derive(Clone, Copy, Debug)]
pub struct FieldValues<'a> {
    pub names: &'a [String],
    pub values: &'a [String],
}

impl<'a> FieldValues<'a> {
    #[must_use]
    pub const fn new(names: &'a [String], values: &'a [String]) -> Self {
        Self { names, values }
    }
}

/// Renders a template with field values, conditionals, and `FrontSide`
/// support, reporting the field a `{{type:Field}}` filter asks the reviewer to
/// type, if the side has one.
#[must_use]
pub fn render_template(
    template: &str,
    fields: FieldValues<'_>,
    front_side: &str,
) -> (String, Option<TypePrompt>) {
    let mut prompt = None;
    let text = render_nodes(
        &parsed_template(template),
        fields,
        front_side,
        &mut prompt,
    );
    (text, prompt)
}

/// The field a `{{type:Field}}` filter asks the reviewer to type.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "combining and ignore_case are independent type modifiers"
)]
pub struct TypePrompt {
    pub field: String,
    /// `{{type:nc:Field}}`: compare without accents.
    pub combining: bool,
    /// `{{type:cm:Field}}` and `{{type:ci:Field}}`: compare without case.
    pub ignore_case: bool,
}

const TEMPLATE_CACHE_LIMIT: usize = 128;

thread_local! {
    static TEMPLATES: RefCell<HashMap<String, Rc<[TemplateNode]>>> =
        RefCell::new(HashMap::new());
}

fn parsed_template(source: &str) -> Rc<[TemplateNode]> {
    TEMPLATES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(nodes) = cache.get(source) {
            return Rc::clone(nodes);
        }
        let nodes = Rc::from(parse_template(source));
        if cache.len() >= TEMPLATE_CACHE_LIMIT {
            cache.clear();
        }
        let _ = cache.insert(source.to_owned(), Rc::clone(&nodes));
        nodes
    })
}

fn render_nodes(
    nodes: &[TemplateNode],
    fields: FieldValues<'_>,
    front_side: &str,
    prompt: &mut Option<TypePrompt>,
) -> String {
    let mut output = String::new();
    for node in nodes {
        match node {
            TemplateNode::Text(text) => output.push_str(text),
            TemplateNode::Typing {
                key,
                combining,
                ignore_case,
            } => {
                // Anki draws the answer box, and the comparison, in the
                // filter's place; the side carries the prompt instead.
                if prompt.is_none() {
                    *prompt = Some(TypePrompt {
                        field: key.clone(),
                        combining: *combining,
                        ignore_case: *ignore_case,
                    });
                }
            }
            TemplateNode::Field { key, filters } => {
                if key.eq_ignore_ascii_case("FrontSide") {
                    output.push_str(front_side);
                } else if let Some(value) = resolve_field(fields, key, filters)
                {
                    output.push_str(value);
                }
            }
            TemplateNode::Conditional {
                key,
                negated,
                children,
            } => {
                let value = resolve_named(fields, key).unwrap_or("");
                let present = !value.trim().is_empty() && !is_empty_html(value);
                if present != *negated {
                    output.push_str(&render_nodes(
                        children, fields, front_side, prompt,
                    ));
                }
            }
        }
    }
    output
}

/// The value a field node draws. Filters such as `trim:`, `hint:`, and
/// `furigana:` put the filter name first and the field last, so when the
/// first segment names no field the last segment resolves it and the field
/// text shows instead of nothing. A `cloze:` segment keeps its old meaning.
fn resolve_field<'a>(
    fields: FieldValues<'a>,
    key: &str,
    filters: &[String],
) -> Option<&'a str> {
    // The cloze filter is normalized to the field key at parse time, so
    // it resolves first. Every other filter puts its name first, so the
    // last segment wins over a field that happens to share the filter
    // name, and the key is the fallback for field-first spellings.
    let is_cloze = filters.len() == 1
        && filters.first().is_some_and(|filter| filter == "cloze");
    if is_cloze {
        if let Some(value) = find_field(fields, key) {
            return Some(value);
        }
    } else if let Some(value) = filters
        .last()
        .and_then(|candidate| resolve_named(fields, candidate))
    {
        return Some(value);
    }
    if let Some(value) = key
        .strip_prefix("cloze:")
        .and_then(|field| find_field(fields, field))
    {
        return Some(value);
    }
    find_field(fields, key)
}

/// A colon separated name: the whole name first, then its last segment.
fn resolve_named<'a>(fields: FieldValues<'a>, key: &str) -> Option<&'a str> {
    find_field(fields, key)
        .or_else(|| {
            key.strip_prefix("cloze:")
                .and_then(|field| find_field(fields, field))
        })
        .or_else(|| {
            key.rsplit(':').next().and_then(|candidate| {
                if candidate == key {
                    None
                } else {
                    find_field(fields, candidate)
                }
            })
        })
}
#[must_use]
pub fn find_field<'a>(fields: FieldValues<'a>, key: &str) -> Option<&'a str> {
    fields
        .names
        .iter()
        .zip(fields.values.iter())
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

fn is_empty_html(value: &str) -> bool {
    strip_tags(value).trim().is_empty() && !has_media_ref(value)
}

fn has_media_ref(value: &str) -> bool {
    let image = value.split("<img").skip(1).any(|tail| {
        tail.split('>')
            .next()
            .is_some_and(|tag| tag.contains("src="))
    });
    let sound = value
        .split("[sound:")
        .skip(1)
        .any(|tail| tail.contains(']'));
    image || sound
}

/// Drops tags and `&nbsp;` for the emptiness check. A `<br>` break leaves a
/// space, so a field holding only breaks still reads as empty.
fn strip_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let Some(at) = rest.find('<') else {
            output.push_str(rest);
            break;
        };
        output.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        let Some(end) = tail.find('>') else {
            output.push_str(tail);
            break;
        };
        if tail
            .get(..=end)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("<br>"))
        {
            output.push(' ');
        }
        rest = tail.get(end.saturating_add(1)..).unwrap_or_default();
        // Script and style bodies are not field text, so a field holding
        // only those still reads as empty.
        for name in ["script", "style"] {
            if tail.get(..end).is_some_and(|tag| opens_element(tag, name)) {
                let close = format!("</{name}");
                rest = find_case_insensitive(rest, &close).map_or(
                    "",
                    |close_at| {
                        rest.get(close_at.saturating_add(close.len())..)
                            .unwrap_or_default()
                    },
                );
                rest = rest.find('>').map_or("", |close_end| {
                    rest.get(close_end.saturating_add(1)..).unwrap_or_default()
                });
                break;
            }
        }
    }
    output.replace("&nbsp;", " ")
}

fn opens_element(tag: &str, name: &str) -> bool {
    let prefix = format!("<{name}");
    if !tag
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(&prefix))
    {
        return false;
    }
    matches!(
        tag.get(prefix.len()..).and_then(|tail| tail.chars().next()),
        None | Some(' ' | '\t' | '\n' | '\r' | '/' | '>')
    )
}

fn find_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    haystack.char_indices().find_map(|(at, _)| {
        let window = haystack.get(at..at.saturating_add(needle.len()))?;
        window.eq_ignore_ascii_case(needle).then_some(at)
    })
}

#[cfg(test)]
mod tests {
    use super::{FieldValues, render_template};

    fn render(template: &str, names: &[&str], values: &[&str]) -> String {
        let names: Vec<String> =
            names.iter().map(|name| (*name).to_owned()).collect();
        let values: Vec<String> =
            values.iter().map(|value| (*value).to_owned()).collect();
        render_template(template, FieldValues::new(&names, &values), "").0
    }

    #[test]
    fn filtered_fields_show_the_field_text() {
        for template in [
            "{{trim:Front}}",
            "{{text:Front}}",
            "{{hint:Front}}",
            "{{furigana:Front}}",
            "{{tts en_US:Front}}",
            "{{{Front}}}",
        ] {
            assert_eq!(
                render(template, &["Front"], &["hello"]),
                "hello",
                "{template}"
            );
        }
    }

    #[test]
    fn typing_modifiers_name_the_field_to_type() {
        for template in [
            "{{type:Front}}",
            "{{type:ec:Front}}",
            "{{type:cm:Front}}",
            "{{type:nc:Front}}",
            "{{type:unknown:Front}}",
        ] {
            let names = ["Front".to_owned()];
            let values = ["hello".to_owned()];
            let (_, prompt) = render_template(
                template,
                FieldValues::new(&names, &values),
                "",
            );
            assert_eq!(
                prompt.as_ref().map(|prompt| prompt.field.as_str()),
                Some("Front"),
                "{template}"
            );
        }
    }
}
