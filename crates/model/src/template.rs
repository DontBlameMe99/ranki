use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Field {
        key: String,
        filters: Vec<String>,
    },
    Typing {
        key: String,
        modifiers: TypingModifiers,
    },
    Conditional {
        key: String,
        negated: bool,
        children: Vec<Self>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypingModifiers {
    #[default]
    Exact,
    IgnoreCase,
    StripAccents,
    StripAccentsIgnoreCase,
}

impl TypingModifiers {
    #[must_use]
    pub const fn combining(self) -> bool {
        matches!(self, Self::Exact | Self::IgnoreCase)
    }

    #[must_use]
    pub const fn ignore_case(self) -> bool {
        matches!(self, Self::IgnoreCase | Self::StripAccentsIgnoreCase)
    }

    const fn suppressing_marks(self) -> Self {
        match self {
            Self::Exact => Self::StripAccents,
            Self::IgnoreCase => Self::StripAccentsIgnoreCase,
            Self::StripAccents | Self::StripAccentsIgnoreCase => self,
        }
    }

    const fn ignoring_case(self) -> Self {
        match self {
            Self::Exact => Self::IgnoreCase,
            Self::StripAccents => Self::StripAccentsIgnoreCase,
            Self::IgnoreCase | Self::StripAccentsIgnoreCase => self,
        }
    }

    fn from_modifiers<'a>(
        modifiers: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut state = Self::Exact;
        for modifier in modifiers {
            state = match modifier.trim() {
                "nc" => state.suppressing_marks(),
                "cm" | "ci" => state.ignoring_case(),
                _ => state,
            };
        }
        state
    }
}

struct ConditionalFrame {
    key: String,
    negated: bool,
    children: Vec<TemplateNode>,
}

struct TemplateParser<'a> {
    source: &'a str,
    cursor: usize,
    roots: Vec<TemplateNode>,
    stack: Vec<ConditionalFrame>,
}

#[must_use]
pub fn parse_template(template: &str) -> Vec<TemplateNode> {
    let mut parser = TemplateParser {
        source: template,
        cursor: 0,
        roots: Vec::new(),
        stack: Vec::new(),
    };
    while parser_step(&mut parser) {}
    finish_parser(&mut parser);
    parser.roots
}

fn parser_step(state: &mut TemplateParser<'_>) -> bool {
    let Some(start) = next_open(state) else {
        let cursor = state.cursor;
        let end = state.source.len();
        push_text(state, cursor, end);
        return false;
    };
    let cursor = state.cursor;
    push_text(state, cursor, start);
    let Some(next) = parse_tag(state, start) else {
        let end = state.source.len();
        push_text(state, start, end);
        state.cursor = end;
        return false;
    };
    state.cursor = next;
    true
}

fn next_open(state: &TemplateParser<'_>) -> Option<usize> {
    state
        .source
        .get(state.cursor..)?
        .find("{{")
        .map(|relative| state.cursor.saturating_add(relative))
}

fn push_text(state: &mut TemplateParser<'_>, from: usize, to: usize) {
    if let Some(text) = state.source.get(from..to)
        && !text.is_empty()
    {
        push_node(state, TemplateNode::Text(text.to_owned()));
    }
}

fn parse_tag(state: &mut TemplateParser<'_>, start: usize) -> Option<usize> {
    let after = state.source.get(start.saturating_add(2)..)?;
    let triple = after.starts_with('{');
    let body = if triple {
        after.get(1..).unwrap_or("")
    } else {
        after
    };
    let closer = if triple { "}}}" } else { "}}" };
    let end = body.find(closer)?;
    let raw = body.get(..end).unwrap_or("").trim();
    let cursor = start
        .saturating_add(2)
        .saturating_add(usize::from(triple))
        .saturating_add(end)
        .saturating_add(closer.len());
    handle_tag(state, raw);
    Some(cursor)
}

fn handle_tag(state: &mut TemplateParser<'_>, raw: &str) {
    if raw.starts_with('/') {
        close_conditional(state);
        return;
    }
    if let Some(key) = raw.strip_prefix('#') {
        open_conditional(state, key, false);
        return;
    }
    if let Some(key) = raw.strip_prefix('^') {
        open_conditional(state, key, true);
        return;
    }
    if let Some(prompt) = typing_prompt(raw) {
        push_node(state, prompt);
        return;
    }
    push_node(state, field_node(raw));
}

