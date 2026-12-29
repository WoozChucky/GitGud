//! The file that is open in the middle: `RepoState::view` says which, and it may
//! become another one. A changed file shows its hunks, which can be staged one
//! by one; a file of a commit what changed in it, all of it, or who wrote it.
//!
//! `load` reads it and gets it ready on other threads. `sheet` knows which
//! lines there are and `line` how one of them is cut and drawn, both without a
//! window. `pane` scrolls and selects, and `surface` draws.

mod bars;
mod caret;
pub(crate) mod colours;
mod columns;
mod finder;
mod folds;
pub(crate) mod line;
mod load;
mod motion;
mod names;
mod pane;
mod patch;
mod picture;
mod ruler;
mod sheet;
mod surface;
mod unicode;
mod words;

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{
    div, img, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle, MouseButton, ObjectFit, Role,
    SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::diffs::HunkView;
use gud_git::StatusReport;
use gud_ui_core::changes::{to_stage, to_unstage, Change, Kind, OpenFile, Side};
use gud_ui_core::menus::Action;
use gud_ui_core::repo::Operation;
use gud_ui_core::Save;

use self::load::{Job, Part, Wanted, Which};
use self::pane::{Pane, PaneEvent};
pub use self::patch::Patch;
use self::picture::Picture;
use self::sheet::{Kind as Lines, Sheet};
use self::words::{say, Word};
use crate::app::{actions, flow, AppModel, RepoEvent, RepoState};
use crate::changes;
use crate::memory;
use crate::overlay::{open_menu, Menu, MenuItem};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{badge, mono, tooltip, Button, IconButton, IconName, Press, Segment};

/// Before the first window: the keys of this folder.
pub fn init(cx: &mut App) {
    finder::init(cx);
}

/// Whether the two sides of a diff stand next to each other.
const SPLIT_KEY: &str = "gg.diff.sideBySide";
/// Nothing is said about loading before this: most files are there sooner.
const SOON: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Open {
    /// `is_solved` when it was in conflict: only undoing that takes it out of the
    /// index.
    Changed {
        file: OpenFile,
        kind: Kind,
        is_solved: bool,
    },
    Commit {
        oid: String,
        file: String,
    },
}

impl Open {
    fn of(repo: &RepoState) -> Option<Self> {
        let view = repo.view();
        if let Some(oid) = view.commit() {
            return Some(Self::Commit { oid: oid.to_owned(), file: view.commit_file.clone()? });
        }
        let file = view.changed_file.clone()?;
        let entries = repo.data().status.as_ref().map_or(&[][..], |status| &status.entries);
        let change = entries.iter().filter_map(Change::of).find(|change| change.path == file.path);
        let kind = change.map_or(Kind::Modified, |change| change.kind);
        let solved = &repo.data().solved;
        let is_solved = file.side == Side::Staged && solved.iter().any(|solved| solved.path == file.path);
        Some(Self::Changed { file, kind, is_solved })
    }

    fn path(&self) -> &str {
        match self {
            Self::Changed { file, .. } => &file.path,
            Self::Commit { file, .. } => file,
        }
    }

    /// What it shows can be other hunks now, but it is the same file.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Changed { file: one, .. }, Self::Changed { file: other, .. }) => one == other,
            _ => self == other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Diff,
    File,
    Blame,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Diff, Self::File, Self::Blame];
}

/// What is below the header.
enum Body {
    /// Nothing yet, and nothing said about it.
    Waiting,
    Loading,
    /// Something said instead, which is in the pane too, to be selected.
    Message(SharedString),
    /// The text of a hint, in the place of hunks.
    Hint(SharedString),
    Code,
    /// Pictures instead of text.
    Images(Vec<(Which, Picture)>),
}

pub struct CodeView {
    repo: Entity<RepoState>,
    open: Option<Open>,
    mode: Mode,
    is_split: bool,
    body: Body,
    pane: Entity<Pane>,
    /// The work for what is shown. Dropping it ends it.
    job: Option<(Job, Task<()>)>,
    /// Something changed while it was read again.
    again: bool,
    /// What was read is what is shown already.
    is_as_before: bool,
    /// The refresh that is going on brought another status, for which the hunks
    /// are being read already.
    is_followed: bool,
    /// What the hunks were read for.
    status: Option<Arc<StatusReport>>,
    /// Ctrl+F was pressed before there was a text, and what had the focus then.
    wants_find: Option<Option<FocusHandle>>,
    _slow: Option<Task<()>>,
    _changes: [Subscription; 5],
}

