use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ranki_core::Store;
use ranki_format::export_apkg;
use ranki_model::Card;
use ranki_model::DEFAULT_DECK_ID;
use ranki_model::DEFAULT_MODEL_ID;
use ranki_model::NewNote;
use ranki_storage::Collection;
use tempfile::TempDir;

use super::BenchResult;
use super::NOTE_COUNT;
use super::REVIEW_COUNT;
use super::message;

pub(super) struct Fixture {
    directory: TempDir,
    collection: PathBuf,
    media: PathBuf,
    package: PathBuf,
    created: i64,
    now: i64,
    cards: Vec<Card>,
    counter: AtomicUsize,
}

impl Fixture {
    pub(super) fn new() -> BenchResult<Self> {
        let directory = tempfile::tempdir()?;
        let collection = directory.path().join("collection.anki2");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media)?;
        let mut store = Collection::create(&collection)?;
        let created = store.collection_created()?;
        let mut cards = Vec::with_capacity(NOTE_COUNT);
        for index in 0..NOTE_COUNT {
            let ids = store.add_note(&NewNote {
                model_id: DEFAULT_MODEL_ID,
                deck_id: DEFAULT_DECK_ID,
                fields: vec![
                    format!("Common front {index} unique{index}"),
                    format!("Common back {index}"),
                ],
                tags: vec!["performance".to_owned()],
            })?;
            let id = *ids
                .first()
                .ok_or_else(|| message("add_note produced no card"))?;
            let card = store
                .card(id)?
                .ok_or_else(|| message("add_note card is missing"))?;
            cards.push(card);
        }
        drop(store);
        mark_first_cards_as_reviews(&collection, REVIEW_COUNT)?;
        let package = directory.path().join("seed.apkg");
        export_apkg(&collection, &media, &package)?;
        let now = created.saturating_add(86_400_i64.saturating_mul(2));
        Ok(Self {
            directory,
            collection,
            media,
            package,
            created,
            now,
            cards,
            counter: AtomicUsize::new(0),
        })
    }

    pub(super) fn collection(&self) -> PathBuf {
        self.collection.clone()
    }

    pub(super) fn media(&self) -> PathBuf {
        self.media.clone()
    }

    pub(super) fn package(&self) -> PathBuf {
        self.package.clone()
    }

    pub(super) fn directory(&self) -> PathBuf {
        self.directory.path().to_path_buf()
    }

    pub(super) const fn now(&self) -> i64 {
        self.now
    }

    pub(super) const fn created(&self) -> i64 {
        self.created
    }

    pub(super) fn cards(&self) -> Vec<Card> {
        self.cards.clone()
    }

    pub(super) fn unique_path(&self, prefix: &str, suffix: &str) -> PathBuf {
        let index = self.counter.fetch_add(1, Ordering::Relaxed);
        let name = if suffix.is_empty() {
            format!("{prefix}-{index}")
        } else {
            format!("{prefix}-{index}.{suffix}")
        };
        self.directory.path().join(name)
    }

    #[cfg(feature = "gui")]
    fn options(&self) -> ranki_model::Settings {
        ranki_model::Settings {
            collection: self.collection.clone(),
            media_dir: self.media.clone(),
            ..ranki_model::Settings::default()
        }
    }

    #[cfg(feature = "gui")]
    pub(super) fn app(&self) -> BenchResult<ranki_ui::BenchApp> {
        let store = Box::new(Collection::open(&self.collection)?);
        Ok(ranki_ui::BenchApp::new(store, &self.options()))
    }
}

fn mark_first_cards_as_reviews(
    collection: &Path,
    count: usize,
) -> BenchResult<()> {
    let conn = rusqlite::Connection::open(collection)
        .map_err(|error| message(format!("fixture SQL open: {error}")))?;
    conn.execute(
        "UPDATE cards SET type = 2, queue = 2, due = 0, ivl = 1, factor = 2500 \
         WHERE id IN (SELECT id FROM cards ORDER BY id LIMIT ?1)",
        [i64::try_from(count).unwrap_or(0)],
    )
    .map_err(|error| message(format!("fixture SQL update: {error}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sql_fixture_creates_due_review_cards() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        for index in 0..3 {
            store
                .add_note(&NewNote {
                    model_id: DEFAULT_MODEL_ID,
                    deck_id: DEFAULT_DECK_ID,
                    fields: vec![format!("card {index}"), "back".to_owned()],
                    tags: Vec::new(),
                })
                .expect("note");
        }
        drop(store);
        mark_first_cards_as_reviews(&path, 2).expect("convert cards");
        let store = Collection::open(&path).expect("open");
        let now = store.collection_created().expect("created");
        let stats = store.stats(None, now).expect("stats");
        assert_eq!(stats.review_cards, 2);
    }
}
