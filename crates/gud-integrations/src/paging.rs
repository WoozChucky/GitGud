//! Reads the end of a list that a host gives with the oldest first, and in no
//! other order. What it says about the number of pages only helps to get there
//! sooner: it can be missing or wrong, and the list ends where its pages do.

use std::collections::HashSet;
use std::future::Future;

use reqwest::header::HeaderMap;

use crate::error::IntegrationsError;
use crate::models::MAX_COMMENTS;

/// More is not asked for one list.
const MOST_PAGES: usize = 50;

pub(crate) struct Page<T> {
    pub items: Vec<T>,
    /// The host says that no other one follows. One without anything new is the
    /// last in any case.
    pub is_last: bool,
    /// The number of the last page, as far as the host tells.
    pub last: Option<u64>,
}

/// The newest [`MAX_COMMENTS`] or a few more, and whether there are older ones.
/// When one page fails all of it does: a part must not pass for the whole.
/// `read` gets the number of a page, `id` tells what comes twice.
pub(crate) async fn newest<T, F, Answer>(
    read: F,
    id: impl Fn(&T) -> u64,
) -> Result<(Vec<T>, bool), IntegrationsError>
where
    F: Fn(u64) -> Answer,
    Answer: Future<Output = Result<Page<T>, IntegrationsError>>,
{
    let first = read(1).await?;
    let each = first.items.len();
    let mut seen = HashSet::new();
    // One that comes or goes meanwhile moves the pages, so that some come twice.
    let mut new =
        |items: Vec<T>| -> Vec<T> { items.into_iter().filter(|item| seen.insert(id(item))).collect() };
    let mut found = new(first.items);
    if first.is_last || found.is_empty() {
        return Ok((found, false));
    }
    let mut asked = 1;
    // The last page need not be full, so this is one more than it takes.
    let from = first.last.unwrap_or(1).saturating_sub(MAX_COMMENTS.div_ceil(each) as u64);
    let mut oldest = None;
    let mut next = 2;
    let mut page = None;
    if from > 2 {
        asked += 1;
        let there = read(from).await?;
        let items = new(there.items);
        // Without anything new there are fewer pages than the host has said.
        if !items.is_empty() {
            oldest = Some(std::mem::take(&mut found));
            next = from + 1;
            page = Some((items, there.is_last));
        }
    }
    loop {
        let (items, is_last) = match page.take() {
            Some(page) => page,
            None if asked == MOST_PAGES => {
                // Its end is what matters, and nobody knows where that is.
                return Err(IntegrationsError::BadResponse("a list without an end".into()));
            }
            None => {
                asked += 1;
                next += 1;
                let there = read(next - 1).await?;
                (new(there.items), there.is_last)
            }
        };
        let is_end = is_last || items.is_empty();
        found.extend(items);
        if is_end {
            break;
        }
    }
    // Fewer pages than were said, so it began too late.
    let mut before = from;
    while oldest.is_some() && found.len() < MAX_COMMENTS && before > 2 && asked < MOST_PAGES {
        asked += 1;
        before -= 1;
        let mut items = new(read(before).await?.items);
        items.append(&mut found);
        found = items;
    }
    if before == 2 {
        if let Some(mut items) = oldest.take() {
            items.append(&mut found);
            found = items;
        }
    }
    Ok((found, oldest.is_some()))
}

/// The number of the last page, from the addresses in a `Link` header. Only
/// the number: an address could lead to another server.
pub(crate) fn last_page(headers: &HeaderMap) -> Option<u64> {
    let (address, _) = link(headers, "last")?.split_once('<')?.1.split_once('>')?;
    let (_, query) = address.split_once('?')?;
    query.split('&').find_map(|pair| pair.strip_prefix("page="))?.parse().ok()
}

/// Whether that header has the address of a page that follows. None when there
/// is no such header.
pub(crate) fn has_next(headers: &HeaderMap) -> Option<bool> {
    headers.contains_key("link").then(|| link(headers, "next").is_some())
}

fn link<'a>(headers: &'a HeaderMap, which: &str) -> Option<&'a str> {
    let which = format!("rel=\"{which}\"");
    headers.get("link")?.to_str().ok()?.split(',').find(|link| link.contains(&which))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_header_tells_what_follows() {
        let headers = |links: &str| HeaderMap::from_iter([(reqwest::header::LINK, links.parse().unwrap())]);
        let next =
            r#"<https://api.github.com/repositories/1/issues/2/comments?per_page=100&page=2>; rel="next""#;
        let end =
            r#"<https://api.github.com/repositories/1/issues/2/comments?per_page=100&page=7>; rel="last""#;
        let both = headers(&format!("{next}, {end}"));
        assert_eq!((last_page(&both), has_next(&both)), (Some(7), Some(true)));
        for none in [next, "", r#"<x>; rel="last""#, r#"<x?page=many>; rel="last""#, r#"rel="last""#] {
            assert_eq!(last_page(&headers(none)), None, "{none}");
        }
        assert_eq!(has_next(&headers(end)), Some(false));
        assert_eq!((last_page(&HeaderMap::new()), has_next(&HeaderMap::new())), (None, None));
    }
}