impl CodeView {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pane = cx.new(|cx| Pane::new(window, cx));
        let changes = [
            cx.observe_in(repo, window, |this, _, window, cx| this.update(window, cx)),
            cx.subscribe_in(repo, window, |this, _, event, window, cx| {
                match event {
                    RepoEvent::Find => this.find(window, cx),
                    // Git may say the same about a file whose text is another one.
                    RepoEvent::Refreshed => {
                        let is_followed = std::mem::take(&mut this.is_followed);
                        if !is_followed {
                            this.read_again(window, cx);
                        }
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&pane, window, |this, _, event, window, cx| match event {
                PaneEvent::Hunk { hunk, staging } => this.stage_hunk(*hunk, *staging, window, cx),
                PaneEvent::Jump(oid) => this.jump(oid.clone(), cx),
                PaneEvent::Link(url) => actions::open_web(Some(url.to_string()), cx),
            }),
            // Whoever goes to another tab does not search here any more.
            cx.observe(&AppModel::get(cx), |this, model, cx| {
                if model.read(cx).active() != Some(&this.repo) {
                    this.wants_find = None;
                }
            }),
            // Its width decides about the button for two sides.
            cx.observe(&pane, |_, _, cx| cx.notify()),
        ];
        let is_split = memory::get(SPLIT_KEY, cx).and_then(|value| value.as_i64()) == Some(1);
        pane.update(cx, |pane, cx| pane.set_split(is_split, cx));
        let mut this = Self {
            repo: repo.clone(),
            open: None,
            mode: Mode::Diff,
            is_split,
            body: Body::Waiting,
            pane,
            job: None,
            again: false,
            is_as_before: false,
            is_followed: false,
            status: None,
            wants_find: None,
            _slow: None,
            _changes: changes,
        };
        this.update(window, cx);
        this
    }

    // ---- what is open ----

    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let Some(open) = Open::of(repo) else { return };
        let status = repo.data().status.clone();
        let is_same = self.open.as_ref().is_some_and(|old| old.is_same(&open));
        let is_newer = match (&self.status, &status) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            (old, new) => old.is_some() != new.is_some(),
        };
        self.status = status;
        if !is_same {
            self.open = Some(open);
            self.mode = Mode::Diff;
            self.read(window, cx);
        } else if self.open.as_ref() != Some(&open) || is_newer {
            self.open = Some(open);
            self.is_followed = is_newer;
            self.read_again(window, cx);
        }
        // Buttons are disabled while something runs.
        cx.notify();
    }

