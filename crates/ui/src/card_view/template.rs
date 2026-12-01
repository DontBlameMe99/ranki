//! Anki templates: `{{Field}}`, `{{cloze:Text}}`, and `{{#Field}}` sections.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::card_view::{markup::inline::strip_tags, media::media_refs};

/// Parsed template node. Anki templates are a tiny language, not general HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Field {
        key: String,
        filters: Vec<String>,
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
        let Some(after) = template.get(start.saturating_add(2)..) else {
            break;
        };
        let Some(end) = after.find("}}") else {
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
        let raw = after.get(..end).unwrap_or("").trim();
        cursor = start
            .saturating_add(2)
            .saturating_add(end)
            .saturating_add(2);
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

fn conditional_node(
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

/// Renders a template with field values, conditionals, and `FrontSide` support.
#[must_use]
pub fn render_template(
    template: &str,
    fields: FieldValues<'_>,
    front_side: &str,
) -> String {
    render_nodes(&parsed_template(template), fields, front_side)
}

/// Rewrites Anki's type-in-the-answer filter, `{{type:Field}}`, into a plain
/// field reference or nothing.
///
/// Ranki never takes a typed answer, so the question and its `FrontSide` drop
/// the filter instead of asking, and the answer side shows the field itself.
#[must_use]
pub fn resolve_typing(template: &str, show_field: bool) -> String {
    let mut output = String::with_capacity(template.len());
    let mut cursor = 0;
    while let Some(found) =
        template.get(cursor..).and_then(|rest| rest.find("{{"))
    {
        let open = cursor.saturating_add(found);
        let Some(body) = template.get(open.saturating_add(2)..) else {
            break;
        };
        let Some(end) = body.find("}}") else {
            break;
        };
        let close = open.saturating_add(2).saturating_add(end);
        let after = close.saturating_add(2);
        output.push_str(template.get(cursor..open).unwrap_or(""));
        match body
            .get(..end)
            .map(str::trim)
            .and_then(|inner| inner.strip_prefix("type:"))
        {
            Some(field) if show_field => {
                output.push_str("{{");
                output.push_str(field.trim());
                output.push_str("}}");
            }
            Some(_) => {}
            None => {
                output.push_str(template.get(open..after).unwrap_or(""));
            }
        }
        cursor = after;
    }
    output.push_str(template.get(cursor..).unwrap_or(""));
    output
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
) -> String {
    let mut output = String::new();
    for node in nodes {
        match node {
            TemplateNode::Text(text) => output.push_str(text),
            TemplateNode::Field { key, .. } => {
                if key.eq_ignore_ascii_case("FrontSide") {
                    output.push_str(front_side);
                } else if let Some(field) = key.strip_prefix("cloze:") {
                    if let Some(value) = find_field(fields, field) {
                        output.push_str(value);
                    }
                } else if let Some(value) = find_field(fields, key) {
                    output.push_str(value);
                }
            }
            TemplateNode::Conditional {
                key,
                negated,
                children,
            } => {
                let value = find_field(fields, key).unwrap_or("");
                let present = !value.trim().is_empty() && !is_empty_html(value);
                if present != *negated {
                    output
                        .push_str(&render_nodes(children, fields, front_side));
                }
            }
        }
    }
    output
}

fn find_field<'a>(fields: FieldValues<'a>, key: &str) -> Option<&'a str> {
    fields
        .names
        .iter()
        .zip(fields.values.iter())
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

fn is_empty_html(value: &str) -> bool {
    strip_tags(value).trim().is_empty() && media_refs(value).is_empty()
}

#[cfg(test)]
mod tests {
    use super::{FieldValues, render_template, resolve_typing};
    use crate::card_view::{fixtures::model, markup::blocks::card_blocks};

    #[test]
    fn a_typed_field_is_shown_or_hidden_by_side() {
        assert_eq!(
            resolve_typing("{{Front}}\n\n{{type:Back}}", false),
            "{{Front}}\n\n"
        );
        assert_eq!(
            resolve_typing("{{FrontSide}}\n\n{{type: Back }}", true),
            "{{FrontSide}}\n\n{{Back}}"
        );
        assert_eq!(
            resolve_typing("{{type:Back}}{{#Hint}}x{{/Hint}}", true),
            "{{Back}}{{#Hint}}x{{/Hint}}"
        );
    }

    #[test]
    fn conditionals_hide_empty_fields() {
        let model = model(
            &["Front", "Add Reverse", "Back"],
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            "{{Front}}",
            false,
        );
        let text = render_template(
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            FieldValues::new(
                &model.fields,
                &["One".to_owned(), String::new(), "Two".to_owned()],
            ),
            "",
        );
        assert_eq!(text, "One");
        let text = render_template(
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            FieldValues::new(
                &model.fields,
                &["One".to_owned(), "yes".to_owned(), "Two".to_owned()],
            ),
            "",
        );
        assert_eq!(text, "One + Two");
        let _ = card_blocks("plain");
    }
}
