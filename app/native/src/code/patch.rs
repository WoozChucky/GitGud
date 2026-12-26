//! What a commit changed in all of its files, one below the other, to read and
//! to copy: the text that Git writes, drawn as hunks are.

use std::sync::Arc;

use gpui::{
    prelude::*, App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Task, Window,
};
use gud_app::diffs::HunkView;

use super::pane::{Pane, PaneEvent};
use super::sheet::Sheet;
use crate::app::actions;
use crate::soon::{self, After};

/// It fills its place.
pub struct Patch {
    pane: Entity<Pane>,
    /// Dropping it ends it, when something else is to be shown.
    reading: Option<Task<()>>,
    _events: Subscription,
}

impl Focusable for Patch {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.pane.focus_handle(cx)
    }
}

impl Patch {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pane = cx.new(|cx| Pane::new(window, cx));
        let events = cx.subscribe(&pane, |_, _, event, cx| {
            if let PaneEvent::Link(url) = event {
                actions::open_web(Some(url.to_string()), cx);
            }
        });
        Self { pane, reading: None, _events: events }
    }

    /// `label` is its name for screen readers.
    pub fn show(&mut self, label: SharedString, text: String, cx: &mut Context<Self>) {
        let sheet =
            cx.background_executor().spawn(async move { Arc::new(Sheet::hunks(parts(&text), false)) });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let sheet = sheet.await;
            let _ = this.update(cx, |this, cx| {
                this.pane.update(cx, |pane, cx| pane.show(label, sheet, cx));
                soon::draw(After::News, cx);
            });
        }));
    }

    /// Something said in its place, such as why there is nothing.
    pub fn say(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.reading = None;
        let sheet = Arc::new(Sheet::message(&text));
        self.pane.update(cx, |pane, cx| pane.show(text, sheet, cx));
    }
}

impl Render for Patch {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.pane.clone()
    }
}

/// The commit, then for each file its name with what Git says about it, and
/// its hunks.
fn parts(text: &str) -> Vec<HunkView> {
    let mut parts: Vec<HunkView> = Vec::new();
    let part = |header: &str| HunkView { header: header.to_owned(), lines: Vec::new() };
    let (mut in_head, mut in_hunk) = (false, false);
    for line in text.trim_end_matches('\n').split('\n') {
        if let Some(names) = line.strip_prefix("diff --") {
            // `git a/one b/one`, or `cc one` for a merge.
            let names = names.split_once(' ').map_or(names, |(_, names)| names);
            parts.push(part(same_name(names).unwrap_or(names)));
            (in_head, in_hunk) = (true, false);
        } else if (in_head || in_hunk) && line.starts_with("@@") {
            parts.push(part(line));
            (in_head, in_hunk) = (false, true);
        } else if in_head && line.starts_with("index ") {
            // Of no use to anyone who reads it.
        } else if let Some(name) = name_of(line).filter(|_| in_head) {
            // That of a new version is the last one, and there is none for a
            // file that was deleted.
            if let (Some(file), Some(name)) = (parts.last_mut(), name) {
                file.header = name.to_owned();
            }
        } else if let Some(last) = parts.last_mut() {
            last.lines.push(line.to_owned());
        } else {
            parts.push(part(line));
        }
    }
    parts
}

/// `one` for `a/one b/one`: a file without hunks says its name nowhere else.
fn same_name(names: &str) -> Option<&str> {
    let (old, new) = (names.get(..names.len() / 2)?, names.get(names.len() / 2 + 1..)?);
    let (old, new) = (old.strip_prefix("a/")?, new.strip_prefix("b/")?);
    (old == new).then_some(new)
}

/// What `--- a/one` and `+++ b/one` say. None inside for `/dev/null`.
fn name_of(line: &str) -> Option<Option<&str>> {
    let name = line.strip_prefix("--- ").or_else(|| line.strip_prefix("+++ "))?;
    let name = name.trim_end_matches('\t');
    let plain = name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")).unwrap_or(name);
    Some((name != "/dev/null").then_some(plain))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Vec<(String, Vec<String>)> {
        parts(text).into_iter().map(|part| (part.header, part.lines)).collect()
    }

    fn part(header: &str, lines: &[&str]) -> (String, Vec<String>) {
        (header.into(), lines.iter().map(|line| line.to_string()).collect())
    }

    #[test]
    fn a_commit_is_cut_into_its_files() {
        let text = "commit abc\nAuthor: Ana\n\n    Say more\n\n\
            diff --git a/one.txt b/one.txt\nindex 1..2 100644\n--- a/one.txt\n+++ b/one.txt\n\
            @@ -1,2 +1,2 @@\n--- old\n+++ new\n same\n@@ -9 +9 @@\n-a\n+b\n\\ No newline at end of file\n\
            diff --git a/gone b/gone\ndeleted file mode 100644\nindex 1..0\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
            diff --git a/pic.png b/pic.png\nindex 1..2\nBinary files a/pic.png and b/pic.png differ\n";
        assert_eq!(
            shown(text),
            [
                part("commit abc", &["Author: Ana", "", "    Say more", ""]),
                part("one.txt", &[]),
                part("@@ -1,2 +1,2 @@", &["--- old", "+++ new", " same"]),
                part("@@ -9 +9 @@", &["-a", "+b", "\\ No newline at end of file"]),
                part("gone", &["deleted file mode 100644"]),
                part("@@ -1 +0,0 @@", &["-x"]),
                part("pic.png", &["Binary files a/pic.png and b/pic.png differ"]),
            ]
        );
    }

    #[test]
    fn a_merge_and_a_commit_without_changes_are_shown_too() {
        let merge = "commit abc\n\ndiff --cc one\nindex 1,2..3\n--- a/one\n+++ b/one\n@@@ -1,1 -1,1 +1,1 @@@\n- a\n -b\n++c\n";
        let expected = [
            part("commit abc", &[""]),
            part("one", &[]),
            part("@@@ -1,1 -1,1 +1,1 @@@", &["- a", " -b", "++c"]),
        ];
        assert_eq!(shown(merge), expected);
        assert_eq!(shown("commit abc\n\n    Empty\n"), [part("commit abc", &["", "    Empty"])]);
    }
}
