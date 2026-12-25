//! Which lines the sidebar has, without drawing them.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::SharedString;

use crate::app::Data;

/// A part of the sidebar with a heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Branches,
    Remotes,
    Stashes,
    Tags,
    Worktrees,
    Submodules,
    Pulls,
    Issues,
    Jira,
    Trello,
}

impl Section {
    /// Its name in what is remembered, which both interfaces share.
    pub fn id(self) -> &'static str {
        match self {
            Self::Branches => "branches",
            Self::Remotes => "remote",
            Self::Stashes => "stashes",
            Self::Tags => "tags",
            Self::Worktrees => "worktrees",
            Self::Submodules => "submodules",
            Self::Pulls => "pulls",
            Self::Issues => "issues",
            Self::Jira => "jira",
            Self::Trello => "trello",
        }
    }
}

/// One line. An `index` is a place in one of the lists of [`Data`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Head {
        section: Section,
        /// None while the list is not loaded.
        count: Option<usize>,
        open: bool,
    },
    Remote {
        name: SharedString,
        /// None when only its branches are left.
        index: Option<usize>,
        count: usize,
        open: bool,
    },
    /// Branches whose names begin alike.
    Folder {
        /// None for local branches.
        remote: Option<SharedString>,
        path: SharedString,
        depth: usize,
        count: usize,
        open: bool,
    },
    Item {
        section: Section,
        index: usize,
        depth: usize,
    },
    /// Says why there is nothing in the section.
    Empty(Section),
    /// All of a section that comes from a server. It draws itself.
    Panel(Section),
    /// The end of a section, with the line below it.
    End {
        open: bool,
    },
    /// The filter finds nothing.
    NoMatch,
    /// Offers to connect a tracker.
    Connect,
}

/// Which line it is, also after the lists have changed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Head(Section),
    Remote(SharedString),
    Folder(Option<SharedString>, SharedString),
    /// What stays as long as it is the same one: a name, a path, or for a stash
    /// its commit. Before it the remote of a remote branch.
    Item(Section, String, String),
}

fn list<T>(list: &Option<Arc<Vec<T>>>) -> &[T] {
    list.as_ref().map_or(&[], |list| list.as_slice())
}

/// The last part of a name.
pub fn leaf(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, leaf)| leaf)
}

/// See [`Key::Item`].
fn item(data: &Data, section: Section, index: usize) -> Option<(&str, &str)> {
    let name = match section {
        Section::Branches => &list(&data.branches).get(index)?.name,
        Section::Remotes => {
            let branch = list(&data.remote_branches).get(index)?;
            return Some((&branch.remote, &branch.name));
        }
        Section::Stashes => &list(&data.stashes).get(index)?.oid,
        Section::Tags => &list(&data.tags).get(index)?.name,
        Section::Worktrees => &list(&data.worktrees).get(index)?.path,
        Section::Submodules => &list(&data.submodules).get(index)?.path,
        _ => return None,
    };
    Some(("", name))
}

impl Row {
    /// None for what the keyboard passes by.
    pub fn key(&self, data: &Data) -> Option<Key> {
        Some(match self {
            Self::Head { section, .. } => Key::Head(*section),
            Self::Remote { name, .. } => Key::Remote(name.clone()),
            Self::Folder { remote, path, .. } => Key::Folder(remote.clone(), path.clone()),
            Self::Item { section, index, .. } => {
                let (remote, name) = item(data, *section, *index)?;
                Key::Item(*section, remote.to_owned(), name.to_owned())
            }
            Self::Empty(_) | Self::Panel(_) | Self::End { .. } | Self::NoMatch | Self::Connect => {
                return None
            }
        })
    }

    /// Compares without making a key: a list can be long.
    pub fn is(&self, key: &Key, data: &Data) -> bool {
        match (self, key) {
            (Self::Head { section, .. }, Key::Head(other)) => section == other,
            (Self::Remote { name, .. }, Key::Remote(other)) => name == other,
            (Self::Folder { remote, path, .. }, Key::Folder(other_remote, other)) => {
                path == other && remote == other_remote
            }
            (Self::Item { section, index, .. }, Key::Item(other, remote, name)) => {
                section == other && item(data, *section, *index) == Some((remote, name))
            }
            _ => false,
        }
    }

