use std::error::Error;
use std::io::Error as IoError;

use rusqlite::Error as DbError;
use serde_json::Error as JsonError;
use zip::result::ZipError;

#[derive(Debug, thiserror::Error)]
#[error("{message}{}", source.as_ref().map_or_default(|error| format!(": {error}")))]
pub struct FormatError {
    message: String,
    #[source]
    source: Option<Box<dyn Error + Send + Sync>>,
}

impl FormatError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
        }
    }

    pub fn with_source(
        message: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }
}

pub fn io_error(
    context: impl Into<String>,
) -> impl FnOnce(IoError) -> FormatError {
    move |error| FormatError::with_source(context, error)
}

pub fn db_error(
    context: impl Into<String>,
) -> impl FnOnce(DbError) -> FormatError {
    move |error| FormatError::with_source(context, error)
}

pub struct Query<'a> {
    sql: &'a str,
    label: &'a str,
}

impl<'a> Query<'a> {
    #[must_use]
    pub const fn new(sql: &'a str, label: &'a str) -> Self {
        Self { sql, label }
    }
}

pub trait QueryExt {
    fn query_all<T, F>(
        &self,
        query: Query<'_>,
        mapper: F,
    ) -> Result<Vec<T>, FormatError>
    where
        F: FnMut(&rusqlite::Row<'_>) -> Result<T, rusqlite::Error>;
}

impl QueryExt for rusqlite::Connection {
    fn query_all<T, F>(
        &self,
        query: Query<'_>,
        mut mapper: F,
    ) -> Result<Vec<T>, FormatError>
    where
        F: FnMut(&rusqlite::Row<'_>) -> Result<T, rusqlite::Error>,
    {
        let mut statement = self
            .prepare(query.sql)
            .map_err(db_error(query.label.to_owned()))?;
        statement
            .query_map([], &mut mapper)
            .map_err(db_error(query.label.to_owned()))?
            .collect::<rusqlite::Result<Vec<T>>>()
            .map_err(db_error(query.label.to_owned()))
    }
}

pub fn zip_error(
    context: impl Into<String>,
) -> impl FnOnce(ZipError) -> FormatError {
    move |error| FormatError::with_source(context, error)
}

pub fn json_error(
    context: impl Into<String>,
) -> impl FnOnce(JsonError) -> FormatError {
    move |error| FormatError::with_source(context, error)
}