    /// Whoever opens a file and searches it at once does not have to wait for it.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.body, Body::Waiting | Body::Loading) {
            self.wants_find = Some(window.focused(cx));
        } else {
            self.pane.update(cx, |pane, cx| pane.open_finder(window, cx));
        }
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.read(window, cx);
        }
    }

    /// Reads something else than what is shown.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_body(Body::Waiting, window, cx);
        self.wants_find = None;
        self.pane.update(cx, |pane, cx| pane.clear(window, cx));
        self.start(window, cx);
        self._slow = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SOON).await;
            let _ = this.update(cx, |this, cx| {
                if matches!(this.body, Body::Waiting) {
                    this.body = Body::Loading;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Reads the hunks again, which stay on the screen meanwhile. Commits never change.
    fn read_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.open, Some(Open::Changed { .. })) {
            return;
        }
        if self.job.is_some() {
            // Not from the beginning each time: a build can change files without end.
            self.again = true;
        } else {
            self.start(window, cx);
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.job, self.again, self.is_as_before) = (None, false, false);
        let wanted = match &self.open {
            None => return,
            Some(Open::Changed { file, kind, .. }) => match kind {
                Kind::Untracked if file.path.ends_with('/') => {
                    self.say(cx.t("tabs.changes.untrackedNoDiff"), window, cx);
                    return;
                }
                Kind::Untracked if gud_git::is_image_path(&file.path) => {
                    Wanted::Image { file: file.path.clone(), target: "untracked".into(), whole: false }
                }
                Kind::Untracked => Wanted::Hunks { file: file.path.clone(), target: "untracked" },
                Kind::Modified | Kind::Renamed if gud_git::is_image_path(&file.path) => Wanted::Image {
                    file: file.path.clone(),
                    target: if file.side == Side::Staged { "staged" } else { "unstaged" }.into(),
                    whole: false,
                },
                Kind::Modified | Kind::Renamed | Kind::Conflicted => Wanted::Hunks {
                    file: file.path.clone(),
                    target: if file.side == Side::Staged { "staged" } else { "unstaged" },
                },
            },
            Some(Open::Commit { oid, file }) => {
                let (oid, file) = (oid.clone(), file.clone());
                let is_image = gud_git::is_image_path(&file);
                match self.mode {
                    Mode::Diff | Mode::File if is_image => Wanted::Image {
                        file,
                        target: format!("commit:{oid}"),
                        whole: self.mode == Mode::File,
                    },
                    Mode::Diff => Wanted::Commit { oid, file, whole: false },
                    Mode::File => Wanted::Commit { oid, file, whole: true },
                    Mode::Blame => Wanted::Blame { oid, file },
                }
            }
        };
        let repo = self.repo.read(cx);
        let (job, mut parts) = load::start(repo.bridge().core(), repo.path().to_owned(), wanted);
        let task = cx.spawn_in(window, async move |this, cx| {
            // All that waits comes at once, and is drawn once.
            while let Some(part) = parts.next().await {
                let mut all = vec![part];
                while let Ok(part) = parts.try_recv() {
                    all.push(part);
                }
                let taken = this.update_in(cx, |this, window, cx| {
                    all.into_iter().for_each(|part| this.take(part, window, cx));
                });
                if taken.is_err() {
                    return;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // It is this task that ends here, so it is not dropped before.
                if let Some((_, task)) = this.job.take() {
                    task.detach();
                }
                if this.again {
                    this.start(window, cx);
                } else {
                    this.pane.update(cx, |pane, cx| pane.settle_staging(cx));
                }
            });
        });
        self.job = Some((job, task));
    }

    fn take(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        let body = match part {
            // They are there already.
            Part::Colours(..) if self.is_as_before => return,
            Part::Colours(side, colours) => {
                self.pane.update(cx, |pane, cx| pane.add_colours(side, colours, cx));
                return;
            }
            Part::Sheet(sheet) => {
                self.take_sheet(sheet, cx);
                Body::Code
            }
            Part::Failed(text) => return self.say(text.into(), window, cx),
            Part::Binary => Body::Hint(cx.t("tabs.changes.binaryNoHunks")),
            Part::Nothing => Body::Hint(cx.t("tabs.changes.noTextChanges")),
            Part::Images(pictures) if pictures.is_empty() => Body::Hint(cx.t("diffSurface.imageMissing")),
            Part::Images(pictures) => Body::Images(pictures),
        };
        if !matches!(body, Body::Code) {
            self.pane.update(cx, |pane, cx| pane.clear(window, cx));
        }
        self.set_body(body, window, cx);
        // Unless the user has gone somewhere else meanwhile.
        if self.wants_find.take().is_some_and(|focused| focused == window.focused(cx)) {
            self.find(window, cx);
        }
        cx.notify();
    }

    /// Shows a text in place of code. It can be selected, as it is mostly an error.
    fn say(&mut self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        // What is said again stays selected.
        if !matches!(&self.body, Body::Message(old) if *old == text) {
            let label = self.label();
            let sheet = Arc::new(Sheet::message(&text));
            self.pane.update(cx, |pane, cx| pane.show(label, sheet, cx));
            self.set_body(Body::Message(text), window, cx);
        }
        cx.notify();
    }

    /// Pictures that are not shown any more leave the memory of the graphics card.
    fn set_body(&mut self, body: Body, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Images(pictures) = std::mem::replace(&mut self.body, body) {
            for (_, picture) in pictures {
                cx.drop_image(picture.image, Some(window));
            }
        }
    }

    /// The name of the pane.
    fn label(&self) -> SharedString {
        self.open.as_ref().map_or("", Open::path).to_owned().into()
    }

    fn take_sheet(&mut self, sheet: Arc<Sheet>, cx: &mut Context<Self>) {
        let action = match &self.open {
            Some(Open::Changed { kind: Kind::Untracked, .. } | Open::Changed { is_solved: true, .. })
            | None => None,
            Some(Open::Changed { file, .. }) => Some(match file.side {
                Side::Staged => cx.t("tabs.changes.unstageHunk"),
                Side::Unstaged => cx.t("tabs.changes.stageHunk"),
            }),
            Some(Open::Commit { .. }) => None,
        };
        let label = self.label();
        let is_there = matches!(self.body, Body::Code);
        let is_last = !self.again;
        self.is_as_before = self.pane.update(cx, |pane, cx| {
            pane.action = action;
            if is_last {
                pane.settle_staging(cx);
            }
            match pane.sheet().filter(|_| is_there) {
                Some(old) if same_hunks(old, &sheet) => return true,
                Some(_) => pane.replace(sheet, cx),
                None => pane.show(label, sheet, cx),
            }
            false
        });
    }

    // ---- what can be done ----

    fn stage_hunk(&mut self, hunk: usize, staging: u64, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.pane.read(cx).sheet().cloned();
        let view = match sheet.as_ref().map(|sheet| &sheet.kind) {
            Some(Lines::Hunks(hunks)) => hunks.all.get(hunk),
            _ => None,
        };
        let (Some(Open::Changed { file, .. }), Some(HunkView { header, lines })) = (self.open.clone(), view)
        else {
            return; // something else is shown, without this button
        };
        let (header, lines) = (header.clone(), lines.clone());
        // Under its new name alone a renamed file is a new one, in one part. With
        // only that the old name would stay deleted.
        let status = self.repo.read(cx).data().status.clone();
        let changes = status.iter().flat_map(|status| status.entries.iter().filter_map(Change::of));
        let change = changes.filter(|change| change.path == file.path);
        let names = if file.side == Side::Staged { to_unstage(change) } else { to_stage(change) };
        let names = names.filter(|names| names.len() > 1);
        let this = cx.weak_entity();
        let repo = self.repo.clone();
        flow::start(&repo, window, cx, async move |flow| {
            let ended = if let Some(names) = names {
                if file.side == Side::Staged {
                    let work =
                        |core: gud_app::Core, path| async move { core.unstage_files(path, names).await };
                    flow.run(Operation::Unstage, work).await
                } else {
                    let work = |core: gud_app::Core, path| async move { core.stage_files(path, names).await };
                    flow.run(Operation::Stage, work).await
                }
            } else if file.side == Side::Staged {
                let work = |core: gud_app::Core, path| async move {
                    core.unstage_hunk(path, file.path, hunk, Some(header), Some(lines)).await
                };
                flow.run(Operation::UnstageHunk, work).await
            } else {
                let work = |core: gud_app::Core, path| async move {
                    core.stage_hunk(path, file.path, hunk, Some(header), Some(lines)).await
                };
                flow.run(Operation::StageHunk, work).await
            };
            flow.say(ended, None);
            flow.with(|cx| {
                let _ = this.update(cx, |this, cx| {
                    // The repository was refreshed after it, whether it worked
                    // or not, so the hunks are being read or were read already.
                    let is_read = this.job.is_none();
                    this.pane.update(cx, |pane, cx| {
                        pane.end_staging(staging);
                        if is_read {
                            pane.settle_staging(cx);
                        }
                    });
                });
            });
        });
    }

    fn toggle_file(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Open::Changed { file, .. }) = &self.open else { return };
        let Some(status) = self.repo.read(cx).data().status.clone() else { return };
        let change =
            || status.entries.iter().filter_map(Change::of).filter(|change| change.path == file.path);
        let action = match file.side {
            Side::Staged => to_unstage(change()).map(Action::Unstage),
            Side::Unstaged => to_stage(change()).map(Action::Stage),
        };
        if let Some(action) = action {
            actions::perform(&self.repo.clone(), action, window, cx);
        }
    }

    fn jump(&mut self, oid: String, cx: &mut Context<Self>) {
        self.repo.update(cx, |repo, cx| repo.go_to_commit(&oid, cx));
    }

    fn close(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let is_commit = matches!(self.open, Some(Open::Commit { .. }));
        self.repo.update(cx, |repo, cx| {
            if is_commit {
                repo.open_commit_file(None, cx);
            } else {
                repo.open_changed_file(None, cx);
            }
        });
    }

    fn toggle_split(&mut self, cx: &mut Context<Self>) {
        self.is_split = !self.is_split;
        let value = i32::from(self.is_split).into();
        memory::set(Save { key: SPLIT_KEY.into(), value }, cx);
        let is_split = self.is_split;
        self.pane.update(cx, |pane, cx| pane.set_split(is_split, cx));
        cx.notify();
    }

    // ---- how it looks ----

    fn header(&self, open: &Open, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let path = SharedString::from(open.path().to_owned());
        let name = mono(div(), cx)
            .id("path")
            .role(Role::Label)
            .aria_label(path.clone())
            .test_support()
            .min_w_0()
            .truncate()
            .text_size(tokens.text_md)
            .tooltip(tooltip(path.clone()))
            .on_mouse_down(MouseButton::Right, {
                let path = path.clone();
                move |event, window, cx| {
                    let path = path.clone();
                    let copy =
                        MenuItem::new(cx.t("menu.copyPath"), move |_, cx| actions::copy(path.clone(), cx));
                    let menu = Menu::new(event.position, vec![copy]);
                    // It takes the focus, which cannot happen while this is being changed.
                    window.defer(cx, move |window, cx| {
                        open_menu(menu, window, cx);
                    });
                }
            })
            .child(path);
        let back = IconButton::new("back", IconName::Back, cx.t("diffSurface.backTitle"))
            .on_click(cx.listener(Self::close));
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(tokens.border)
            .bg(tokens.bg_alt)
            .child(back)
            .child(name);
        match open {
            Open::Changed { file, is_solved, .. } => {
                let is_staged = file.side == Side::Staged;
                let (side, action) = if is_staged {
                    (cx.t("tabs.changes.stagedSection"), cx.t("tabs.changes.unstageFileAction"))
                } else {
                    (cx.t("tabs.changes.unstagedSection"), cx.t("tabs.changes.stageFileAction"))
                };
                let is_busy = self.repo.read(cx).operations().is_any();
                let button = if *is_solved {
                    let (repo, path) = (self.repo.clone(), file.path.clone());
                    Button::new("undo", cx.t("conflicts.undo"))
                        .tooltip(cx.t("conflicts.undoTitle"))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| changes::undo(&repo, &path, window, cx, |_| ()))
                } else {
                    Button::new("file", action).disabled(is_busy).on_click(cx.listener(Self::toggle_file))
                };
                head.child(badge(side, cx)).child(div().flex_1()).child(button)
            }
            Open::Commit { file, .. } => {
                let is_text = !gud_git::is_image_path(file);
                let split = (self.mode == Mode::Diff && is_text).then(|| self.split_button(cx));
                let names =
                    [cx.t("diffSurface.diffView"), cx.t("diffSurface.fileView"), cx.t("tabs.commits.blame")];
                let chosen = Mode::ALL.iter().position(|mode| *mode == self.mode).unwrap_or(0);
                let choose = cx.listener(|this, at: &usize, window, cx| {
                    if let Some(&mode) = Mode::ALL.get(*at) {
                        this.set_mode(mode, window, cx);
                    }
                });
                let modes = Segment::new("mode", names)
                    .chosen(chosen)
                    .tooltip(Mode::Blame as usize, cx.t("tabs.commits.blameTitle"))
                    .on_choose(move |at, window, cx| choose(&at, window, cx));
                head.child(div().flex_1()).children(split).child(modes)
            }
        }
    }

    /// It says how it is now, not what pressing it does, as in the web interface.
    fn split_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let label = if self.is_split { cx.t("diffSurface.sideBySide") } else { cx.t("diffSurface.inline") };
        let mut press = Press::new("split", label.clone());
        press.pressed = Some(self.is_split);
        let title = cx.t("diffSurface.sideBySideTitle");
        let is_narrow = self.is_split && self.pane.read(cx).is_too_narrow();
        press.tooltip = Some(match is_narrow {
            true => format!("{title}. {}", say(Word::TooNarrow, cx)).into(),
            false => title,
        });
        press.on_click = Some(Box::new(cx.listener(|this, _, _, cx| this.toggle_split(cx))));
        press
            .element(1., tokens.radius_sm)
            .px(px(10.))
            .py(px(3.))
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_sm)
            .text_color(tokens.fg_dim)
            .whitespace_nowrap()
            .hover(|style| style.bg(tokens.wash_white).text_color(tokens.fg).border_color(tokens.accent))
            .child(label)
    }

    /// Lines above the code that say something about it.
    fn notes(&self, cx: &App) -> Vec<SharedString> {
        let mut notes = Vec::new();
        if matches!(self.open, Some(Open::Changed { kind: Kind::Untracked, .. })) {
            notes.push(cx.t("tabs.changes.untrackedWholeFile"));
        }
        if let Some(sheet) = self.pane.read(cx).sheet().filter(|sheet| sheet.is_diff()) {
            if sheet.diff.only_endings {
                notes.push(say(Word::OnlyEndings, cx));
            } else if !sheet.diff.complete {
                notes.push(say(Word::Coarse, cx));
            }
        }
        notes
    }
    /// The sides of a picture next to each other, each with its size.
    fn images(&self, pictures: &[(Which, Picture)], cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let sides = pictures.iter().enumerate().map(|(n, (which, picture))| {
            let label = match which {
                Which::Before => cx.t("diffSurface.imageBefore"),
                Which::After => cx.t("diffSurface.imageAfter"),
                Which::Added => cx.t("diffSurface.imageAdded"),
                Which::Deleted => cx.t("diffSurface.imageDeleted"),
                Which::Now => cx.t("diffSurface.fileView"),
            };
            let facts = format!("{} × {} · {}", picture.width, picture.height, file_size(picture.bytes));
            let caption = div()
                .id(("caption", n))
                .role(Role::Label)
                .aria_label(SharedString::from(format!("{label} {facts}")))
                .test_support()
                .flex()
                .gap(px(10.))
                .text_size(tokens.text_md)
                .text_color(tokens.fg_dim)
                .child(label)
                .child(mono(div(), cx).text_color(tokens.fg_faint).child(facts));
            let frame = div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(8.))
                .border_1()
                .border_color(tokens.border)
                .bg(tokens.bg_alt)
                .child(img(picture.image.clone()).size_full().object_fit(ObjectFit::ScaleDown));
            div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(caption).child(frame)
        });
        div().size_full().flex().gap(px(12.)).p(px(12.)).children(sides)
    }
}

