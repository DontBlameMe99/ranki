use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::Entry;

use ranki_model::Id;
use ranki_model::StoreError;
use ranki_model::TagUsage;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;
use unicase::UniCase;
use unicode_normalization::UnicodeNormalization;

use crate::anki;
use crate::backend;
use crate::col::next_stamp;
use crate::col::update_col;
use crate::invalid;
use crate::records;

pub fn canonify(
    tags: &[String],
    conn: &Connection,
    usn: i32,
) -> Result<Vec<String>, StoreError> {
    let flat: Vec<String> = tags
        .iter()
        .flat_map(|entry| split_tags(entry).map(ToOwned::to_owned))
        .collect();
    let mut lists = canonify_lists([flat.as_slice()], conn, usn)?;
    Ok(lists.pop().unwrap_or_default())
}

pub fn canonify_batch(
    entries: &[String],
    conn: &Connection,
    usn: i32,
) -> Result<Vec<String>, StoreError> {
    let lists = entries
        .iter()
        .map(|entry| {
            split_tags(entry).map(ToOwned::to_owned).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let canonified =
        canonify_lists(lists.iter().map(Vec::as_slice), conn, usn)?;
    Ok(canonified
        .into_iter()
        .map(|names| names.join(" "))
        .collect())
}

fn canonify_lists<'a>(
    lists: impl IntoIterator<Item = &'a [String]>,
    conn: &Connection,
    usn: i32,
) -> Result<Vec<Vec<String>>, StoreError> {
    let mut registry = Registry::open(conn)?;
    let mut result = Vec::new();
    for list in lists {
        result.push(canonify_list(&mut registry, list, usn)?);
    }
    registry.flush()?;
    Ok(result)
}

fn canonify_list(
    registry: &mut Registry<'_>,
    list: &[String],
    usn: i32,
) -> Result<Vec<String>, StoreError> {
    let mut seen: HashSet<UniCase<String>> = HashSet::new();
    for part in list {
        let normalized = normalize_name(part);
        let name = registry
            .lookup(&normalized)
            .map_or_else(|| registry.adjust_case(&normalized), str::to_owned);
        if seen.insert(UniCase::new(name.clone())) {
            registry.register(&name, usn)?;
        }
    }
    let mut sorted: Vec<UniCase<String>> = seen.into_iter().collect();
    sorted.sort_unstable();
    Ok(sorted.into_iter().map(UniCase::into_inner).collect())
}

pub fn edit_note_tags(
    conn: &Connection,
    note_ids: &[Id],
    edit: &ranki_model::TagEdit,
) -> Result<usize, StoreError> {
    let add = &edit.add;
    let remove = &edit.remove;
    if add.is_empty() && remove.is_empty() {
        return Ok(0);
    }
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let context = TagEditContext { add, remove };
    let edits = collect_tag_edits(&transaction, note_ids, &context)?;
    if edits.is_empty() {
        return Ok(0);
    }
    let usn = update_col(&transaction, false)?;
    let canonified = canonify_lists(
        edits.iter().map(|(_, _, tags)| tags.as_slice()),
        &transaction,
        usn,
    )?;
    let mut update = transaction
        .prepare_cached(
            "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
        )
        .map_err(backend)?;
    let now = anki::now_ms()?;
    for ((id, modified, _), tags) in edits.iter().zip(canonified) {
        update
            .execute(params![
                anki::encode_tags(&tags),
                next_stamp(*modified, now),
                usn,
                id
            ])
            .map_err(backend)?;
    }
    drop(update);
    transaction.commit().map_err(backend)?;
    Ok(edits.len())
}

struct TagEditContext<'a> {
    add: &'a [String],
    remove: &'a [String],
}

impl TagEditContext<'_> {
    fn apply(
        &self,
        statement: &mut rusqlite::Statement<'_>,
        id: Id,
    ) -> Result<Option<NoteTags>, StoreError> {
        let stored: Option<(String, i64)> = statement
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(backend)?;
        let Some((encoded, modified)) = stored else {
            return Ok(None);
        };
        let mut tags = anki::decode_tags(&encoded);
        let before = tags.len();
        tags.retain(|tag| !self.remove.iter().any(|name| eq_tag(name, tag)));
        let removed = tags.len() != before;
        let added = add_missing_tags(&mut tags, self.add);
        if !removed && !added {
            return Ok(None);
        }
        Ok(Some((id, modified, tags)))
    }
}