fn open_conditional(state: &mut TemplateParser<'_>, key: &str, negated: bool) {
    state.stack.push(ConditionalFrame {
        key: key.to_owned(),
        negated,
        children: Vec::new(),
    });
}

fn close_conditional(state: &mut TemplateParser<'_>) {
    if let Some(frame) = state.stack.pop() {
        let node = conditional_node(frame.key, frame.negated, frame.children);
        push_node(state, node);
    }
}

fn finish_parser(state: &mut TemplateParser<'_>) {
    while let Some(frame) = state.stack.pop() {
        let node = conditional_node(frame.key, frame.negated, frame.children);
        push_node(state, node);
    }
}

fn push_node(state: &mut TemplateParser<'_>, node: TemplateNode) {
    if let Some(frame) = state.stack.last_mut() {
        frame.children.push(node);
    } else {
        state.roots.push(node);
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

fn typing_prompt(raw: &str) -> Option<TemplateNode> {
    let rest = raw.strip_prefix("type:")?;
    if let Some(cloze_field) = rest.strip_prefix("cloze:") {
        let field = cloze_field.trim();
        if field.is_empty() {
            return None;
        }
        return Some(TemplateNode::Field {
            key: field.to_owned(),
            filters: vec![String::from("cloze")],
        });
    }
    // Modifiers sit between type: and the field: nc drops accents, cm and ci ignore case, ec is exact (the default).
    // An unknown modifier still names a field, so the prompt falls back to it instead of drawing an empty box.
    let mut segments = rest.rsplit(':');
    let key = segments.next().unwrap_or("").trim();
    if key.is_empty() {
        return None;
    }
    let modifiers = TypingModifiers::from_modifiers(segments);
    Some(TemplateNode::Typing {
        key: key.to_owned(),
        modifiers,
    })
}

fn field_node(raw: &str) -> TemplateNode {
    if let Some((filter, field)) = raw.split_once(':')
        && filter.trim().eq_ignore_ascii_case("cloze")
    {
        return TemplateNode::Field {
            key: field.trim().to_owned(),
            filters: vec![String::from("cloze")],
        };
    }
    let mut parts = raw.split(':');
    let key = parts.next().unwrap_or("").trim().to_owned();
    let filters = parts.map(|part| part.trim().to_owned()).collect();
    TemplateNode::Field { key, filters }
}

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

#[must_use]
pub fn render_template(
    template: &str,
    fields: FieldValues<'_>,
    front_side: &str,
) -> (String, Option<TypePrompt>) {
    let mut render = Render {
        fields,
        front_side,
        prompt: None,
        output: String::new(),
    };
    let nodes = parsed_template(template);
    render.render_nodes(&nodes);
    (render.output, render.prompt)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypePrompt {
    pub field: String,
    pub modifiers: TypingModifiers,
}

impl TypePrompt {
    #[must_use]
    pub const fn combining(&self) -> bool {
        self.modifiers.combining()
    }

    #[must_use]
    pub const fn ignore_case(&self) -> bool {
        self.modifiers.ignore_case()
    }
}

struct Render<'a> {
    fields: FieldValues<'a>,
    front_side: &'a str,
    prompt: Option<TypePrompt>,
    output: String,
}

impl Render<'_> {
    fn render_nodes(&mut self, nodes: &[TemplateNode]) {
        for node in nodes {
            render_node(self, node);
        }
    }

    fn record_prompt(&mut self, key: &str, modifiers: TypingModifiers) {
        if self.prompt.is_none() {
            self.prompt = Some(TypePrompt {
                field: key.to_owned(),
                modifiers,
            });
        }
    }

    fn render_field(&mut self, key: &str, filters: &[String]) {
        let front = self.front_side;
        if key.eq_ignore_ascii_case("FrontSide") {
            self.output.push_str(front);
            return;
        }
        if let Some(value) = resolve_field(self.fields, key, filters) {
            self.output.push_str(value);
        }
    }

    fn condition_holds(&self, key: &str, negated: bool) -> bool {
        let value = resolve_named(self.fields, key).unwrap_or("");
        let present = !value.trim().is_empty() && !is_empty_html(value);
        present != negated
    }
}

fn render_node(render: &mut Render<'_>, node: &TemplateNode) {
    match node {
        TemplateNode::Text(text) => render.output.push_str(text),
        TemplateNode::Typing { key, modifiers } => {
            render.record_prompt(key, *modifiers);
        }
        TemplateNode::Field { key, filters } => {
            render.render_field(key, filters);
        }
        TemplateNode::Conditional {
            key,
            negated,
            children,
        } => {
            if render.condition_holds(key, *negated) {
                render.render_nodes(children);
            }
        }
    }
}

const TEMPLATE_CACHE_LIMIT: usize = 128;

#[derive(Default)]
struct TemplateCache {
    entries: HashMap<String, Rc<[TemplateNode]>>,
}

impl TemplateCache {
    fn get(&self, source: &str) -> Option<Rc<[TemplateNode]>> {
        self.entries.get(source).map(Rc::clone)
    }

    fn insert(&mut self, source: &str, nodes: Rc<[TemplateNode]>) {
        if self.entries.len() >= TEMPLATE_CACHE_LIMIT {
            self.entries.clear();
        }
        let _ = self.entries.insert(source.to_owned(), nodes);
    }
}

thread_local! {
    static TEMPLATES: RefCell<TemplateCache> =
        RefCell::new(TemplateCache::default());
}

fn parsed_template(source: &str) -> Rc<[TemplateNode]> {
    TEMPLATES.with(|slot| {
        let mut cache = slot.borrow_mut();
        if let Some(nodes) = cache.get(source) {
            return nodes;
        }
        let nodes = Rc::from(parse_template(source));
        cache.insert(source, Rc::clone(&nodes));
        nodes
    })
}

fn resolve_field<'a>(
    fields: FieldValues<'a>,
    key: &str,
    filters: &[String],
) -> Option<&'a str> {
    // The cloze filter is normalized to its field key at parse time, so it resolves first; for other filters the last segment wins.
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

