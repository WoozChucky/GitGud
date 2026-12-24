//! Histories for tests.

use gud_graph::model::{Ref, RefKind};
use gud_graph::{GraphModel, ModelBuilder, NewCommit, Oid};

pub fn oid(number: u32) -> Oid {
    Oid::from_hex(&format!("{number:08x}{:032x}", 0)).unwrap()
}

type Label<'a> = (RefKind, &'a str);

/// Commits with their subject, author and labels, the newest first. Each is the
/// parent of the one before it, and they are numbered from 1.
pub fn history(commits: &[(&str, &str, &[Label])]) -> GraphModel {
    let labels = commits.iter().zip(1..).flat_map(|((_, _, labels), number)| {
        labels.iter().map(move |(kind, name)| (oid(number), Ref { kind: *kind, name: (*name).into() }))
    });
    let mut builder = ModelBuilder::new(Some(oid(1)), None, Vec::new(), labels.collect::<Vec<_>>());
    for ((subject, author, _), number) in commits.iter().zip(1..) {
        let parents = [oid(number + 1)];
        builder.push(&NewCommit {
            oid: oid(number),
            parents: if number as usize == commits.len() { &[] } else { &parents },
            author_name: author,
            author_email: "",
            time: 0,
            subject,
        });
    }
    builder.finish(true)
}
