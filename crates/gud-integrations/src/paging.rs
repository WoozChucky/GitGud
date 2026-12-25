//! Which pages of a long list have its end.

use std::ops::RangeInclusive;

use reqwest::header::HeaderMap;

use crate::models::MAX_COMMENTS;

/// For a host that can only give a list with the oldest first: the pages after
/// the first one that have its newest [`MAX_COMMENTS`], and whether others are
/// left out. Then the first page is one of those.
pub(crate) fn newest_pages(last: u64, per_page: usize) -> (RangeInclusive<u64>, bool) {
    // The last page need not be full, so this is one more than it takes.
    let from = last.saturating_sub(MAX_COMMENTS.div_ceil(per_page.max(1)) as u64);
    (from.max(2)..=last, from >= 2)
}

/// The number of the last page, from the addresses in a `Link` header. Only
/// the number: an address could lead to another server.
pub(crate) fn last_page(headers: &HeaderMap) -> Option<u64> {
    let links = headers.get("link")?.to_str().ok()?;
    let last = links.split(',').find(|link| link.contains("rel=\"last\""))?;
    let (address, _) = last.split_once('<')?.1.split_once('>')?;
    let (_, query) = address.split_once('?')?;
    query.split('&').find_map(|pair| pair.strip_prefix("page="))?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_at_the_end_are_enough() {
        for (last, pages, leaves_out) in [
            (0, vec![], false),
            (1, vec![], false),
            (2, vec![2], false),
            (6, vec![2, 3, 4, 5, 6], false),
            (7, vec![2, 3, 4, 5, 6, 7], true),
            (90, vec![85, 86, 87, 88, 89, 90], true),
        ] {
            let (found, has_older) = newest_pages(last, 100);
            assert_eq!((found.collect::<Vec<_>>(), has_older), (pages, leaves_out), "{last}");
        }
        assert_eq!(newest_pages(u64::MAX, 100).0.count(), 6);
    }

    #[test]
    fn a_link_header_gives_the_number_of_the_last_page() {
        let last =
            |links: &str| last_page(&HeaderMap::from_iter([(reqwest::header::LINK, links.parse().unwrap())]));
        let next =
            r#"<https://api.github.com/repositories/1/issues/2/comments?per_page=100&page=2>; rel="next""#;
        let end =
            r#"<https://api.github.com/repositories/1/issues/2/comments?per_page=100&page=7>; rel="last""#;
        assert_eq!(last(&format!("{next}, {end}")), Some(7));
        for none in [next, "", r#"<x>; rel="last""#, r#"<x?page=many>; rel="last""#, r#"rel="last""#] {
            assert_eq!(last(none), None, "{none}");
        }
        assert_eq!(last_page(&HeaderMap::new()), None);
    }
}
