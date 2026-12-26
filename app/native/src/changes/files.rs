//! Lists of files below each other that the keyboard goes through as one, and
//! where in them it is. Without drawing.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::KeyDownEvent;

use crate::ui::{SortedFiles, TreeRow};

/// More files than this are put into folders on another thread.
pub const MANY: usize = 1000;

/// The files of one list. There can be 50,000, so nobody copies them.
pub trait Paths: Send + Sync {
    fn count(&self) -> usize;
    /// With `/` between its parts.
    fn path(&self, index: usize) -> &str;
}

struct FileList {
    paths: Arc<dyn Paths>,
    /// None when each line is a file with its whole path.
    tree: Option<Tree>,
    /// Only its heading is shown.
    folded: bool,
}

struct Tree {
    sorted: SortedFiles,
    rows: Vec<TreeRow>,
}

impl FileList {
    fn len(&self) -> usize {
        if self.folded {
            return 0;
        }
        self.tree.as_ref().map_or_else(|| self.paths.count(), |tree| tree.rows.len())
    }

    fn row(&self, line: usize) -> Option<TreeRow> {
        match &self.tree {
            _ if self.folded => None,
            Some(tree) => tree.rows.get(line).cloned(),
            None => (line < self.paths.count()).then_some(TreeRow::File { index: line, depth: 0 }),
        }
    }

    fn key(&self, line: usize) -> Option<Key> {
        Some(match self.row(line)? {
            TreeRow::Folder { path, .. } => Key::Folder(path.to_string()),
            TreeRow::File { index, .. } => Key::File(self.paths.path(index).to_owned()),
        })
    }

    fn is(&self, row: &TreeRow, key: &Key) -> bool {
        match (row, key) {
            (TreeRow::Folder { path, .. }, Key::Folder(wanted)) => path.as_str() == wanted,
            (TreeRow::File { index, .. }, Key::File(wanted)) => self.paths.path(*index) == wanted,
            _ => false,
        }
    }

    fn find(&self, key: &Key) -> Option<usize> {
        match &self.tree {
            _ if self.folded => None,
            Some(tree) => tree.rows.iter().position(|row| self.is(row, key)),
            None => (0..self.paths.count()).find(|&index| self.is(&TreeRow::File { index, depth: 0 }, key)),
        }
    }
}

/// What a line shows. It stays the same when lines before it come and go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    File(String),
    Folder(String),
}

/// The line the keyboard is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub list: usize,
    pub line: usize,
    pub key: Key,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

/// What a key does in a list of files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Step(Step),
    /// Closes a folder, or goes to the one the line is in.
    Out,
    /// Opens a folder, or goes to the first line in it.
    In,
    Enter,
    Space,
    Menu,
}

impl Pressed {
    pub fn of(event: &KeyDownEvent) -> Option<Self> {
        let held = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if held.shift && !held.control && !held.alt && !held.platform && key == "f10" {
            return Some(Self::Menu);
        }
        if held.modified() {
            return None;
        }
        Some(match key {
            "up" => Self::Step(Step::Up),
            "down" => Self::Step(Step::Down),
            "pageup" => Self::Step(Step::PageUp),
            "pagedown" => Self::Step(Step::PageDown),
            "home" => Self::Step(Step::First),
            "end" => Self::Step(Step::Last),
            "left" => Self::Out,
            "right" => Self::In,
            "enter" => Self::Enter,
            "space" => Self::Space,
            "menu" => Self::Menu,
            _ => return None,
        })
    }
}

#[derive(Default)]
pub struct Files(Vec<FileList>);

impl Files {
    /// Sorting takes its time with [`MANY`] files.
    pub fn new(lists: Vec<Arc<dyn Paths>>, in_folders: bool, closed: &HashSet<String>) -> Self {
        let list = |paths: Arc<dyn Paths>| {
            let tree = in_folders.then(|| {
                let sorted = SortedFiles::new((0..paths.count()).map(|index| paths.path(index)));
                Tree { rows: sorted.rows(closed), sorted }
            });
            FileList { paths, tree, folded: false }
        };
        Self(lists.into_iter().map(list).collect())
    }

