//! Anki-style tag canonification and registration.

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

/// Canonicalizes note tags and registers any new names in the collection.
///
/// # Errors
///
/// Returns an error when the tag registry cannot be read or written.
pub fn canonify(
    tags: &[String],
    conn: &Connection,
    usn: i32,
) -> Result<Vec<String>, StoreError> {
    let mut registry = Registry::open(conn)?;
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    for entry in tags {
        for part in split_tags(entry) {
            let normalized = normalize_name(part);
            let name = registry.lookup(&normalized).map_or_else(
                || registry.adjust_case(&normalized),
                str::to_owned,
            );
            if seen.insert(UniCase::new(name.clone())) {
                registry.register(&name, usn)?;
                result.push(name);
            }
        }
    }

    let mut sorted: Vec<UniCase<String>> =
        result.into_iter().map(UniCase::new).collect();
    sorted.sort_unstable();
    let canonified: Vec<String> =
        sorted.into_iter().map(UniCase::into_inner).collect();
    registry.flush()?;
    Ok(canonified)
}

/// Canonifies several tag fields in one pass over the tag registry.
///
/// Each entry is a raw, space-separated tags field. The matching result is
/// canonified and sorted, so callers can pair results with their inputs.
/// Names registered earlier in the batch are visible to later case
/// adjustments.
///
/// # Errors
///
/// Returns an error when the tag registry cannot be read or written.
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

/// Canonifies each tag list, returning its names sorted.
fn canonify_lists<'a>(
    lists: impl IntoIterator<Item = &'a [String]>,
    conn: &Connection,
    usn: i32,
) -> Result<Vec<Vec<String>>, StoreError> {
    let mut registry = Registry::open(conn)?;
    let mut result = Vec::new();
    for list in lists {
        let mut seen: HashSet<UniCase<String>> = HashSet::new();
        for part in list {
            let normalized = normalize_name(part);
            let name = registry.lookup(&normalized).map_or_else(
                || registry.adjust_case(&normalized),
                str::to_owned,
            );
            if seen.insert(UniCase::new(name.clone())) {
                registry.register(&name, usn)?;
            }
        }
        let mut sorted: Vec<UniCase<String>> = seen.into_iter().collect();
        sorted.sort_unstable();
        result.push(
            sorted
                .into_iter()
                .map(UniCase::into_inner)
                .collect::<Vec<_>>(),
        );
    }
    registry.flush()?;
    Ok(result)
}

/// Adds and removes tags on notes, leaving their cards where they are.
///
/// Names are matched without case and canonified before they are stored, so a
/// tag already in the registry keeps its stored spelling. Returns the number of
/// notes whose tags changed. Nothing is written when no note changes.
///
/// # Errors
///
/// Returns an error when a note or the tag registry cannot be read or written.
#[expect(
    clippy::too_many_arguments,
    reason = "a tag edit names the notes, the tags to add and the tags to drop"
)]
pub fn edit_note_tags(
    conn: &Connection,
    note_ids: &[Id],
    add: &[String],
    remove: &[String],
) -> Result<usize, StoreError> {
    if add.is_empty() && remove.is_empty() {
        return Ok(0);
    }
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let mut edits: Vec<NoteTags> = Vec::new();
    {
        let mut statement = transaction
            .prepare("SELECT tags, mod FROM notes WHERE id = ?1")
            .map_err(backend)?;
        let mut seen_ids: HashSet<Id> = HashSet::with_capacity(note_ids.len());
        for id in note_ids {
            if !seen_ids.insert(*id) {
                continue;
            }
            let stored: Option<(String, i64)> = statement
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
                .map_err(backend)?;
            let Some((encoded, modified)) = stored else {
                continue;
            };
            let mut tags = anki::decode_tags(&encoded);
            let before = tags.len();
            tags.retain(|tag| {
                !remove.iter().any(|name| name.eq_ignore_ascii_case(tag))
            });
            let mut edited = tags.len() != before;
            for name in add {
                if !tags.iter().any(|tag| tag.eq_ignore_ascii_case(name)) {
                    tags.push(name.clone());
                    edited = true;
                }
            }
            if edited {
                edits.push((*id, modified, tags));
            }
        }
    }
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

/// Returns the registered tag names in a stable order.
///
/// # Errors
///
/// Returns an error when the tag registry cannot be read.
pub fn registry_names(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let mut names = Registry::open(conn)?.names();
    names.sort_unstable();
    Ok(names)
}

/// Returns the registered tags and tags found only on notes.
///
/// # Errors
///
/// Returns an error when the notes cannot be read.
pub fn all_from_registry(
    conn: &Connection,
    registry: &[String],
) -> Result<Vec<String>, StoreError> {
    let mut tags: HashSet<UniCase<String>> = HashSet::new();
    for name in registry {
        tags.insert(UniCase::new(name.clone()));
    }
    let mut statement =
        conn.prepare("SELECT tags FROM notes").map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?;
    for row in rows {
        let encoded = row.map_err(backend)?;
        for tag in split_tags(&encoded) {
            tags.insert(UniCase::new(tag.to_owned()));
        }
    }
    let mut sorted: Vec<UniCase<String>> = tags.into_iter().collect();
    sorted.sort_unstable();
    Ok(sorted.into_iter().map(UniCase::into_inner).collect())
}

/// Every tag with the number of notes carrying it.
///
/// # Errors
/// Returns an error when the notes or the tag registry cannot be read.
pub fn counts(conn: &Connection) -> Result<Vec<TagUsage>, StoreError> {
    let mut counts: HashMap<UniCase<String>, TagUsage> = HashMap::new();
    for name in registry_names(conn)? {
        let _ = counts
            .insert(UniCase::new(name.clone()), TagUsage { name, notes: 0 });
    }
    let mut statement =
        conn.prepare("SELECT tags FROM notes").map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?;
    for row in rows {
        let encoded = row.map_err(backend)?;
        for tag in split_tags(&encoded) {
            let usage = counts
                .entry(UniCase::new(tag.to_owned()))
                .or_insert_with(|| TagUsage {
                    name: tag.to_owned(),
                    notes: 0,
                });
            usage.notes = usage.notes.saturating_add(1);
        }
    }
    drop(statement);
    let mut list: Vec<TagUsage> = counts.into_values().collect();
    list.sort_unstable_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
    });
    Ok(list)
}