fn add_missing_tags(tags: &mut Vec<String>, add: &[String]) -> bool {
    let mut edited = false;
    for name in add {
        if !tags.iter().any(|tag| eq_tag(tag, name)) {
            tags.push(name.clone());
            edited = true;
        }
    }
    edited
}

fn collect_tag_edits(
    conn: &Connection,
    note_ids: &[Id],
    context: &TagEditContext<'_>,
) -> Result<Vec<NoteTags>, StoreError> {
    let mut statement = conn
        .prepare("SELECT tags, mod FROM notes WHERE id = ?1")
        .map_err(backend)?;
    let mut seen_ids: HashSet<Id> = HashSet::with_capacity(note_ids.len());
    let mut edits: Vec<NoteTags> = Vec::new();
    for id in note_ids {
        if !seen_ids.insert(*id) {
            continue;
        }
        if let Some(edit) = context.apply(&mut statement, *id)? {
            edits.push(edit);
        }
    }
    Ok(edits)
}

pub fn registry_names(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let mut names = Registry::open(conn)?.names();
    names.sort_unstable();
    Ok(names)
}

fn for_each_note_tags(
    conn: &Connection,
    mut visit: impl FnMut(&str),
) -> Result<(), StoreError> {
    let mut statement =
        conn.prepare("SELECT tags FROM notes").map_err(backend)?;
    let mut rows = statement.query([]).map_err(backend)?;
    while let Some(row) = rows.next().map_err(backend)? {
        let encoded: String = row.get(0).map_err(backend)?;
        for tag in split_tags(&encoded) {
            visit(tag);
        }
    }
    Ok(())
}

pub fn all_from_registry(
    conn: &Connection,
    registry: &[String],
) -> Result<Vec<String>, StoreError> {
    let mut tags: HashSet<UniCase<String>> = HashSet::new();
    for name in registry {
        tags.insert(UniCase::new(name.clone()));
    }
    for_each_note_tags(conn, |tag| {
        tags.insert(UniCase::new(tag.to_owned()));
    })?;
    let mut sorted: Vec<UniCase<String>> = tags.into_iter().collect();
    sorted.sort_unstable();
    Ok(sorted.into_iter().map(UniCase::into_inner).collect())
}

pub fn counts(conn: &Connection) -> Result<Vec<TagUsage>, StoreError> {
    let mut counts: HashMap<UniCase<String>, TagUsage> = HashMap::new();
    for name in registry_names(conn)? {
        let _ = counts
            .insert(UniCase::new(name.clone()), TagUsage { name, notes: 0 });
    }
    for_each_note_tags(conn, |tag| {
        let usage =
            counts
                .entry(UniCase::new(tag.to_owned()))
                .or_insert_with(|| TagUsage {
                    name: tag.to_owned(),
                    notes: 0,
                });
        usage.notes = usage.notes.saturating_add(1);
    })?;
    let mut list: Vec<TagUsage> = counts.into_values().collect();
    list.sort_unstable_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
    });
    Ok(list)
}

pub fn unused(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let carried = carried_names(conn)?;
    let registry = Registry::open(conn)?;
    Ok(unused_names(&registry, &carried))
}

pub fn remove_unused(conn: &Connection) -> Result<usize, StoreError> {
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let carried = carried_names(&transaction)?;
    let mut registry = Registry::open(&transaction)?;
    let unused = unused_names(&registry, &carried);
    if unused.is_empty() {
        return Ok(0);
    }
    let _usn = update_col(&transaction, false)?;
    for name in &unused {
        registry.forget(name)?;
    }
    registry.flush()?;
    transaction.commit().map_err(backend)?;
    Ok(unused.len())
}

fn unused_names(
    registry: &Registry<'_>,
    carried: &HashSet<UniCase<String>>,
) -> Vec<String> {
    registry
        .names()
        .into_iter()
        .filter(|name| !carried.contains(&UniCase::new(name.clone())))
        .collect()
}