    /// Other folders are closed now.
    pub fn close(&mut self, closed: &HashSet<String>) {
        for tree in self.0.iter_mut().filter_map(|list| list.tree.as_mut()) {
            tree.rows = tree.sorted.rows(closed);
        }
    }

    /// Shows the lines of all lists but these.
    pub fn fold(&mut self, folded: &HashSet<usize>) {
        self.0.iter_mut().enumerate().for_each(|(at, list)| list.folded = folded.contains(&at));
    }

    pub fn len(&self, list: usize) -> usize {
        self.0.get(list).map_or(0, FileList::len)
    }

    pub fn row(&self, list: usize, line: usize) -> Option<TreeRow> {
        self.0.get(list)?.row(line)
    }

    pub fn at(&self, list: usize, line: usize) -> Option<Cursor> {
        Some(Cursor { list, line, key: self.0.get(list)?.key(line)? })
    }

    pub fn find(&self, list: usize, key: &Key) -> Option<Cursor> {
        Some(Cursor { list, line: self.0.get(list)?.find(key)?, key: key.clone() })
    }

    /// Where a step leads to. At the ends it stays where it is. `page` is how
    /// far Page Up and Page Down go.
    pub fn step(&self, from: Option<&Cursor>, step: Step, page: usize) -> Option<Cursor> {
        let all: usize = self.0.iter().map(FileList::len).sum();
        let last = all.checked_sub(1)?;
        let before = |list: usize| self.0.iter().take(list).map(FileList::len).sum::<usize>();
        let at = from.map(|cursor| before(cursor.list) + cursor.line);
        let to = match (step, at) {
            (Step::First, _) | (Step::Down | Step::PageDown, None) => 0,
            (Step::Last, _) | (Step::Up | Step::PageUp, None) => last,
            (Step::Up, Some(at)) => at.saturating_sub(1),
            (Step::Down, Some(at)) => at + 1,
            (Step::PageUp, Some(at)) => at.saturating_sub(page.max(1)),
            (Step::PageDown, Some(at)) => at + page.max(1),
        };
        let mut line = to.min(last);
        for (list, files) in self.0.iter().enumerate() {
            match line.checked_sub(files.len()) {
                Some(rest) => line = rest,
                None => return self.at(list, line),
            }
        }
        None
    }

    /// The folder a line is in.
    pub fn parent(&self, of: &Cursor) -> Option<Cursor> {
        let (Key::File(path) | Key::Folder(path)) = &of.key;
        // A repository in the repository ends with a slash.
        let (folder, _) = path.strip_suffix('/').unwrap_or(path).rsplit_once('/')?;
        self.find(of.list, &Key::Folder(folder.to_owned()))
    }

    /// The line after folders were closed: when they hide it, that of
    /// the closed folder it is in.
    pub fn after_closing(&self, old: &Cursor) -> Option<Cursor> {
        let same = self.find(old.list, &old.key);
        same.or_else(|| {
            let (Key::File(path) | Key::Folder(path)) = &old.key;
            path.match_indices('/')
                .filter_map(|(slash, _)| self.find(old.list, &Key::Folder(path.get(..slash)?.to_owned())))
                .next_back()
        })
    }

    /// The nearest other file in the same list, first further down, for when
    /// this one is about to go.
    pub fn neighbour(&self, of: &Cursor, but: impl Fn(&Key) -> bool) -> Option<Cursor> {
        let files = self.0.get(of.list)?;
        let fits = |line: usize| {
            let key = files.key(line)?;
            (matches!(key, Key::File(_)) && !but(&key)).then_some(Cursor { list: of.list, line, key })
        };
        (of.line + 1..files.len()).find_map(fits).or_else(|| (0..of.line).rev().find_map(fits))
    }

