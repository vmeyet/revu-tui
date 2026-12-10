//! The queue filter: the text as typed, parsed once per change so every row of every frame reuses it.
use crate::forge::{Me, QueueMr};
use crate::query::Query;

#[derive(Debug, Default)]
pub(crate) struct Filter {
    text: String,
    query: Query,
}

impl Filter {
    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// An empty filter keeps every MR.
    pub(super) fn matches(&self, mr: &QueueMr, me: &Me) -> bool {
        self.is_empty() || self.query.matches(mr, me)
    }

    pub(super) fn set(&mut self, text: String) {
        self.query = Query::lenient(&text);
        self.text = text;
    }

    pub(super) fn push(&mut self, c: char) {
        self.edit(|text| text.push(c));
    }

    pub(super) fn push_str(&mut self, typed: &str) {
        self.edit(|text| text.push_str(typed));
    }

    pub(super) fn pop(&mut self) {
        self.edit(|text| {
            text.pop();
        });
    }

    pub(super) fn clear(&mut self) {
        self.set(String::new());
    }

    fn edit(&mut self, change: impl FnOnce(&mut String)) {
        change(&mut self.text);
        self.query = Query::lenient(&self.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_change_parses_the_text_again() {
        let mut filter = Filter::default();
        filter.push_str("~infra @");
        assert_eq!(filter.query, Query::lenient("~infra @"));
        filter.push('o');
        assert_eq!(filter.query, Query::lenient("~infra @o"));
        filter.pop();
        filter.pop();
        assert_eq!((filter.as_str(), &filter.query), ("~infra ", &Query::lenient("~infra")));
        filter.clear();
        assert_eq!((filter.is_empty(), &filter.query), (true, &Query::default()));
    }
}
