use std::path::Path;

use clap::Parser;

use crate::cli::Cli;

pub fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
}

pub fn seeded_package_source(path: &Path) {
    use ranki_model::Store as _;

    let mut store = ranki_storage::Collection::create(path).unwrap();
    store
        .add_note(&ranki_model::NewNote {
            model_id: ranki_model::DEFAULT_MODEL_ID,
            deck_id: ranki_model::DEFAULT_DECK_ID,
            fields: vec!["package front".to_owned(), "back".to_owned()],
            tags: Vec::new(),
        })
        .unwrap();
}