    pub fn is_head(&self, of: Section) -> bool {
        matches!(self, Self::Head { section, .. } if *section == of)
    }

    /// Whether the keyboard stops here.
    pub fn is_stop(&self) -> bool {
        !matches!(self, Self::Empty(_) | Self::Panel(_) | Self::End { .. } | Self::NoMatch | Self::Connect)
    }

    /// Whether it is open, for what opens and closes.
    pub fn open(&self) -> Option<bool> {
        match self {
            Self::Head { open, .. } | Self::Remote { open, .. } | Self::Folder { open, .. } => Some(*open),
            _ => None,
        }
    }

    /// How deep it is, counted from the headings.
    pub fn level(&self) -> usize {
        match self {
            Self::Remote { .. } => 1,
            Self::Folder { depth, .. } | Self::Item { depth, .. } => depth + 1,
            _ => 0,
        }
    }
}

/// What a folder is remembered as while it is closed.
pub fn folder_key(remote: Option<&str>, path: &str) -> String {
    match remote {
        Some(remote) => format!("{remote}:{path}"),
        None => path.to_owned(),
    }
}

pub fn remote_key(name: &str) -> String {
    format!("remote:{name}")
}

/// Names form folders at their slashes: `feat/a` is in `feat`.
#[derive(Default)]
struct Folder<'a> {
    path: &'a str,
    folders: Vec<usize>,
    items: Vec<usize>,
    /// Of all in it, also further down.
    count: usize,
    parent: usize,
}

/// The first one is the outermost. Within each, everything is in the order it
/// came.
fn folders<'a>(names: impl IntoIterator<Item = (usize, &'a str)>) -> Vec<Folder<'a>> {
    let mut folders = vec![Folder::default()];
    let mut places: HashMap<&str, usize> = HashMap::new();
    for (index, name) in names {
        let path = name.rsplit_once('/').map(|(path, _)| path);
        let known = path.map_or(Some(0), |path| places.get(path).copied());
        let place = known.unwrap_or_else(|| {
            let path = path.unwrap_or_default();
            let ends = path.match_indices('/').map(|(at, _)| at).chain([path.len()]);
            ends.fold(0, |parent, end| {
                let path = path.get(..end).unwrap_or_default();
                *places.entry(path).or_insert_with(|| {
                    let place = folders.len();
                    folders.push(Folder { path, parent, ..Folder::default() });
                    if let Some(parent) = folders.get_mut(parent) {
                        parent.folders.push(place);
                    }
                    place
                })
            })
        });
        if let Some(folder) = folders.get_mut(place) {
            folder.items.push(index);
        }
    }
    // Every folder comes after the one it is in.
    for place in (0..folders.len()).rev() {
        let Some(folder) = folders.get_mut(place) else { continue };
        folder.count += folder.items.len();
        let (count, parent) = (folder.count, folder.parent);
        if let Some(parent) = folders.get_mut(parent).filter(|_| place > 0) {
            parent.count += count;
        }
    }
    folders
}

/// A text as it is compared: letter for letter, so that what is typed and what
/// is searched turn out the same. As a whole, a Greek word ends differently.
fn lower(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase).map(|letter| if letter == 'ς' { 'σ' } else { letter })
}

/// What was typed into the filter, for [`Look`].
pub fn looked_for(text: &str) -> String {
    lower(text.trim()).collect()
}

/// Made by [`looked_for`], looked for as a whole.
struct Filter<'a> {
    text: &'a str,
    buffer: String,
}

impl Filter<'_> {
    fn finds(&mut self, parts: &[&str]) -> bool {
        if self.text.is_empty() {
            return true;
        }
        self.buffer.clear();
        for part in parts {
            self.buffer.extend(lower(part));
        }
        self.buffer.contains(self.text)
    }

    fn all<'a, T: 'a, const N: usize>(
        &mut self,
        list: &'a Option<Arc<Vec<T>>>,
        text: impl Fn(&'a T) -> [&'a str; N],
    ) -> Vec<usize> {
        let list = list.iter().flat_map(|list| list.iter()).enumerate();
        list.filter(|(_, item)| self.finds(&text(item))).map(|(index, _)| index).collect()
    }
}

