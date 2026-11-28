//! Usage counters: how often snippets fire and how many keystrokes they saved.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SnippetUsage {
    pub count: u64,
    /// ISO-8601 local timestamp of the last expansion.
    pub last_used: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub total_expansions: u64,
    pub chars_saved: u64,
    pub snippets: HashMap<Uuid, SnippetUsage>,
}

impl Stats {
    /// Records one expansion that replaced `typed_chars` with `inserted_chars`.
    pub fn record(&mut self, id: Uuid, typed_chars: usize, inserted_chars: usize, when: String) {
        self.total_expansions += 1;
        self.chars_saved += inserted_chars.saturating_sub(typed_chars) as u64;
        let usage = self.snippets.entry(id).or_default();
        usage.count += 1;
        usage.last_used = Some(when);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_counts_and_never_negative_savings() {
        let mut stats = Stats::default();
        let id = Uuid::new_v4();
        stats.record(id, 4, 20, "t1".into());
        stats.record(id, 10, 3, "t2".into());
        assert_eq!(stats.total_expansions, 2);
        assert_eq!(stats.chars_saved, 16);
        assert_eq!(stats.snippets[&id], SnippetUsage { count: 2, last_used: Some("t2".into()) });
    }
}