/// How big a file is, as people say it.
fn file_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.)
    }
}

/// Whether nothing changed, so that what is shown and selected can stay.
fn same_hunks(old: &Sheet, new: &Sheet) -> bool {
    let (Lines::Hunks(old), Lines::Hunks(new)) = (&old.kind, &new.kind) else { return false };
    let is_same = |(old, new): (&HunkView, &HunkView)| old.header == new.header && old.lines == new.lines;
    // A new file that Git was told about has a button for the same lines.
    old.can_stage == new.can_stage
        && old.all.len() == new.all.len()
        && old.all.iter().zip(&new.all).all(is_same)
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let Some(open) = self.open.clone() else { return div().into_any_element() };
        let hint = |n: usize, text: SharedString| {
            div()
                .id(("hint", n))
                .role(Role::Label)
                .aria_label(text.clone())
                .test_support()
                .flex_none()
                .px(px(12.))
                .py(px(18.))
                .text_size(tokens.text_md)
                .text_color(tokens.fg_dim)
                .child(text)
        };
        let status = |text: SharedString| {
            div().id("message").role(Role::Status).aria_label(text).test_support().size_full()
        };
        let body = match &self.body {
            Body::Waiting => None,
            Body::Loading => {
                let text = cx.t("common.loading");
                let shown = mono(div(), cx).px(px(16.)).py(px(12.)).text_size(tokens.text_md);
                let shown = shown.text_color(tokens.fg_dim).child(text.clone());
                Some(status(text).child(shown).into_any_element())
            }
            Body::Message(text) => Some(status(text.clone()).child(self.pane.clone()).into_any_element()),
            Body::Hint(text) => Some(hint(9, text.clone()).into_any_element()),
            Body::Code => Some(self.pane.clone().into_any_element()),
            Body::Images(pictures) => Some(self.images(pictures, cx).into_any_element()),
        };
        let notes = if matches!(self.body, Body::Code | Body::Hint(_)) { self.notes(cx) } else { Vec::new() };
        let notes: Vec<_> = notes.into_iter().enumerate().map(|(n, text)| hint(n, text)).collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.bg)
            .child(self.header(&open, cx))
            .children(notes)
            .child(div().relative().flex_1().min_h_0().children(body))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks_with_other_buttons_are_not_the_same() {
        let hunk = |line: &str| HunkView { header: "@@ -0,0 +1 @@".into(), lines: vec![line.into()] };
        let is_same = |old, new| same_hunks(&old, &new);
        assert!(is_same(Sheet::hunks(vec![hunk("+a")], true), Sheet::hunks(vec![hunk("+a")], true)));
        assert!(!is_same(Sheet::hunks(vec![hunk("+a")], true), Sheet::hunks(vec![hunk("+b")], true)));
        assert!(!is_same(Sheet::hunks(vec![hunk("+a")], false), Sheet::hunks(vec![hunk("+a")], true)));
    }
}