fn carried_names(
    conn: &Connection,
) -> Result<HashSet<UniCase<String>>, StoreError> {
    let mut carried = HashSet::new();
    for_each_note_tags(conn, |tag| {
        let mut name = Some(tag);
        while let Some(part) = name {
            let _ = carried.insert(UniCase::new(part.to_owned()));
            name = parent_name(part);
        }
    })?;
    Ok(carried)
}

pub fn rename(
    conn: &Connection,
    from: &str,
    to: &str,
) -> Result<usize, StoreError> {
    if from.trim().is_empty() || to.trim().is_empty() {
        return Err(invalid("a tag needs a name"));
    }
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let usn = update_col(&transaction, false)?;
    let has_tags = records::table_exists(&transaction, "tags")?;
    let collapsed_of = |name: &str| -> Result<Option<i64>, StoreError> {
        if !has_tags {
            return Ok(None);
        }
        let wanted = normalize_name(split_tags(name).next().unwrap_or(name));
        transaction
            .query_row(
                "SELECT collapsed FROM tags WHERE tag = ?1",
                [&wanted],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)
    };
    let target_before = collapsed_of(to)?;
    let source_before = collapsed_of(from)?;
    let target = canonify(&[to.to_owned()], &transaction, usn)?
        .into_iter()
        .next()
        .ok_or_else(|| invalid("a tag needs a name"))?;
    let changed =
        rewrite(&transaction, usn, |tag| rename_tag_name(tag, from, &target))?;
    retag_registry(
        &transaction,
        usn,
        &TagRetarget {
            roots: &[from],
            to: Some(&target),
        },
    )?;
    if has_tags
        && target_before.is_none()
        && let Some(collapsed) = source_before
    {
        transaction
            .execute(
                "UPDATE tags SET collapsed = ?2 WHERE tag = ?1",
                params![target, collapsed],
            )
            .map_err(backend)?;
    }
    transaction.commit().map_err(backend)?;
    Ok(changed)
}

pub fn remove(conn: &Connection, tag: &str) -> Result<usize, StoreError> {
    remove_many(conn, &[tag.to_owned()])
}

pub fn remove_many(
    conn: &Connection,
    tags: &[String],
) -> Result<usize, StoreError> {
    if tags.is_empty() {
        return Ok(0);
    }
    let roots = tags.iter().map(String::as_str).collect::<Vec<_>>();
    if roots.iter().any(|root| root.trim().is_empty()) {
        return Err(invalid("a tag needs a name"));
    }
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let usn = update_col(&transaction, false)?;
    let changed = rewrite(&transaction, usn, |existing| {
        roots
            .iter()
            .any(|root| under(existing, root).is_some())
            .then(String::new)
    })?;
    retag_registry(
        &transaction,
        usn,
        &TagRetarget {
            roots: &roots,
            to: None,
        },
    )?;
    transaction.commit().map_err(backend)?;
    Ok(changed)
}

pub fn register(conn: &Connection, tag: &str) -> Result<String, StoreError> {
    if tag.trim().is_empty() {
        return Err(invalid("a tag needs a name"));
    }
    let held = counts(conn)?;
    for part in split_tags(tag) {
        let name = normalize_name(part);
        if let Some(existing) = held.iter().find(|usage| {
            UniCase::new(usage.name.as_str()) == UniCase::new(name.as_str())
        }) {
            return Err(invalid(format!(
                "A tag named {} already exists",
                existing.name
            )));
        }
    }
    let usn = update_col(conn, false)?;
    canonify(&[tag.to_owned()], conn, usn)?
        .into_iter()
        .next()
        .ok_or_else(|| invalid("a tag needs a name"))
}

type NoteTags = (Id, i64, Vec<String>);

fn rewrite(
    conn: &Connection,
    usn: i32,
    map: impl Fn(&str) -> Option<String>,
) -> Result<usize, StoreError> {
    let mut statement = conn
        .prepare("SELECT id, tags, mod FROM notes")
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, Id>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(backend)?;
    let mut edits = Vec::new();
    for row in rows {
        let (id, encoded, modified) = row.map_err(backend)?;
        if let Some(reencoded) = rewrite_row(&encoded, &map) {
            edits.push((id, reencoded, modified));
        }
    }
    drop(statement);
    let mut update = conn
        .prepare_cached(
            "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
        )
        .map_err(backend)?;
    let now = anki::now_ms()?;
    let changed = edits.len();
    for (id, tags, modified) in edits {
        update
            .execute(params![tags, next_stamp(modified, now), usn, id])
            .map_err(backend)?;
    }
    Ok(changed)
}

