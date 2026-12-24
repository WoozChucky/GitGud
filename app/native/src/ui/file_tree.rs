use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, App, ElementId, Pixels, Role, SharedString,
    UniformListScrollHandle, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};

use super::press::{focus_of, is_ringed};
use super::{Order, SCROLLBAR};
use crate::theme::tokens;

/// A line of a tree of files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeRow {
    Folder {
        /// With its parents, separated by `/`.
        path: SharedString,
        name: SharedString,
        depth: usize,
        /// Of all files in it, also those further down.
        files: usize,
        collapsed: bool,
    },
    File {
        /// Its place in the list the tree was made from.
        index: usize,
        depth: usize,
    },
}

/// A folder while the files are sorted.
#[derive(Default)]
struct Node<'a> {
    folders: BTreeMap<&'a str, Node<'a>>,
    files: Vec<(usize, &'a str)>,
}

/// A line, and how many follow that are in it.
struct Line {
    row: TreeRow,
    inside: usize,
}

impl Node<'_> {
    /// Adds the lines of this folder, and says how many files they are.
    fn add_to(self, lines: &mut Vec<Line>, before: &str, depth: usize, order: &Order) -> usize {
        let mut count = self.files.len();
        let mut folders: Vec<_> = self.folders.into_iter().collect();
        folders.sort_by_cached_key(|(name, _)| order.key(name));
        for (name, node) in folders {
            let path = format!("{before}{name}");
            let at = lines.len();
            // Its numbers are known once what is in it was added.
            let row = TreeRow::Folder {
                path: path.clone().into(),
                name: name.to_owned().into(),
                depth,
                files: 0,
                collapsed: false,
            };
            lines.push(Line { row, inside: 0 });
            let files_in_it = node.add_to(lines, &(path + "/"), depth + 1, order);
            count += files_in_it;
            let end = lines.len();
            if let Some(line) = lines.get_mut(at) {
                line.inside = end - at - 1;
                if let TreeRow::Folder { files, .. } = &mut line.row {
                    *files = files_in_it;
                }
            }
        }
        let mut files = self.files;
        // Two names that count as the same still have an order.
        files.sort_by_cached_key(|(_, name)| (order.key(name), *name));
        lines.extend(
            files.into_iter().map(|(index, _)| Line { row: TreeRow::File { index, depth }, inside: 0 }),
        );
        count
    }
}

/// Files in their folders: in each first its folders, then its files, both in
/// the order of the user's language.
///
/// Sorting takes time with very many files (see `measure`), so where there can
/// be some it belongs on a background thread, once for each new list. Opening
/// and closing folders needs only [`SortedFiles::rows`], which is quick.
#[derive(Default)]
pub struct SortedFiles {
    lines: Vec<Line>,
}

impl SortedFiles {
    /// The paths have `/` between their parts.
    pub fn new<'a>(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut root = Node::default();
        for (index, path) in paths.into_iter().enumerate() {
            let mut node = &mut root;
            let (folders, name) = path.rsplit_once('/').map_or((None, path), |(all, name)| (Some(all), name));
            for folder in folders.into_iter().flat_map(|folders| folders.split('/')) {
                node = node.folders.entry(folder).or_default();
            }
            node.files.push((index, name));
        }
        let mut lines = Vec::new();
        root.add_to(&mut lines, "", 0, &Order::default());
        Self { lines }
    }

    /// The lines to show while these folders are closed.
    pub fn rows(&self, collapsed: &HashSet<String>) -> Vec<TreeRow> {
        let mut rows = Vec::with_capacity(self.lines.len());
        let mut lines = self.lines.iter();
        while let Some(line) = lines.next() {
            let mut row = line.row.clone();
            if let TreeRow::Folder { path, collapsed: closed, .. } = &mut row {
                *closed = collapsed.contains(path.as_str());
                if *closed && line.inside > 0 {
                    lines.nth(line.inside - 1);
                }
            }
            rows.push(row);
        }
        rows
    }
}

type OnToggle = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type RenderFile = Rc<dyn Fn(usize, usize, &mut Window, &mut App) -> AnyElement>;

/// Shows files in their folders. Only the lines in view are made, so drawing a
/// hundred thousand costs as much as thirty; for the rest see [`SortedFiles`].
#[derive(IntoElement)]
pub struct FileTree {
    id: ElementId,
    rows: Rc<Vec<TreeRow>>,
    scroll: UniformListScrollHandle,
    on_toggle: OnToggle,
    render_file: RenderFile,
}

impl FileTree {
    /// `render_file` is given the place of the file in the list the rows were
    /// made from, and how deep it is; see [`FileTree::indent`]. A line has to
    /// be [`FileTree::LINE`] high.
    pub fn new(
        id: impl Into<ElementId>,
        rows: Rc<Vec<TreeRow>>,
        scroll: &UniformListScrollHandle,
        on_toggle: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
        render_file: impl Fn(usize, usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            rows,
            scroll: scroll.clone(),
            on_toggle: Rc::new(on_toggle),
            render_file: Rc::new(render_file),
        }
    }

    /// How high each line is.
    pub const LINE: Pixels = px(28.);

    pub fn indent(depth: usize) -> Pixels {
        px(12. + depth as f32 * 14.)
    }
}