fn resolve_named<'a>(fields: FieldValues<'a>, key: &str) -> Option<&'a str> {
    if let Some(value) = find_field(fields, key) {
        return Some(value);
    }
    if let Some(value) = key
        .strip_prefix("cloze:")
        .and_then(|field| find_field(fields, field))
    {
        return Some(value);
    }
    let candidate = key.rsplit(':').next()?;
    if candidate == key {
        return None;
    }
    find_field(fields, candidate)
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

fn strip_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(at) = rest.find('<') {
        output.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        let Some(end) = tail.find('>') else {
            output.push_str(tail);
            return output.replace("&nbsp;", " ");
        };
        if tail
            .get(..=end)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("<br>"))
        {
            output.push(' ');
        }
        rest = skip_tag(tail, end);
    }
    output.push_str(rest);
    output.replace("&nbsp;", " ")
}

fn skip_tag(tail: &str, end: usize) -> &str {
    let mut rest = tail.get(end.saturating_add(1)..).unwrap_or_default();
    for name in ["script", "style"] {
        if tail.get(..end).is_some_and(|tag| opens_element(tag, name)) {
            let close = format!("</{name}");
            rest = rest_after_close(rest, &close);
            break;
        }
    }
    rest
}

fn rest_after_close<'a>(rest: &'a str, close: &str) -> &'a str {
    let Some(close_at) = find_case_insensitive(rest, close) else {
        return "";
    };
    let after_close = rest
        .get(close_at.saturating_add(close.len())..)
        .unwrap_or_default();
    let Some(close_end) = after_close.find('>') else {
        return "";
    };
    after_close
        .get(close_end.saturating_add(1)..)
        .unwrap_or_default()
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
        let name_list: Vec<String> =
            names.iter().map(|name| (*name).to_owned()).collect();
        let value_list: Vec<String> =
            values.iter().map(|value| (*value).to_owned()).collect();
        render_template(template, FieldValues::new(&name_list, &value_list), "")
            .0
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
                prompt.as_ref().map(|entry| entry.field.as_str()),
                Some("Front"),
                "{template}"
            );
        }
    }
}