/// Everything the lines depend on.
pub struct Look<'a> {
    pub data: &'a Data,
    /// See [`looked_for`]. While there is one, everything it finds is shown,
    /// whatever is closed.
    pub filter: &'a str,
    /// The sections that are open.
    pub open: &'a BTreeSet<String>,
    /// The folders and remotes that are closed.
    pub closed: &'a BTreeSet<String>,
    /// Sections for what is on servers, with how much there is as far as that
    /// is known.
    pub servers: &'a [(Section, Option<usize>)],
    /// Whether to offer to connect a tracker.
    pub connect: bool,
}

impl Look<'_> {
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let data = self.data;
        let mut filter = Filter { text: self.filter, buffer: String::new() };

        let found = filter.all(&data.branches, |branch| [branch.name.as_str()]);
        if self.head(Section::Branches, found.len(), len(&data.branches), &mut rows) {
            if len(&data.branches) == Some(0) {
                rows.push(Row::Empty(Section::Branches));
            }
            let names = found.iter().filter_map(|at| Some((*at, item(data, Section::Branches, *at)?.1)));
            self.tree(Section::Branches, None, &folders(names), 0, &mut rows);
        }
        self.end(Section::Branches, &mut rows);

        self.remotes(&mut filter, &mut rows);

        let found = filter.all(&data.stashes, |stash| [stash.subject.as_str()]);
        self.flat(Section::Stashes, found, len(&data.stashes), &mut rows);
        let found = filter.all(&data.tags, |tag| [tag.name.as_str()]);
        self.flat(Section::Tags, found, len(&data.tags), &mut rows);
        // A line break is in no text that can be typed here.
        let found = filter.all(&data.worktrees, |worktree| {
            [worktree.branch.as_deref().unwrap_or_default(), "\n", worktree.path.as_str()]
        });
        self.flat(Section::Worktrees, found, len(&data.worktrees), &mut rows);
        if !list(&data.submodules).is_empty() {
            let found = filter.all(&data.submodules, |submodule| [submodule.path.as_str()]);
            self.flat(Section::Submodules, found, len(&data.submodules), &mut rows);
        }

        if !self.filter.is_empty() {
            if rows.is_empty() {
                rows.push(Row::NoMatch);
            }
            return rows;
        }
        for (section, count) in self.servers {
            if self.head(*section, 0, *count, &mut rows) {
                rows.push(Row::Panel(*section));
            }
            self.end(*section, &mut rows);
        }
        if self.connect {
            rows.push(Row::Connect);
        }
        rows
    }

    fn is_open(&self, section: Section) -> bool {
        !self.filter.is_empty() || self.open.contains(section.id())
    }

    /// Whether what is in the section follows.
    fn head(&self, section: Section, found: usize, all: Option<usize>, rows: &mut Vec<Row>) -> bool {
        let filtered = !self.filter.is_empty();
        if filtered && found == 0 {
            return false;
        }
        let open = self.is_open(section);
        rows.push(Row::Head { section, count: all.map(|all| if filtered { found } else { all }), open });
        open
    }

    fn end(&self, section: Section, rows: &mut Vec<Row>) {
        // Nothing of it is there while the filter finds nothing in it.
        if !matches!(rows.last(), None | Some(Row::End { .. })) {
            rows.push(Row::End { open: self.is_open(section) });
        }
    }

    fn flat(&self, section: Section, found: Vec<usize>, all: Option<usize>, rows: &mut Vec<Row>) {
        if self.head(section, found.len(), all, rows) {
            if all == Some(0) {
                rows.push(Row::Empty(section));
            }
            rows.extend(found.into_iter().map(|index| Row::Item { section, index, depth: 0 }));
        }
        self.end(section, rows);
    }

    fn remotes(&self, filter: &mut Filter, rows: &mut Vec<Row>) {
        let section = Section::Remotes;
        let (remotes, branches) = (list(&self.data.remotes), list(&self.data.remote_branches));
        let found = filter.all(&self.data.remote_branches, |branch| [&branch.remote, "/", &branch.name]);
        // It counts branches: a remote without any is there, and is not nothing.
        let all = len(&self.data.remote_branches).filter(|all| *all > 0 || remotes.is_empty());
        if self.head(section, found.len(), all, rows) {
            // Each with its place in the list of remotes, and its branches.
            type Own<'a> = (&'a str, Option<usize>, Vec<(usize, &'a str)>);
            let mut own: Vec<Own> = Vec::new();
            let known = remotes.iter().enumerate();
            own.extend(known.map(|(index, remote)| (remote.name.as_str(), Some(index), Vec::new())));
            for index in found {
                let Some(branch) = branches.get(index) else { continue };
                let place = own.iter().position(|(name, ..)| *name == branch.remote).unwrap_or_else(|| {
                    own.push((&branch.remote, None, Vec::new()));
                    own.len() - 1
                });
                if let Some((.., names)) = own.get_mut(place) {
                    names.push((index, &branch.name));
                }
            }
            if own.is_empty() && self.data.remotes.is_some() {
                rows.push(Row::Empty(section));
            }
            for (name, index, names) in own {
                if !self.filter.is_empty() && names.is_empty() {
                    continue;
                }
                let open = !self.filter.is_empty() || !self.closed.contains(&remote_key(name));
                let count = names.len();
                let name = SharedString::from(name.to_owned());
                rows.push(Row::Remote { name: name.clone(), index, count, open });
                if open {
                    self.tree(section, Some(&name), &folders(names), 1, rows);
                }
            }
        }
        self.end(section, rows);
    }

    /// In each folder first what is in it, then its folders.
    fn tree(
        &self,
        section: Section,
        remote: Option<&SharedString>,
        folders: &[Folder],
        depth: usize,
        rows: &mut Vec<Row>,
    ) {
        // Not one function call in another: a name can have very many slashes.
        let mut next = vec![(0, depth)];
        while let Some((place, mut depth)) = next.pop() {
            let Some(folder) = folders.get(place) else { continue };
            if place > 0 {
                let open = !self.filter.is_empty()
                    || self.closed.is_empty()
                    || !self.closed.contains(&folder_key(remote.map(|name| name.as_str()), folder.path));
                rows.push(Row::Folder {
                    remote: remote.cloned(),
                    path: folder.path.to_owned().into(),
                    depth,
                    count: folder.count,
                    open,
                });
                if !open {
                    continue;
                }
                depth += 1;
            }
            rows.extend(folder.items.iter().map(|index| Row::Item { section, index: *index, depth }));
            next.extend(folder.folders.iter().rev().map(|place| (*place, depth)));
        }
    }
}

