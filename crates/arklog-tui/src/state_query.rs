use std::io;

use super::ArkLogState;

impl ArkLogState {
    pub fn apply_filter(&mut self, query: impl Into<String>) -> Result<(), String> {
        self.apply_filter_mode(query.into(), false)
    }

    pub fn request_filter(&mut self, query: impl Into<String>) -> Result<(), String> {
        self.apply_filter_mode(query.into(), true)
    }

    pub fn is_indexing(&self) -> bool {
        self.store.is_indexing()
    }

    pub fn pump_query_index(
        &mut self,
        max_records: usize,
        budget: std::time::Duration,
    ) -> io::Result<bool> {
        let changed = self.store.pump_query_index(max_records, budget)?;
        if changed {
            self.normalize_current_find();
            self.current_find_visible_index = self.store.find_visible_index(self.current_find)?;
        }
        Ok(changed)
    }

    fn apply_filter_mode(&mut self, query: String, incremental: bool) -> Result<(), String> {
        self.clear_log_selection();
        self.filter_query = query;
        self.filter_error = if incremental {
            self.store.request_filter(&self.filter_query)
        } else {
            self.store.set_filter(&self.filter_query)
        }
        .err();
        self.current_find_visible_index = None;
        if self.filter_error.is_none() {
            self.normalize_current_find();
            if let Err(error) = self.reveal_current_find(false) {
                self.filter_error = Some(error.to_string());
            }
        }
        self.follow_latest();
        let result = self.filter_error.clone().map_or(Ok(()), Err);
        if result.is_ok() {
            self.filter_history.record_applied(&self.filter_query);
        }
        result
    }
}