/// Every registered tag that no note carries.
///
/// A tag stays while a note carries it, and a parent stays while a note
/// carries a tag under it, since dropping the parent would take the children
/// with it.
///
/// # Errors
/// Returns an error when the notes or the tag registry cannot be read.
pub fn unused(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let carried = carried_names(conn)?;
    let registry = Registry::open(conn)?;
    Ok(unused_names(&registry, &carried))
}

/// Drops every tag that no note carries, and returns how many were dropped.
///
/// # Errors
/// Returns an error when the notes or the tag registry cannot be read or
/// written.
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

/// The registry's names that `carried` holds neither directly nor above.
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

/// Every tag a note carries and every tag above it, without case.
fn carried_names(
    conn: &Connection,
) -> Result<HashSet<UniCase<String>>, StoreError> {
    let mut carried = HashSet::new();
    let mut statement =
        conn.prepare("SELECT tags FROM notes").map_err(backend)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?;
    for row in rows {
        let encoded = row.map_err(backend)?;
        for tag in split_tags(&encoded) {
            let mut name = Some(tag);
            while let Some(part) = name {
                let _ = carried.insert(UniCase::new(part.to_owned()));
                name = parent_name(part);
            }
        }
    }
    Ok(carried)
}

/// Renames a tag and its children on every note and merges them into an
/// existing tag.
///
/// Returns how many notes changed.
///
/// # Errors
/// Returns an error when either name is empty or a write fails.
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
    let target = canonify(&[to.to_owned()], &transaction, usn)?
        .into_iter()
        .next()
        .ok_or_else(|| invalid("a tag needs a name"))?;
    let changed = rewrite(&transaction, usn, |tag| {
        under(tag, from).map(|rest| {
            if rest.is_empty() {
                target.clone()
            } else {
                format!("{target}::{rest}")
            }
        })
    })?;
    retag_registry(&transaction, usn, &[from], Some(&target))?;
    transaction.commit().map_err(backend)?;
    Ok(changed)
}

/// Removes a tag and its children from every note.
///
/// Returns how many notes changed.
///
/// # Errors
/// Returns an error when the tag registry or a note cannot be written.
pub fn remove(conn: &Connection, tag: &str) -> Result<usize, StoreError> {
    remove_many(conn, &[tag.to_owned()])
}

/// Removes several tags and their children from every note in one pass.
///
/// Returns how many notes changed.
///
/// # Errors
///
/// Returns an error when a name is empty or the tag registry or a note cannot
/// be written.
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
    retag_registry(&transaction, usn, &roots, None)?;
    transaction.commit().map_err(backend)?;
    Ok(changed)
}