    /// The same line after the lists have changed. When it is gone, the one
    /// that took its place, or else the nearest.
    pub fn follow(&self, old: &Cursor) -> Option<Cursor> {
        if let Some(same) = self.find(old.list, &old.key) {
            return Some(same);
        }
        if let Some(last) = self.len(old.list).checked_sub(1) {
            return self.at(old.list, old.line.min(last));
        }
        let after = (old.list + 1..self.0.len()).find(|&list| self.len(list) > 0);
        if let Some(list) = after {
            return self.at(list, 0);
        }
        let before = (0..old.list).rev().find(|&list| self.len(list) > 0)?;
        self.at(before, self.len(before) - 1)
    }
}

/// What a key has done, or what is left to do for it.
#[derive(Debug, PartialEq, Eq)]
pub enum Does {
    Nothing,
    /// It moved, and this file should be shown.
    Show(Cursor),
    /// It moved.
    Moved,
    /// Shows the file, or the graph again if it is shown already.
    Toggle(Cursor),
    Space(Cursor),
    /// Closes the folder, or opens it.
    Fold(String, bool),
    Menu(Cursor),
}

/// Where the keyboard is.
#[derive(Default)]
pub struct Hand {
    pub at: Option<Cursor>,
    /// It moved with a key held down: the file is shown when that is released.
    waits: bool,
}

impl Hand {
    pub fn press(&mut self, files: &Files, pressed: Pressed, held: bool, page: usize) -> Does {
        let moved = match pressed {
            Pressed::Step(step) => files.step(self.at.as_ref(), step, page),
            // Which it does once, however long the key is down.
            Pressed::Enter | Pressed::Space | Pressed::Menu if held => None,
            _ => {
                let Some(at) = self.at.clone() else { return Does::Nothing };
                let closed = match files.row(at.list, at.line) {
                    Some(TreeRow::Folder { path, collapsed, .. }) => Some((path.to_string(), collapsed)),
                    _ => None,
                };
                match (pressed, closed) {
                    (Pressed::Enter, Some((path, closed))) => return Does::Fold(path, !closed),
                    (Pressed::Enter, None) => return Does::Toggle(at),
                    (Pressed::Space, None) => return Does::Space(at),
                    (Pressed::Menu, None) => return Does::Menu(at),
                    (Pressed::Out, Some((path, false))) => return Does::Fold(path, true),
                    (Pressed::Out, _) => files.parent(&at),
                    (Pressed::In, Some((path, true))) => return Does::Fold(path, false),
                    (Pressed::In, Some(_)) => files.step(Some(&at), Step::Down, page),
                    _ => None,
                }
            }
        };
        let Some(to) = moved else { return Does::Nothing };
        let is_file = matches!(to.key, Key::File(_));
        self.at = Some(to.clone());
        self.waits = held;
        if is_file && !held {
            Does::Show(to)
        } else {
            Does::Moved
        }
    }

