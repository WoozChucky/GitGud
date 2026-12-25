//! Reads a discussion page after page, until there is enough of it.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::models::{Comment, Discussion, MAX_COMMENTS};

/// So much is asked for one discussion at most: some servers give one comment
/// for each request, and some never come to an end.
const MOST_PAGES: usize = 50;
const LONGEST: Duration = Duration::from_secs(20);

pub(crate) struct Reading {
    /// In the order they came.
    comments: Vec<Comment>,
    seen: HashSet<String>,
    pages: usize,
    until: Instant,
}

impl Reading {
    pub fn new() -> Self {
        Self::within(LONGEST)
    }

    fn within(time: Duration) -> Self {
        Self { comments: Vec::new(), seen: HashSet::new(), pages: 0, until: Instant::now() + time }
    }

    /// Takes in a page: the id of everything on it, and the comment where a
    /// person wrote it. Answers whether to ask for the next page.
    pub fn goes_on(&mut self, page: impl IntoIterator<Item = (String, Option<Comment>)>) -> bool {
        let mut is_new = false;
        for (id, comment) in page {
            // One that is written meanwhile moves the pages, so that some come twice.
            if id.is_empty() || self.seen.insert(id) {
                is_new = true;
                self.comments.extend(comment);
            }
        }
        self.pages += 1;
        let is_enough = self.is_newest_first() && self.comments.len() > MAX_COMMENTS;
        // Whoever gives the same page again would do so for ever.
        is_new && !is_enough && self.pages < MOST_PAGES && Instant::now() < self.until
    }

    /// Every service is asked for that, and not every server does it.
    fn is_newest_first(&self) -> bool {
        let date = |comment: Option<&Comment>| comment.map_or("", |one| &one.created_at).to_owned();
        let (first, last) = (date(self.comments.first()), date(self.comments.last()));
        first.is_empty() || first >= last
    }

    /// `is_all` when the last page was among them.
    pub fn end(mut self, is_all: bool) -> Discussion {
        if self.is_newest_first() {
            self.comments.reverse();
        }
        Discussion::newest(self.comments, !is_all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::UserRef;

    #[test]
    fn it_ends_when_it_takes_too_long() {
        let author = UserRef { login: "ann".into(), avatar_url: None };
        let one = |id: &str| Comment {
            id: id.into(),
            author: author.clone(),
            body: "hi".into(),
            created_at: String::new(),
        };
        let mut reading = Reading::within(LONGEST);
        assert!(reading.goes_on([("1".into(), Some(one("1")))]));
        let mut reading = Reading::within(Duration::ZERO);
        assert!(!reading.goes_on([("1".into(), Some(one("1")))]));
        let found = reading.end(false);
        assert_eq!((found.comments.len(), found.has_more), (1, true), "what came is shown");
    }
}
