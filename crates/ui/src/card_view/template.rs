//! Anki templates: `{{Field}}`, `{{cloze:Text}}`, `{{type:Field}}`, and
//! `{{#Field}}` sections.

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
    /// Anki's `{{type:Field}}` filter: the reviewer types this field instead of
    /// reading it.
    Typing {
        key: String,
        combining: bool,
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
    let (combining, key) = rest
        .strip_prefix("nc:")
        .map_or((true, rest), |key| (false, key));
    let key = key.trim();
    (!key.is_empty() && !key.contains(':')).then(|| TemplateNode::Typing {
        key: key.to_owned(),
        combining,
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
pub struct TypePrompt {
    pub field: String,
    /// `{{type:nc:Field}}`: compare without accents.
    pub combining: bool,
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
            TemplateNode::Typing { key, combining } => {
                // Anki draws the answer box, and the comparison, in the
                // filter's place; the side carries the prompt instead.
                if prompt.is_none() {
                    *prompt = Some(TypePrompt {
                        field: key.clone(),
                        combining: *combining,
                    });
                }
            }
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
                    output.push_str(&render_nodes(
                        children, fields, front_side, prompt,
                    ));
                }
            }
        }
    }
    output
}

pub(super) fn find_field<'a>(
    fields: FieldValues<'a>,
    key: &str,
) -> Option<&'a str> {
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
    use super::{FieldValues, TypePrompt, render_template};
    use crate::card_view::{fixtures::model, markup::blocks::card_blocks};

    #[test]
    fn a_typed_field_becomes_a_prompt_and_draws_nothing() {
        let model = model(&["Front", "Back"], "{{Front}}", "{{Front}}", false);
        let values = ["capital?".to_owned(), "Paris".to_owned()];
        let fields = FieldValues::new(&model.fields, &values);
        let (text, prompt) =
            render_template("{{Front}}\n\n{{type:Back}}", fields, "");
        assert_eq!(text, "capital?\n\n", "the answer stays hidden");
        assert_eq!(
            prompt,
            Some(TypePrompt {
                field: String::from("Back"),
                combining: true,
            })
        );
        let (text, prompt) = render_template(
            "{{FrontSide}}\n\n<hr id=answer>\n\n{{type: Back }}",
            fields,
            "capital?",
        );
        assert_eq!(
            text, "capital?\n\n<hr id=answer>\n\n",
            "the back keeps its template"
        );
        assert_eq!(
            prompt,
            Some(TypePrompt {
                field: String::from("Back"),
                combining: true,
            })
        );
    }

    #[test]
    fn a_prompt_inside_a_conditional_needs_the_conditional() {
        let model = model(&["Front", "Hint"], "{{Front}}", "{{Front}}", false);
        let blank = ["one".to_owned(), String::new()];
        let hidden = FieldValues::new(&model.fields, &blank);
        assert_eq!(
            render_template(
                "{{Front}}{{#Hint}}{{type:Hint}}{{/Hint}}",
                hidden,
                ""
            )
            .1,
            None
        );
        let filled = ["one".to_owned(), "two".to_owned()];
        let shown = FieldValues::new(&model.fields, &filled);
        assert_eq!(
            render_template(
                "{{Front}}{{#Hint}}{{type:Hint}}{{/Hint}}",
                shown,
                ""
            )
            .1,
            Some(TypePrompt {
                field: String::from("Hint"),
                combining: true,
            })
        );
    }

    #[test]
    fn the_nc_form_asks_for_no_accents_and_the_cloze_form_draws_the_field() {
        let model = model(&["Back"], "{{Back}}", "{{Back}}", true);
        let values = ["Paris".to_owned()];
        let fields = FieldValues::new(&model.fields, &values);
        assert_eq!(
            render_template("{{type:nc:Back}}", fields, "").1,
            Some(TypePrompt {
                field: String::from("Back"),
                combining: false,
            })
        );
        let (text, prompt) = render_template("{{type:cloze:Back}}", fields, "");
        assert_eq!(text, "Paris", "the cloze back keeps its field");
        assert_eq!(prompt, None);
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
        )
        .0;
        assert_eq!(text, "One");
        let text = render_template(
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            FieldValues::new(
                &model.fields,
                &["One".to_owned(), "yes".to_owned(), "Two".to_owned()],
            ),
            "",
        )
        .0;
        assert_eq!(text, "One + Two");
        let _ = card_blocks("plain");
    }
}