fn rewrite_row(
    encoded: &str,
    map: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut replaced = Vec::new();
    let mut edited = false;
    for tag in anki::decode_tags(encoded) {
        let mapped = map(&tag);
        edited |= mapped.is_some();
        if let Some(name) = mapped {
            push_replacement(&mut replaced, name);
        } else {
            push_unique_tag(&mut replaced, tag);
        }
    }
    if !edited {
        return None;
    }
    replaced.sort_by_key(|tag| UniCase::new(tag.clone()));
    Some(anki::encode_tags(&replaced))
}

fn push_replacement(replaced: &mut Vec<String>, name: String) {
    if !name.is_empty() {
        push_unique_tag(replaced, name);
    }
}

fn push_unique_tag(replaced: &mut Vec<String>, tag: String) {
    if !replaced.iter().any(|kept| eq_tag(kept, &tag)) {
        replaced.push(tag);
    }
}

fn col_tag_map(conn: &Connection) -> Result<Map<String, Json>, StoreError> {
    let raw = conn
        .query_row("SELECT tags FROM col WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        })
        .map_err(backend)?;
    let parsed: Json = serde_json::from_str(&raw)
        .map_err(|error| invalid(error.to_string()))?;
    parsed
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("collection tags must be an object"))
}

pub struct TagRetarget<'a> {
    pub roots: &'a [&'a str],
    pub to: Option<&'a str>,
}

enum RetagAction {
    Remove,
    Rename(String),
}

fn retag_action(to: Option<&str>, rest: &str) -> RetagAction {
    to.map_or(RetagAction::Remove, |target| {
        RetagAction::Rename(compose_target(target, rest))
    })
}

fn retag_name(
    name: &str,
    roots: &[&str],
    to: Option<&str>,
) -> Option<RetagAction> {
    for root in roots {
        if let Some(rest) = under(name, root) {
            return Some(retag_action(to, rest));
        }
    }
    None
}

fn rename_tag_name(tag: &str, from: &str, target: &str) -> Option<String> {
    let rest = under(tag, from)?;
    Some(compose_target(target, rest))
}

fn retag_rename(action: RetagAction) -> Option<String> {
    match action {
        RetagAction::Rename(name) => Some(name),
        RetagAction::Remove => None,
    }
}

fn compose_target(target: &str, rest: &str) -> String {
    if rest.is_empty() {
        target.to_owned()
    } else {
        format!("{target}::{rest}")
    }
}

fn retag_registry_table(
    conn: &Connection,
    usn: i32,
    retarget: &TagRetarget<'_>,
) -> Result<(), StoreError> {
    let mut statement = conn
        .prepare("SELECT tag, collapsed FROM tags")
        .map_err(backend)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(backend)?;
    let mut edits = Vec::new();
    for row in rows {
        let (name, collapsed) = row.map_err(backend)?;
        if let Some(action) = retag_name(&name, retarget.roots, retarget.to) {
            edits.push((name, collapsed, action));
        }
    }
    drop(statement);
    for (old, collapsed, action) in edits {
        conn.execute("DELETE FROM tags WHERE tag = ?1", [&old])
            .map_err(backend)?;
        if let Some(name) = retag_rename(action) {
            conn.execute(
                "INSERT OR IGNORE INTO tags (tag, usn, collapsed) VALUES (?1, ?2, ?3)",
                params![name, usn, collapsed],
            )
            .map_err(backend)?;
            conn.execute(
                "UPDATE tags SET usn = ?2 WHERE tag = ?1",
                params![name, usn],
            )
            .map_err(backend)?;
        }
    }
    Ok(())
}