    /// The key is up again, or somebody else has the keyboard now. Gives back
    /// the file to show.
    pub fn release(&mut self) -> Option<Cursor> {
        let waits = std::mem::take(&mut self.waits);
        self.at.clone().filter(|at| waits && matches!(at.key, Key::File(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Paths for Vec<String> {
        fn count(&self) -> usize {
            self.len()
        }

        fn path(&self, index: usize) -> &str {
            &self[index]
        }
    }

    fn files(lists: &[&[&str]], in_folders: bool, closed: &[&str]) -> Files {
        let list = |paths: &&[&str]| -> Arc<dyn Paths> {
            Arc::new(paths.iter().map(|path| path.to_string()).collect::<Vec<_>>())
        };
        Files::new(
            lists.iter().map(list).collect(),
            in_folders,
            &closed.iter().map(|path| path.to_string()).collect(),
        )
    }

    fn name(cursor: Option<Cursor>) -> String {
        match cursor {
            Some(Cursor { list, key: Key::File(path), .. }) => format!("{list} {path}"),
            Some(Cursor { list, key: Key::Folder(path), .. }) => format!("{list} {path}/"),
            None => "nowhere".into(),
        }
    }

    /// Goes there step by step.
    fn walk(files: &Files, steps: &[Step]) -> Vec<String> {
        let mut at = None;
        let one = |step: &Step| {
            at = files.step(at.as_ref(), *step, 10);
            name(at.clone())
        };
        steps.iter().map(one).collect()
    }

    #[test]
    fn the_keyboard_goes_through_both_lists() {
        use Step::*;
        let both = files(&[&["b", "a"], &["c"]], false, &[]);
        assert_eq!(walk(&both, &[Down, Down, Down, Down, Up]), ["0 b", "0 a", "1 c", "1 c", "0 a"]);
        assert_eq!(walk(&both, &[Up, First, Up, Last, PageUp]), ["1 c", "0 b", "0 b", "1 c", "0 b"]);
        let one = files(&[&[], &["c"]], false, &[]);
        assert_eq!(walk(&one, &[Down, Down]), ["1 c", "1 c"]);
        assert_eq!(walk(&files(&[&[], &[]], false, &[]), &[Down]), ["nowhere"]);
    }

    #[test]
    fn folders_are_lines_too() {
        use Step::*;
        let tree = files(&[&["src/a", "z", "src/ui/b"]], true, &[]);
        assert_eq!(
            walk(&tree, &[Down, Down, Down, Down, Down]),
            ["0 src/", "0 src/ui/", "0 src/ui/b", "0 src/a", "0 z"]
        );
        let deep = tree.find(0, &Key::File("src/ui/b".into())).unwrap();
        let parent = tree.parent(&deep).unwrap();
        assert_eq!(name(tree.parent(&parent)), "0 src/");
        assert_eq!(name(tree.parent(&tree.at(0, 0).unwrap())), "nowhere");
    }

    #[test]
    fn what_is_gone_makes_room_for_its_neighbour() {
        let follow = |old: (usize, usize), before: &[&[&str]], after: &[&[&str]]| {
            let old = files(before, false, &[]).at(old.0, old.1).unwrap();
            name(files(after, false, &[]).follow(&old))
        };
        let before: &[&[&str]] = &[&["a", "b", "c"], &["x"]];
        assert_eq!(follow((0, 2), before, &[&["c"], &["a", "b", "x"]]), "0 c", "it is still there");
        assert_eq!(follow((0, 1), before, &[&["a", "c"], &["b", "x"]]), "0 c", "the next one");
        assert_eq!(follow((0, 2), before, &[&["a", "b"], &["c", "x"]]), "0 b", "it was the last");
        assert_eq!(follow((0, 0), before, &[&[], &["a", "x"]]), "1 a", "nothing is left there");
        assert_eq!(follow((1, 0), before, &[&["a", "b"], &[]]), "0 b");
        assert_eq!(follow((1, 0), before, &[&[], &[]]), "nowhere");
    }

    #[test]
    fn closing_a_folder_leaves_its_line() {
        let mut tree = files(&[&["src/a", "src/b", "z"]], true, &[]);
        assert_eq!(tree.len(0), 4);
        tree.close(&HashSet::from(["src".to_owned()]));
        assert_eq!(tree.len(0), 2);
        assert!(matches!(tree.row(0, 0), Some(TreeRow::Folder { collapsed: true, files: 2, .. })));
    }

    #[test]
    fn a_folded_list_is_passed_by() {
        use Step::*;
        let mut all = files(&[&["a"], &["b"], &["c"]], false, &[]);
        let on = all.at(1, 0).unwrap();
        all.fold(&HashSet::from([1]));
        assert_eq!(walk(&all, &[Down, Down, Down, Up]), ["0 a", "2 c", "2 c", "0 a"]);
        assert_eq!(name(all.follow(&on)), "2 c");
        all.fold(&HashSet::new());
        assert_eq!(name(all.follow(&on)), "1 b");
    }

    #[test]
    fn a_file_in_a_closed_folder_is_at_that_folder() {
        let paths: &[&str] = &["src/ui/a", "src/b", "z"];
        let old = files(&[paths], true, &[]);
        let at = |path: &str| old.find(0, &Key::File(path.into())).unwrap();
        let after = |path, closed| name(files(&[paths], true, closed).after_closing(&at(path)));
        assert_eq!(after("src/ui/a", &["src/ui"]), "0 src/ui/");
        assert_eq!(after("src/ui/a", &["src", "src/ui"]), "0 src/");
        assert_eq!(after("z", &["src"]), "0 z");
    }

    #[test]
    fn the_neighbour_of_a_file_is_the_next_one_that_stays() {
        let tree = files(&[&["a/1", "a/2", "b/3"], &["x"]], true, &[]);
        let from = |path: &str, but: &str| {
            let at = tree.find(0, &Key::File(path.into())).unwrap();
            name(tree.neighbour(&at, |key| *key == Key::File(but.into())))
        };
        assert_eq!(from("a/1", ""), "0 a/2");
        assert_eq!(from("a/1", "a/2"), "0 b/3", "past the folder and what goes too");
        assert_eq!(from("b/3", ""), "0 a/2", "the last one");
        assert_eq!(name(tree.neighbour(&tree.at(1, 0).unwrap(), |_| false)), "nowhere");
    }

    #[test]
    fn a_held_key_shows_only_where_it_stops() {
        let flat = files(&[&["a", "b", "c", "d"]], false, &[]);
        let down = Pressed::Step(Step::Down);
        let mut hand = Hand::default();
        assert_eq!(hand.press(&flat, down, false, 10), Does::Show(flat.at(0, 0).unwrap()));
        assert_eq!(hand.release(), None, "it is shown already");
        assert_eq!(hand.press(&flat, down, true, 10), Does::Moved);
        assert_eq!(hand.press(&flat, down, true, 10), Does::Moved);
        assert_eq!(name(hand.release()), "0 c");
        assert_eq!(hand.release(), None);
        assert_eq!(hand.press(&flat, Pressed::Space, true, 10), Does::Nothing, "once for each press");
    }

    #[test]
    fn left_and_right_go_through_folders() {
        let mut tree = files(&[&["src/a"]], true, &[]);
        let mut hand = Hand { at: tree.at(0, 1), waits: false };
        assert_eq!(hand.press(&tree, Pressed::In, false, 10), Does::Nothing);
        assert_eq!(hand.press(&tree, Pressed::Out, false, 10), Does::Moved);
        assert_eq!(name(hand.at.clone()), "0 src/");
        assert_eq!(hand.press(&tree, Pressed::Space, false, 10), Does::Nothing);
        assert_eq!(hand.press(&tree, Pressed::Out, false, 10), Does::Fold("src".into(), true));
        tree.close(&HashSet::from(["src".to_owned()]));
        assert_eq!(hand.press(&tree, Pressed::Enter, false, 10), Does::Fold("src".into(), false));
        assert_eq!(hand.press(&tree, Pressed::In, false, 10), Does::Fold("src".into(), false));
        tree.close(&HashSet::new());
        assert_eq!(hand.press(&tree, Pressed::In, false, 10), Does::Show(tree.at(0, 1).unwrap()));
    }

    /// `cargo test --release -p gitgud-native --lib files::tests::measure -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints how long it takes"]
    fn measure() {
        let paths: Vec<String> =
            (0..50_000).map(|at| format!("part-{:02}/module_{:03}/{at:05}.txt", at % 40, at % 900)).collect();
        let paths: Arc<dyn Paths> = Arc::new(paths);
        for in_folders in [false, true] {
            for _ in 0..5 {
                let start = std::time::Instant::now();
                let files = Files::new(vec![paths.clone()], in_folders, &HashSet::new());
                let made = start.elapsed();
                let last = files.step(None, Step::Last, 10);
                let step = files.step(last.as_ref(), Step::Up, 10).unwrap();
                let walked = start.elapsed() - made;
                assert!(files.follow(&step).is_some());
                let followed = start.elapsed() - made - walked;
                println!("folders {in_folders}: {made:?}, two steps {walked:?}, followed {followed:?}");
            }
        }
    }
}