fn folder(row: &TreeRow, on_toggle: OnToggle, window: &mut Window, cx: &mut App) -> AnyElement {
    let TreeRow::Folder { path, name, depth, files, collapsed } = row else {
        return gpui::Empty.into_any_element();
    };
    let tokens = tokens(cx);
    let id = ElementId::from(path.clone());
    let focus = focus_of(&id, window, cx);
    let ringed = is_ringed(&focus, window, cx);
    let path = path.clone();
    let line = div()
        .id(id)
        .test_support()
        .role(Role::TreeItem)
        .aria_label(name.clone())
        .aria_expanded(!collapsed)
        .aria_level(depth + 1)
        .track_focus(&focus.tab_stop(true))
        .relative()
        .w_full()
        .h(FileTree::LINE)
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(FileTree::indent(*depth))
        .pr(px(8.))
        .cursor_pointer()
        .text_color(tokens.fg_dim)
        .hover(|style| style.bg(tokens.wash_row))
        .on_click(move |_, window, cx| on_toggle(&path, window, cx))
        .child(div().flex_none().w(px(14.)).text_center().text_color(tokens.fg_faint).child(if *collapsed {
            "▸"
        } else {
            "▾"
        }))
        .child(div().flex_1().min_w_0().truncate().child(format!("{name}/")))
        .child(
            div().flex_none().text_size(tokens.text_xs).text_color(tokens.fg_faint).child(files.to_string()),
        )
        .when(ringed, |this| {
            this.child(div().absolute().inset_0().border_1().border_color(tokens.accent_line))
        });
    line.into_any_element()
}

impl RenderOnce for FileTree {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (rows, on_toggle, render_file) = (self.rows, self.on_toggle, self.render_file);
        let count = rows.len();
        let seen = self.scroll.0.borrow().base_handle.clone();
        let list = uniform_list("lines", count, move |range, window, cx| {
            // The bar has a place of its own, but only when there is one.
            let height = seen.bounds().size.height;
            let bar = height > px(0.) && FileTree::LINE * count as f32 > height;
            let lines = rows.get(range).unwrap_or_default().iter();
            lines
                .map(|row| match row {
                    TreeRow::File { index, depth } => render_file(*index, *depth, window, cx),
                    TreeRow::Folder { .. } => folder(row, on_toggle.clone(), window, cx),
                })
                .map(|line| div().w_full().when(bar, |this| this.pr(SCROLLBAR)).child(line))
                .collect()
        });
        div()
            .id(self.id)
            .role(Role::Tree)
            .relative()
            .size_full()
            .child(list.size_full().track_scroll(&self.scroll))
            .child(Scrollbar::vertical(&self.scroll))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(paths: &[&str], collapsed: &[&str]) -> Vec<String> {
        let collapsed = collapsed.iter().map(|path| path.to_string()).collect();
        SortedFiles::new(paths.iter().copied())
            .rows(&collapsed)
            .iter()
            .map(|row| match row {
                TreeRow::Folder { path, name, depth, files, collapsed } => {
                    let caret = if *collapsed { '▸' } else { '▾' };
                    format!("{depth}{caret}{name} {files} {path}")
                }
                TreeRow::File { index, depth } => format!("{depth} {}", paths[*index]),
            })
            .collect()
    }

    #[test]
    fn folders_come_before_files_and_both_in_order() {
        let paths = ["src/z.rs", "readme.md", "src/ui/b.rs", "Cargo.toml", "app/x", "src/ui/a.rs"];
        assert_eq!(
            lines(&paths, &[]),
            [
                "0▾app 1 app",
                "1 app/x",
                "0▾src 3 src",
                "1▾ui 2 src/ui",
                "2 src/ui/a.rs",
                "2 src/ui/b.rs",
                "1 src/z.rs",
                "0 Cargo.toml",
                "0 readme.md",
            ]
        );
    }

    #[test]
    fn a_collapsed_folder_still_counts_all_its_files() {
        let paths = ["a/b/c/1", "a/b/2", "a/3"];
        assert_eq!(lines(&paths, &["a"]), ["0▸a 3 a"]);
        assert_eq!(lines(&paths, &["a/b"]), ["0▾a 3 a", "1▸b 2 a/b", "1 a/3"]);
        assert!(lines(&[], &["a"]).is_empty());
    }

    #[test]
    fn folders_in_a_closed_folder_stay_as_they_were() {
        let paths = ["a/b/1", "a/c/2", "d/3"];
        assert_eq!(lines(&paths, &["a", "a/b"]), ["0▸a 2 a", "0▾d 1 d", "1 d/3"]);
        assert_eq!(
            lines(&paths, &["a/b"]),
            ["0▾a 2 a", "1▸b 1 a/b", "1▾c 1 a/c", "2 a/c/2", "0▾d 1 d", "1 d/3"]
        );
    }

    #[test]
    fn sorting_can_be_done_elsewhere() {
        let sorted = std::thread::spawn(|| SortedFiles::new(["b", "a"])).join().unwrap();
        assert_eq!(
            sorted.rows(&HashSet::new()),
            [TreeRow::File { index: 1, depth: 0 }, TreeRow::File { index: 0, depth: 0 }]
        );
    }

    /// `cargo test --release -p gitgud-native --lib measure -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints how long it takes"]
    fn measure() {
        let paths: Vec<String> = (0..100_000)
            .map(|at| {
                format!(
                    "src/part-{:02}/module_{:03}/some-file.{:05}.tsx",
                    at % 40,
                    at % 900,
                    at * 7919 % 100_000
                )
            })
            .collect();
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let sorted = SortedFiles::new(paths.iter().map(String::as_str));
            let made = start.elapsed();
            let all = sorted.rows(&HashSet::new()).len();
            let open = start.elapsed() - made;
            let closed = sorted.rows(&HashSet::from(["src".to_owned()])).len();
            println!("sorted in {made:?}, {all} lines in {open:?}, {closed} line when closed");
        }
    }
}