fn retag_registry_col(
    conn: &Connection,
    usn: i32,
    retarget: &TagRetarget<'_>,
) -> Result<(), StoreError> {
    let mut col_tags = col_tag_map(conn)?;
    let mut edits = Vec::new();
    for name in col_tags.keys() {
        if let Some(action) = retag_name(name, retarget.roots, retarget.to) {
            edits.push((name.clone(), action));
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    for (old, action) in edits {
        let _ = col_tags.remove(&old);
        if let Some(name) = retag_rename(action) {
            let _ = col_tags.insert(name, json!(usn));
        }
    }
    let encoded = serde_json::to_string(&col_tags)
        .map_err(|error| invalid(error.to_string()))?;
    conn.execute("UPDATE col SET tags = ?1 WHERE id = 1", [encoded])
        .map_err(backend)?;
    Ok(())
}

fn retag_registry(
    conn: &Connection,
    usn: i32,
    retarget: &TagRetarget<'_>,
) -> Result<(), StoreError> {
    if records::table_exists(conn, "tags")? {
        return retag_registry_table(conn, usn, retarget);
    }
    retag_registry_col(conn, usn, retarget)
}

fn eq_tag(left: &str, right: &str) -> bool {
    UniCase::new(left) == UniCase::new(right)
}

fn under<'a>(tag: &'a str, root: &str) -> Option<&'a str> {
    if eq_tag(tag, root) {
        return Some("");
    }
    let head_end = tag
        .char_indices()
        .nth(root.chars().count())
        .map_or(tag.len(), |(index, _)| index);
    let head = &tag[..head_end];
    if !eq_tag(head, root) {
        return None;
    }
    tag[head_end..].strip_prefix("::")
}

fn split_tags(tags: &str) -> impl Iterator<Item = &str> {
    tags.split([' ', '\u{3000}']).filter(|tag| !tag.is_empty())
}

fn normalize_name(name: &str) -> String {
    name.split("::")
        .map(normalize_component)
        .collect::<Vec<_>>()
        .join("::")
}

fn normalize_component(component: &str) -> String {
    let stripped: String = component
        .chars()
        .filter(|character| !invalid_char(*character))
        .collect();
    let mut without_invalid: String = stripped.nfc().collect();
    let trimmed = without_invalid.trim();
    if trimmed.is_empty() {
        String::from("blank")
    } else if trimmed.len() != without_invalid.len() {
        trimmed.to_owned()
    } else {
        without_invalid.shrink_to_fit();
        without_invalid
    }
}

const fn invalid_char(character: char) -> bool {
    character.is_ascii_control() || character == ' ' || character == '\u{3000}'
}

fn parent_name(name: &str) -> Option<&str> {
    name.rsplit_once("::").map(|(parent, _)| parent)
}

fn adjusted_case(name: &str, existing: &str) -> String {
    let parent_count = existing.matches("::").count().saturating_add(1);
    let remainder = name
        .split("::")
        .skip(parent_count)
        .collect::<Vec<_>>()
        .join("::");
    if remainder.is_empty() {
        existing.to_owned()
    } else {
        format!("{existing}::{remainder}")
    }
}

struct Registry<'a> {
    conn: &'a Connection,
    table: bool,
    col_tags: Option<Map<String, Json>>,
    names: HashMap<UniCase<String>, String>,
    dirty: bool,
}

impl<'a> Registry<'a> {
    fn open(conn: &'a Connection) -> Result<Self, StoreError> {
        if records::table_exists(conn, "tags")? {
            return open_table_registry(conn);
        }
        open_col_registry(conn)
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.names
            .get(&UniCase::new(name.to_owned()))
            .map(String::as_str)
    }

    fn adjust_case(&self, name: &str) -> String {
        find_existing_case(self, name).unwrap_or_else(|| name.to_owned())
    }

    fn register(&mut self, name: &str, usn: i32) -> Result<(), StoreError> {
        if self.lookup(name).is_none() {
            self.persist_new(name, usn)?;
        }
        remember_name(&mut self.names, name.to_owned());
        Ok(())
    }

    fn persist_new(&mut self, name: &str, usn: i32) -> Result<(), StoreError> {
        if self.table {
            self.insert_table_tag(name, usn)
        } else {
            self.insert_col_tag(name, usn);
            Ok(())
        }
    }

    fn insert_table_tag(&self, name: &str, usn: i32) -> Result<(), StoreError> {
        // Modern Anki declares tags WITHOUT ROWID, so this query cannot order by rowid.
        self.conn
            .execute(
                "INSERT OR IGNORE INTO tags (tag, usn, collapsed) VALUES (?1, ?2, 0)",
                params![name, usn],
            )
            .map_err(backend)?;
        Ok(())
    }