/// Registers a tag name and returns it as stored.
///
/// # Errors
/// Returns an error when the name is empty, the collection already holds that
/// tag without case, or the registry cannot be written.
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

/// One note's tag list, with the stamp it was read at.
type NoteTags = (Id, i64, Vec<String>);

/// Rewrites the tag list of every note through `map`, where a `Some` name
/// replaces the tag and `None` keeps it. An empty name drops the tag.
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
        let mut replaced = Vec::new();
        let mut edited = false;
        for tag in anki::decode_tags(&encoded) {
            match map(&tag) {
                Some(name) => {
                    edited = true;
                    if !name.is_empty()
                        && !replaced.iter().any(|kept: &String| {
                            kept.eq_ignore_ascii_case(&name)
                        })
                    {
                        replaced.push(name);
                    }
                }
                None => {
                    if !replaced
                        .iter()
                        .any(|kept| kept.eq_ignore_ascii_case(&tag))
                    {
                        replaced.push(tag);
                    }
                }
            }
        }
        if !edited {
            continue;
        }
        replaced.sort_by_key(|tag| UniCase::new(tag.clone()));
        edits.push((id, anki::encode_tags(&replaced), modified));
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

/// Drops or moves every registry entry under `roots`, in either collection
/// layout. `to` names the new root, or `None` drops the entries.
#[expect(
    clippy::too_many_arguments,
    reason = "the collection, the stamp, the roots and their new name belong together"
)]
fn retag_registry(
    conn: &Connection,
    usn: i32,
    roots: &[&str],
    to: Option<&str>,
) -> Result<(), StoreError> {
    let moved = |name: &str| -> Option<Option<String>> {
        roots.iter().find_map(|root| {
            under(name, root).map(|rest| {
                to.map(|target| {
                    if rest.is_empty() {
                        target.to_owned()
                    } else {
                        format!("{target}::{rest}")
                    }
                })
            })
        })
    };
    if records::table_exists(conn, "tags")? {
        let mut statement =
            conn.prepare("SELECT tag FROM tags").map_err(backend)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(backend)?;
        let mut edits = Vec::new();
        for row in rows {
            let name = row.map_err(backend)?;
            if let Some(new) = moved(&name) {
                edits.push((name, new));
            }
        }
        drop(statement);
        for (old, new) in edits {
            conn.execute("DELETE FROM tags WHERE tag = ?1", [&old])
                .map_err(backend)?;
            if let Some(name) = new {
                conn.execute(
                    "INSERT OR IGNORE INTO tags (tag, usn, collapsed) VALUES (?1, ?2, 0)",
                    params![name, usn],
                )
                .map_err(backend)?;
            }
        }
        return Ok(());
    }
    let raw = conn
        .query_row("SELECT tags FROM col WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        })
        .map_err(backend)?;
    let parsed: Json = serde_json::from_str(&raw)
        .map_err(|error| invalid(error.to_string()))?;
    let Some(mut col_tags) = parsed.as_object().cloned() else {
        return Err(invalid("collection tags must be an object"));
    };
    let mut edits = Vec::new();
    for name in col_tags.keys() {
        if let Some(new) = moved(name) {
            edits.push((name.clone(), new));
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    for (old, new) in edits {
        let _ = col_tags.remove(&old);
        if let Some(name) = new {
            let _ = col_tags.insert(name, json!(usn));
        }
    }
    let encoded = serde_json::to_string(&col_tags)
        .map_err(|error| invalid(error.to_string()))?;
    conn.execute("UPDATE col SET tags = ?1 WHERE id = 1", [encoded])
        .map_err(backend)?;
    Ok(())
}

/// The part of `tag` below `root`, which is the empty string for the root
/// itself, or `None` when the tag is not the root and not under it.
///
/// `ab` is not under `a`, only `a` and `a::…` are.
fn under<'a>(tag: &'a str, root: &str) -> Option<&'a str> {
    if tag.eq_ignore_ascii_case(root) {
        return Some("");
    }
    let head = tag.get(..root.len())?;
    if !head.eq_ignore_ascii_case(root) {
        return None;
    }
    tag[root.len()..].strip_prefix("::")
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

#[expect(
    clippy::struct_excessive_bools,
    reason = "the registry tracks its storage mode and pending JSON write separately"
)]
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
            // Modern Anki collections declare `tags` WITHOUT ROWID, so the
            // query cannot order by rowid. Consumers sort or hash these
            // names, so the read needs no order of its own.
            let mut statement =
                conn.prepare("SELECT tag FROM tags").map_err(backend)?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(backend)?;
            let mut names = HashMap::new();
            for row in rows {
                let name = row.map_err(backend)?;
                if let Entry::Vacant(entry) =
                    names.entry(UniCase::new(name.clone()))
                {
                    let _ = entry.insert(name);
                }
            }
            return Ok(Self {
                conn,
                table: true,
                col_tags: None,
                names,
                dirty: false,
            });
        }
        let raw = conn
            .query_row("SELECT tags FROM col WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
            .map_err(backend)?;
        let parsed: Json = serde_json::from_str(&raw)
            .map_err(|error| invalid(error.to_string()))?;
        let col_tags = parsed
            .as_object()
            .ok_or_else(|| invalid("collection tags must be an object"))?
            .clone();
        let mut names = HashMap::new();
        for name in col_tags.keys() {
            if let Entry::Vacant(entry) =
                names.entry(UniCase::new(name.clone()))
            {
                let _ = entry.insert(name.clone());
            }
        }
        Ok(Self {
            conn,
            table: false,
            col_tags: Some(col_tags),
            names,
            dirty: false,
        })
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.names
            .get(&UniCase::new(name.to_owned()))
            .map(String::as_str)
    }

    fn adjust_case(&self, name: &str) -> String {
        let mut parent = parent_name(name);
        while let Some(candidate) = parent {
            if let Some(existing) = self.lookup(candidate) {
                return adjusted_case(name, existing);
            }
            parent = parent_name(candidate);
        }
        name.to_owned()
    }

    fn register(&mut self, name: &str, usn: i32) -> Result<(), StoreError> {
        if self.lookup(name).is_none() {
            if self.table {
                self.conn
                    .execute(
                        "INSERT OR IGNORE INTO tags (tag, usn, collapsed) VALUES (?1, ?2, 0)",
                        params![name, usn],
                    )
                    .map_err(backend)?;
            } else if let Some(tags) = self.col_tags.as_mut() {
                tags.insert(name.to_owned(), json!(usn));
                self.dirty = true;
            }
        }
        if let Entry::Vacant(entry) =
            self.names.entry(UniCase::new(name.to_owned()))
        {
            let _ = entry.insert(name.to_owned());
        }
        Ok(())
    }

    fn forget(&mut self, name: &str) -> Result<(), StoreError> {
        if self.table {
            self.conn
                .execute("DELETE FROM tags WHERE tag = ?1", [name])
                .map_err(backend)?;
        } else if let Some(tags) = self.col_tags.as_mut() {
            let _ = tags.remove(name);
            self.dirty = true;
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

#[cfg(test)]
mod tests {
    use ranki_model::NewNote;
    use ranki_model::Store as _;

    use super::normalize_name;
    use crate::Collection;

    #[test]
    fn components_are_nfc_normalized_and_stripped() {
        assert_eq!(normalize_name("\u{fa47}"), "\u{6f22}");
        assert_eq!(normalize_name("  spaced\u{3000}out  "), "spacedout");
        assert_eq!(normalize_name("a::\u{0001}::b"), "a::blank::b");
        assert_eq!(normalize_name("e\u{0001}\u{301}"), "é");
    }

    #[test]
    fn editing_tags_keeps_cards_in_their_deck() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut collection = Collection::create(&path).unwrap();
        let card_id = collection
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![String::from("front"), String::from("back")],
                tags: vec![String::from("Old")],
            })
            .unwrap()[0];
        let note_id = collection.card(card_id).unwrap().unwrap().note_id;
        let other = collection.create_deck("Other").unwrap();
        let mut card = collection.card(card_id).unwrap().unwrap();
        card.deck_id = other.id;
        collection.update_card(&card, 1).unwrap();

        let changed = collection
            .edit_note_tags(
                &[note_id],
                &[String::from("hard"), String::from("new")],
                &[String::from("OLD")],
            )
            .unwrap();

        assert_eq!(changed, 1);
        let note = collection.note(note_id).unwrap().unwrap();
        assert_eq!(
            note.tags,
            vec![String::from("hard"), String::from("new")],
            "the removed tag keeps the spelling the registry gave it"
        );
        let saved = collection.card(card_id).unwrap().unwrap();
        assert_eq!(saved.deck_id, other.id, "the card stays where it was");
        let registered = collection.tags().unwrap();
        assert!(registered.contains(&String::from("new")));
        assert_eq!(
            collection
                .edit_note_tags(&[note_id], &[String::from("hard")], &[])
                .unwrap(),
            0,
            "a repeated tag is not a change"
        );
    }
}
