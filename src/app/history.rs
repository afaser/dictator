use crate::app::ports::{Clipboard, HistoryStore};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryId(String);

impl EntryId {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: EntryId,
    pub created_at: i64,
    pub text: String,
}

impl HistoryEntry {
    pub fn first_line(&self) -> &str {
        self.text.lines().next().unwrap_or("")
    }

    pub fn formatted_time(&self) -> String {
        let Some(datetime) = chrono::DateTime::from_timestamp_millis(self.created_at) else {
            return String::new();
        };
        datetime
            .with_timezone(&chrono::Local)
            .format("%b %-d, %Y, %H:%M")
            .to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryError;

pub struct HistoryState {
    entries: Vec<HistoryEntry>,
    selected: usize,
    feedback: Option<String>,
    loaded: bool,
    revision: u64,
}

impl HistoryState {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            selected: 0,
            feedback: None,
            loaded: false,
            revision: 0,
        }
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn selected(&self) -> Option<&HistoryEntry> {
        self.entries.get(self.selected)
    }

    pub fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn reload(&mut self, store: &mut dyn HistoryStore) -> bool {
        self.loaded = true;
        let selected_id = self.selected().map(|entry| entry.id.clone());
        match store.list() {
            Ok(entries) => {
                self.entries = entries;
                self.selected = selected_id
                    .and_then(|id| self.entries.iter().position(|entry| entry.id == id))
                    .unwrap_or(0);
                self.selected = self.selected.min(self.entries.len().saturating_sub(1));
                self.feedback = None;
                self.revision = self.revision.wrapping_add(1);
                true
            }
            Err(_) => {
                self.feedback = Some("Couldn't load local history.".to_string());
                false
            }
        }
    }

    pub fn select(&mut self, index: usize) -> bool {
        let next = index.min(self.entries.len().saturating_sub(1));
        if next == self.selected {
            return false;
        }
        self.selected = next;
        true
    }

    pub fn select_next(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.select(self.selected.saturating_add(1))
    }

    pub fn select_previous(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.select(self.selected.saturating_sub(1))
    }

    pub fn select_first(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.select(0)
    }

    pub fn select_last(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.select(self.entries.len() - 1)
    }

    pub fn copy_selected(&mut self, clipboard: &dyn Clipboard) -> bool {
        let Some(entry) = self.selected() else {
            return false;
        };
        match clipboard.copy(&entry.text) {
            Ok(()) => {
                self.feedback =
                    Some("Copied to clipboard. No paste shortcut was sent.".to_string());
                true
            }
            Err(_) => {
                self.feedback = Some(
                    "Couldn't access the clipboard. Select the transcript and copy it manually."
                        .to_string(),
                );
                false
            }
        }
    }

    pub fn delete_selected(&mut self, store: &mut dyn HistoryStore) -> Option<EntryId> {
        let entry = self.selected()?.clone();
        if store.delete(&entry.id).is_err() {
            self.feedback = Some("Couldn't delete the transcript from local history.".to_string());
            return None;
        }
        self.entries.retain(|candidate| candidate.id != entry.id);
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
        self.feedback = Some("Transcript deleted from local history.".to_string());
        self.revision = self.revision.wrapping_add(1);
        Some(entry.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ports::ClipboardError;

    struct FakeStore {
        entries: Vec<HistoryEntry>,
        fail_delete: bool,
    }

    impl HistoryStore for FakeStore {
        fn list(&mut self) -> Result<Vec<HistoryEntry>, HistoryError> {
            Ok(self.entries.clone())
        }

        fn insert(&mut self, text: &str) -> Result<HistoryEntry, HistoryError> {
            let entry = HistoryEntry {
                id: EntryId::new(format!("id-{}", self.entries.len())),
                created_at: 0,
                text: text.to_string(),
            };
            self.entries.insert(0, entry.clone());
            Ok(entry)
        }

        fn update(&mut self, id: &EntryId, text: &str) -> Result<(), HistoryError> {
            let Some(entry) = self.entries.iter_mut().find(|entry| &entry.id == id) else {
                return Err(HistoryError);
            };
            entry.text = text.to_string();
            Ok(())
        }

        fn delete(&mut self, id: &EntryId) -> Result<(), HistoryError> {
            if self.fail_delete {
                return Err(HistoryError);
            }
            self.entries.retain(|entry| &entry.id != id);
            Ok(())
        }
    }

    struct FakeClipboard;

    impl Clipboard for FakeClipboard {
        fn copy(&self, _text: &str) -> Result<(), ClipboardError> {
            Ok(())
        }
    }

    fn entry(id: &str, text: &str) -> HistoryEntry {
        HistoryEntry {
            id: EntryId::new(id.to_string()),
            created_at: 0,
            text: text.to_string(),
        }
    }

    #[test]
    fn reload_keeps_selected_entry_by_id() {
        let mut state = HistoryState::new();
        let mut store = FakeStore {
            entries: vec![entry("a", "one"), entry("b", "two")],
            fail_delete: false,
        };
        state.reload(&mut store);
        state.select(1);

        store.entries.insert(0, entry("c", "three"));
        state.reload(&mut store);

        assert_eq!(state.selected().map(|entry| entry.id.value()), Some("b"));
    }

    #[test]
    fn delete_removes_only_selected_entry() {
        let mut state = HistoryState::new();
        let mut store = FakeStore {
            entries: vec![entry("a", "one"), entry("b", "two")],
            fail_delete: false,
        };
        state.reload(&mut store);

        let deleted = state.delete_selected(&mut store);

        assert_eq!(
            deleted.map(|id| id.value().to_string()),
            Some("a".to_string())
        );
        assert_eq!(state.entries().len(), 1);
        assert_eq!(state.entries()[0].id.value(), "b");
    }

    #[test]
    fn failed_delete_keeps_entry_and_reports_failure() {
        let mut state = HistoryState::new();
        let mut store = FakeStore {
            entries: vec![entry("a", "one")],
            fail_delete: true,
        };
        state.reload(&mut store);

        assert!(state.delete_selected(&mut store).is_none());
        assert_eq!(state.entries().len(), 1);
        assert!(state.feedback().is_some());
    }

    #[test]
    fn selection_stays_in_bounds() {
        let mut state = HistoryState::new();
        let mut store = FakeStore {
            entries: vec![entry("a", "one"), entry("b", "two")],
            fail_delete: false,
        };
        state.reload(&mut store);

        assert!(state.select_next());
        assert!(!state.select_next());
        assert!(state.select_previous());
        assert!(state.select_last());
        assert!(state.select_first());
        assert_eq!(state.selected_index(), 0);
    }

    #[test]
    fn copy_selected_reports_success() {
        let mut state = HistoryState::new();
        let mut store = FakeStore {
            entries: vec![entry("a", "one")],
            fail_delete: false,
        };
        state.reload(&mut store);
        let clipboard = FakeClipboard;

        assert!(state.copy_selected(&clipboard));
        assert!(state.feedback().is_some());
    }
}