    fn insert_col_tag(&mut self, name: &str, usn: i32) {
        if let Some(tags) = self.col_tags.as_mut() {
            let _ = tags.insert(name.to_owned(), json!(usn));
            self.dirty = true;
        }
    }

    fn delete_col_tag(&mut self, name: &str) {
        if let Some(tags) = self.col_tags.as_mut() {
            let _ = tags.remove(name);
            self.dirty = true;
        }
    }

    fn forget(&mut self, name: &str) -> Result<(), StoreError> {
        if self.table {
            self.conn
                .execute("DELETE FROM tags WHERE tag = ?1", [name])
                .map_err(backend)?;
        } else {
            self.delete_col_tag(name);
        }
        let _ = self.names.remove(&UniCase::new(name.to_owned()));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StoreError> {
        if !self.dirty {
            return Ok(());
        }
        let Some(tags) = self.col_tags.as_ref() else {
            return Ok(());
        };
        let encoded = serde_json::to_string(tags)
            .map_err(|error| invalid(error.to_string()))?;
        self.conn
            .execute("UPDATE col SET tags = ?1 WHERE id = 1", [encoded])
            .map_err(backend)?;
        self.dirty = false;
        Ok(())
    }

    fn names(&self) -> Vec<String> {
        self.names.values().cloned().collect()
    }
}

fn remember_name(names: &mut HashMap<UniCase<String>, String>, name: String) {
    if let Entry::Vacant(entry) = names.entry(UniCase::new(name.clone())) {
        let _ = entry.insert(name);
    }
}

fn open_table_registry(conn: &Connection) -> Result<Registry<'_>, StoreError> {
    // Modern Anki declares tags WITHOUT ROWID, so this query cannot order by rowid.
    let mut statement =
        conn.prepare("SELECT tag FROM tags").map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?;
    let mut names = HashMap::new();
    for row in rows {
        let name = row.map_err(backend)?;
        remember_name(&mut names, name);
    }
    Ok(Registry {
        conn,
        table: true,
        col_tags: None,
        names,
        dirty: false,
    })
}

fn open_col_registry(conn: &Connection) -> Result<Registry<'_>, StoreError> {
    let col_tags = col_tag_map(conn)?;
    let mut names = HashMap::new();
    for name in col_tags.keys() {
        remember_name(&mut names, name.clone());
    }
    Ok(Registry {
        conn,
        table: false,
        col_tags: Some(col_tags),
        names,
        dirty: false,
    })
}

fn find_existing_case(registry: &Registry<'_>, name: &str) -> Option<String> {
    let mut parent = parent_name(name);
    while let Some(candidate) = parent {
        if let Some(existing) = registry.lookup(candidate) {
            return Some(adjusted_case(name, existing));
        }
        parent = parent_name(candidate);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::retag_registry;
    use rusqlite::Connection;

    fn row(conn: &Connection, tag: &str) -> (i64, i64) {
        conn.query_row(
            "SELECT usn, collapsed FROM tags WHERE tag = ?1",
            [tag],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("tag row")
    }

    #[test]
    fn renaming_a_tag_preserves_collapsed_and_stamps_usn() {
        let conn = Connection::open_in_memory().expect("database");
        conn.execute_batch(
            "CREATE TABLE tags (tag TEXT PRIMARY KEY, usn INTEGER NOT NULL, collapsed INTEGER NOT NULL);
             INSERT INTO tags VALUES ('verbs', 7, 1), ('spanish', 3, 0), ('food', 2, 0);",
        )
        .expect("seed");
        retag_registry(
            &conn,
            42,
            &super::TagRetarget {
                roots: &["verbs"],
                to: Some("grammar"),
            },
        )
        .expect("rename");
        assert_eq!(row(&conn, "grammar"), (42, 1));
        retag_registry(
            &conn,
            43,
            &super::TagRetarget {
                roots: &["grammar"],
                to: Some("spanish"),
            },
        )
        .expect("merge");
        assert_eq!(
            row(&conn, "spanish"),
            (43, 0),
            "merging keeps the target row and stamps the new usn"
        );
        assert_eq!(row(&conn, "food"), (2, 0), "other rows are untouched");
    }
}
