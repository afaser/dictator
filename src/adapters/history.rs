use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use diesel::prelude::*;
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

use crate::app::{EntryId, HistoryEntry, HistoryError, HistoryStore};

diesel::table! {
    transcripts (id) {
        id -> Text,
        created_at -> BigInt,
        text -> Text,
    }
}

const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

#[derive(Queryable, Selectable)]
#[diesel(table_name = transcripts)]
struct TranscriptRow {
    id: String,
    created_at: i64,
    text: String,
}

#[derive(Insertable)]
#[diesel(table_name = transcripts)]
struct NewTranscript<'a> {
    id: &'a str,
    created_at: i64,
    text: &'a str,
}

pub struct SqliteHistory {
    connection: SqliteConnection,
}

impl SqliteHistory {
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| HistoryError)?;
        }
        let path = path.to_str().ok_or(HistoryError)?;
        let mut connection = SqliteConnection::establish(path).map_err(|_| HistoryError)?;
        connection
            .run_pending_migrations(MIGRATIONS)
            .map_err(|_| HistoryError)?;
        Ok(Self { connection })
    }
}

impl HistoryStore for SqliteHistory {
    fn list(&mut self) -> Result<Vec<HistoryEntry>, HistoryError> {
        let rows = transcripts::table
            .order(transcripts::created_at.desc())
            .load::<TranscriptRow>(&mut self.connection)
            .map_err(|_| HistoryError)?;
        Ok(rows
            .into_iter()
            .map(|row| HistoryEntry {
                id: EntryId::new(row.id),
                created_at: row.created_at,
                text: row.text,
            })
            .collect())
    }

    fn insert(&mut self, text: &str) -> Result<HistoryEntry, HistoryError> {
        let id = uuid::Uuid::new_v4().to_string();
        let created_at = now_millis();
        let new = NewTranscript {
            id: &id,
            created_at,
            text,
        };
        diesel::insert_into(transcripts::table)
            .values(&new)
            .execute(&mut self.connection)
            .map_err(|_| HistoryError)?;
        Ok(HistoryEntry {
            id: EntryId::new(id),
            created_at,
            text: text.to_string(),
        })
    }

    fn update(&mut self, id: &EntryId, text: &str) -> Result<(), HistoryError> {
        let affected = diesel::update(transcripts::table.find(id.value()))
            .set(transcripts::text.eq(text))
            .execute(&mut self.connection)
            .map_err(|_| HistoryError)?;
        if affected == 0 {
            return Err(HistoryError);
        }
        Ok(())
    }

    fn delete(&mut self, id: &EntryId) -> Result<(), HistoryError> {
        let affected = diesel::delete(transcripts::table.find(id.value()))
            .execute(&mut self.connection)
            .map_err(|_| HistoryError)?;
        if affected == 0 {
            return Err(HistoryError);
        }
        Ok(())
    }
}

pub struct UnavailableHistory;

impl HistoryStore for UnavailableHistory {
    fn list(&mut self) -> Result<Vec<HistoryEntry>, HistoryError> {
        Err(HistoryError)
    }

    fn insert(&mut self, _text: &str) -> Result<HistoryEntry, HistoryError> {
        Err(HistoryError)
    }

    fn update(&mut self, _id: &EntryId, _text: &str) -> Result<(), HistoryError> {
        Err(HistoryError)
    }

    fn delete(&mut self, _id: &EntryId) -> Result<(), HistoryError> {
        Err(HistoryError)
    }
}

pub fn history_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/state")
        });
    base.join("dictator").join("history.sqlite3")
}

fn now_millis() -> i64 {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir()
            .join(format!("dictator-history-test-{}", uuid::Uuid::new_v4()))
            .join("history.sqlite3")
    }

    #[test]
    fn history_survives_reopen() {
        let path = temp_path();
        let entry_id = {
            let mut history = SqliteHistory::open(&path).unwrap();
            let entry = history.insert("first line\nsecond line").unwrap();
            history.update(&entry.id, "edited").unwrap();
            entry.id
        };

        let mut history = SqliteHistory::open(&path).unwrap();
        let entries = history.list().unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, entry_id);
        assert_eq!(entries[0].text, "edited");
    }

    #[test]
    fn delete_removes_entry_across_reopen() {
        let path = temp_path();
        let entry_id = {
            let mut history = SqliteHistory::open(&path).unwrap();
            let entry = history.insert("text").unwrap();
            history.delete(&entry.id).unwrap();
            entry.id
        };

        let mut history = SqliteHistory::open(&path).unwrap();

        assert!(history.list().unwrap().is_empty());
        assert!(history.delete(&entry_id).is_err());
    }

    #[test]
    fn update_missing_entry_fails() {
        let path = temp_path();
        let mut history = SqliteHistory::open(&path).unwrap();

        assert!(
            history
                .update(&EntryId::new("missing".to_string()), "text")
                .is_err()
        );
    }
}