fn len<T>(list: &Option<Arc<Vec<T>>>) -> Option<usize> {
    list.as_ref().map(|list| list.len())
}

#[cfg(test)]
mod tests {
    use gud_git::{
        BranchInfo, RemoteBranchInfo, RemoteInfo, StashEntry, SubmoduleInfo, SubmoduleState, TagInfo,
        WorktreeInfo,
    };

    use super::*;

    fn branch(name: &str) -> BranchInfo {
        BranchInfo {
            name: name.into(),
            oid: "1".repeat(40),
            upstream: None,
            ahead: 0,
            behind: 0,
            is_current: name == "main",
            subject: "Something".into(),
        }
    }

    fn remote_branch(remote: &str, name: &str) -> RemoteBranchInfo {
        RemoteBranchInfo {
            name: name.into(),
            oid: "2".repeat(40),
            remote: remote.into(),
            subject: "Something".into(),
        }
    }

    fn some<T>(list: Vec<T>) -> Option<Arc<Vec<T>>> {
        Some(Arc::new(list))
    }

    fn data(branches: &[&str], remotes: &[&str], remote_branches: &[(&str, &str)]) -> Data {
        let remote = |name: &&str| RemoteInfo { name: name.to_string(), url: String::new() };
        Data {
            branches: some(branches.iter().copied().map(branch).collect()),
            remotes: some(remotes.iter().map(remote).collect()),
            remote_branches: some(remote_branches.iter().map(|(r, b)| remote_branch(r, b)).collect()),
            tags: some(Vec::new()),
            stashes: some(Vec::new()),
            worktrees: some(Vec::new()),
            submodules: some(Vec::new()),
            ..Data::default()
        }
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// The lines as text, without the ends of the sections.
    fn show(data: &Data, filter: &str, open: &[&str], closed: &[&str], servers: &[Section]) -> Vec<String> {
        let (open, closed) = (set(open), set(closed));
        let servers: Vec<_> = servers.iter().map(|section| (*section, None)).collect();
        let look = Look { data, filter, open: &open, closed: &closed, servers: &servers, connect: false };
        let arrow = |open: &bool| if *open { '▾' } else { '▸' };
        let rows = look.rows();
        for row in &rows {
            // Two ways to tell which line it is.
            let key = row.key(data);
            assert_eq!(key.is_some(), row.is_stop());
            if let Some(key) = key {
                assert_eq!(rows.iter().filter(|other| other.is(&key, data)).count(), 1, "{key:?}");
                assert!(row.is(&key, data));
            }
        }
        let text = |row: &Row| {
            let text = match row {
                Row::Head { section, count, open } => {
                    let count = count.map(|count| format!(" {count}")).unwrap_or_default();
                    format!("{}{}{count}", arrow(open), section.id())
                }
                Row::Remote { name, count, open, .. } => format!("{}{name} {count}", arrow(open)),
                Row::Folder { path, count, open, .. } => format!("{}{path}/ {count}", arrow(open)),
                Row::Item { section, index, .. } => leaf(item(data, *section, *index).unwrap().1).to_owned(),
                Row::Empty(section) => format!("no {}", section.id()),
                Row::Panel(section) => format!("all {}", section.id()),
                Row::NoMatch => "nothing".into(),
                Row::Connect => "connect".into(),
                Row::End { .. } => return None,
            };
            Some(" ".repeat(row.level()) + &text)
        };
        rows.iter().filter_map(text).collect()
    }

    #[test]
    fn names_form_folders_at_their_slashes() {
        let data = data(&["main", "feat/a", "feat/ui/b", "fix/a"], &[], &[]);
        assert_eq!(
            show(&data, "", &["branches"], &[], &[])[..8],
            ["▾branches 4", " main", " ▾feat/ 2", "  a", "  ▾feat/ui/ 1", "   b", " ▾fix/ 1", "  a"]
        );
    }

    #[test]
    fn a_closed_folder_says_how_many_are_in_it() {
        let data = data(&["feat/a", "feat/ui/b"], &["origin"], &[("origin", "feat/a"), ("origin", "main")]);
        let lines = |closed: &[&str]| show(&data, "", &["branches", "remote"], closed, &[]);
        assert_eq!(
            lines(&["feat"])[..7],
            ["▾branches 2", " ▸feat/ 2", "▾remote 2", " ▾origin 2", "  main", "  ▾feat/ 1", "   a"],
            "the folder of a remote is another one"
        );
        assert_eq!(lines(&["origin:feat"])[5..9], ["▾remote 2", " ▾origin 2", "  main", "  ▸feat/ 1"]);
        assert_eq!(lines(&["remote:origin"])[5..7], ["▾remote 2", " ▸origin 2"]);
    }

    #[test]
    fn a_remote_without_branches_is_there() {
        let data = data(&[], &["origin", "new"], &[("origin", "main"), ("gone", "x")]);
        assert_eq!(
            show(&data, "", &["remote"], &[], &[])[1..7],
            ["▾remote 2", " ▾origin 1", "  main", " ▾new 0", " ▾gone 1", "  x"]
        );
        let alone = self::data(&[], &["new"], &[]);
        assert_eq!(show(&alone, "", &["remote"], &[], &[])[1..3], ["▾remote", " ▾new 0"]);
    }

    #[test]
    fn a_section_without_anything_says_so() {
        let data = data(&[], &[], &[]);
        let all = ["branches", "remote", "stashes", "tags", "worktrees", "submodules"];
        assert_eq!(
            show(&data, "", &all, &[], &[]),
            [
                "▾branches 0",
                "no branches",
                "▾remote 0",
                "no remote",
                "▾stashes 0",
                "no stashes",
                "▾tags 0",
                "no tags",
                "▾worktrees 0",
                "no worktrees"
            ],
            "submodules only when there are some"
        );
        let nothing = Data::default();
        assert_eq!(
            show(&nothing, "", &all[..3], &[], &[])[..3],
            ["▾branches", "▾remote", "▾stashes"],
            "loading"
        );
    }

    #[test]
    fn a_filter_shows_what_it_finds_and_nothing_else() {
        let mut data = data(
            &["main", "Feat/a", "feat/b"],
            &["origin", "other"],
            &[("origin", "feat/a"), ("origin", "main"), ("other", "main")],
        );
        data.stashes = some(vec![StashEntry {
            index: "stash@{0}".into(),
            oid: "3".repeat(40),
            subject: "WIP on feat/a: x".into(),
        }]);
        data.tags = some(vec![TagInfo {
            name: "v1".into(),
            annotated: false,
            oid: String::new(),
            subject: String::new(),
            date: String::new(),
        }]);
        data.worktrees = some(vec![WorktreeInfo {
            path: "C:/src/feat/app".into(),
            head_oid: String::new(),
            branch: None,
            prunable: None,
            is_main: true,
        }]);
        data.submodules = some(vec![SubmoduleInfo {
            path: "libs/feat".into(),
            oid: String::new(),
            state: SubmoduleState::InSync,
            describe: None,
        }]);
        // Closed, but what it finds shows.
        assert_eq!(
            show(&data, "feat/a", &[], &["Feat", "remote:origin"], &[Section::Pulls]),
            [
                "▾branches 1",
                " ▾Feat/ 1",
                "  a",
                "▾remote 1",
                " ▾origin 1",
                "  ▾feat/ 1",
                "   a",
                "▾stashes 1",
                &format!(" {}", "3".repeat(40)),
                "▾worktrees 1",
                " app",
            ]
        );
        assert_eq!(show(&data, "origin/m", &[], &[], &[]), ["▾remote 1", " ▾origin 1", "  main"]);
        assert_eq!(show(&data, "libs", &[], &[], &[]), ["▾submodules 1", " feat"]);
        assert_eq!(show(&data, "feat a", &[], &[], &[]), ["nothing"], "one text, not words");
    }

    #[test]
    fn capitals_make_no_difference() {
        let data = data(&["ΟΔΟΣ", "île/Été"], &[], &[]);
        for (typed, found) in
            [("ΟΔΟΣ", "ΟΔΟΣ"), (" οδος ", "ΟΔΟΣ"), ("οδοσ", "ΟΔΟΣ"), ("ÉTÉ", "Été"), ("ÎLE/É", "Été")]
        {
            let lines = show(&data, &looked_for(typed), &[], &[], &[]);
            assert_eq!(lines.last().map(|line| line.trim()), Some(found), "{typed}");
        }
    }

    #[test]
    fn what_is_on_servers_comes_last() {
        let data = data(&[], &[], &[]);
        let lines = show(&data, "", &["pulls"], &[], &[Section::Pulls, Section::Issues]);
        assert_eq!(lines[5..], ["▾pulls", "all pulls", "▸issues"]);
    }

    #[test]
    fn a_name_with_very_many_slashes_is_shown() {
        let name = "a/".repeat(2_000) + "b";
        let data = data(&[&name], &[], &[]);
        assert_eq!(
            show(&data, "", &["branches"], &["a/".repeat(9).trim_end_matches('/')], &[]).len(),
            1 + 9 + 4
        );
    }

    /// `cargo test --release -p gitgud-native --lib sidebar -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints how long it takes"]
    fn measure() {
        let names: Vec<String> = (0..10_000)
            .map(|at| format!("team-{:02}/feature-{:03}/ticket-{at:05}", at % 40, at % 900))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let remote: Vec<_> = names.iter().map(|name| ("origin", *name)).collect();
        let data = data(&names, &["origin"], &remote);
        let (open, closed) = (set(&["branches", "remote"]), set(&["team-01/feature-001"]));
        for filter in ["", "9", "ticket-0123", "nothing at all"] {
            let look =
                Look { data: &data, filter, open: &open, closed: &closed, servers: &[], connect: false };
            let times: Vec<_> = (0..20)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let count = look.rows().len();
                    (start.elapsed(), count)
                })
                .collect();
            let (least, most) = (times.iter().min().unwrap(), times.iter().max().unwrap());
            println!("{filter:?}: {} lines in {:?} to {:?}", least.1, least.0, most.0);
        }
    }
}
