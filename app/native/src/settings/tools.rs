//! Other programs: the shell, editors, and tools for merges and differences.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{div, prelude::*, px, relative, App, Context, Role, SharedString, Subscription, Window};
use gud_app::external::{list_shells, ShellList};
use gud_store::EditorProfile;

use super::parts::{buttons, change, or_none, save, Choice, Line};
use crate::app::{settings, AppModel};
use crate::texts::{texts, words, Translate as _};
use crate::theme::tokens;
use crate::ui::{paragraph, tell_failure, Button, IconButton, IconName, Saved, SelectOption, SettingSection};

/// The option for a shell that is typed. No program can be called so.
const CUSTOM: &str = "\0custom";

#[derive(Default)]
struct Shells {
    /// None until they are looked for.
    list: Option<ShellList>,
    /// The user wants to type one.
    is_typed: bool,
}

impl Shells {
    fn knows(&self, shell: &str) -> bool {
        self.list.iter().any(|list| list.candidates.iter().any(|one| one.program == shell))
    }

    fn is_custom(&self, shell: Option<&str>) -> bool {
        self.is_typed || (self.list.is_some() && shell.is_some_and(|shell| !self.knows(shell)))
    }

    fn options(&self, cx: &App) -> (Vec<SelectOption>, SharedString) {
        let texts = texts(cx);
        let auto = match self.list.as_ref().and_then(|list| list.default.as_ref()) {
            Some(program) => texts.with("settings.tools.autoDetectedWith", &[("program", program)]).into(),
            None => cx.t("settings.tools.autoDetected"),
        };
        let mut options = vec![SelectOption::new("", auto)];
        for shell in self.list.iter().flat_map(|list| &list.candidates) {
            let label = match shell.on_path {
                true => shell.label.clone(),
                false => format!("{} {}", shell.label, cx.t("settings.tools.notFound")),
            };
            options.push(SelectOption::new(shell.program.clone(), label));
        }
        options.push(SelectOption::new(CUSTOM, cx.t("settings.tools.custom")));
        let shell = settings(cx).terminal_shell.clone();
        let now = if self.is_custom(shell.as_deref()) { CUSTOM.into() } else { shell.unwrap_or_default() };
        (options, now.into())
    }
}

/// A named editor, or the one that is being added.
struct Row {
    name: Line,
    program: Line,
    /// The row can go once a text is saved, or stays for one that is not.
    _saved: [Subscription; 2],
}

pub struct ToolsTab {
    shells: Rc<RefCell<Shells>>,
    shell: Choice,
    typed: Line,
    editor: Line,
    /// For which setting it was looked for, and whether Visual Studio Code is
    /// there.
    found: Option<(Option<String>, Option<bool>)>,
    rows: Vec<Row>,
    /// The last row only reaches the settings once there is something in it.
    is_adding: bool,
    merge: Line,
    diff: Line,
    _changes: Subscription,
}

fn editors(change_all: impl FnOnce(&mut Vec<EditorProfile>), cx: &mut App) -> Saved {
    save(
        |ui| {
            change_all(&mut ui.editor_profiles);
            ui.editor_profiles.retain(|one| !one.name.is_empty() || !one.program.is_empty());
        },
        cx,
    )
}

impl ToolsTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe_in(&AppModel::get(cx), window, |this, _, window, cx| {
            this.follow(window, cx);
        });
        let shells = Rc::<RefCell<Shells>>::default();
        let looked = cx.background_executor().spawn(async { list_shells() });
        cx.spawn_in(window, async move |this, cx| {
            let list = looked.await.ok();
            let _ = this.update_in(cx, |this, window, cx| {
                this.shells.borrow_mut().list = list;
                this.follow(window, cx);
            });
        })
        .detach();
        let (of_list, of_choice, of_text, of_save) =
            (shells.clone(), shells.clone(), shells.clone(), shells.clone());
        let shell = Choice::new(
            words(|cx| cx.t("settings.tools.shell")),
            move |cx| of_list.borrow().options(cx),
            move |this: &mut Self, shell, window, cx| {
                of_choice.borrow_mut().is_typed = shell == CUSTOM;
                if shell != CUSTOM {
                    change(|ui| ui.terminal_shell = or_none(shell.to_string()), cx);
                }
                this.follow(window, cx);
            },
            window,
            cx,
        );
        let page = cx.weak_entity();
        let typed = Line::new(
            words(|cx| cx.t("settings.tools.program")),
            move |cx| {
                let shell = settings(cx).terminal_shell.clone().unwrap_or_default();
                if of_text.borrow().knows(&shell) {
                    "".into()
                } else {
                    shell.into()
                }
            },
            move |shell, cx| {
                let (saved, shells) = (save(|ui| ui.terminal_shell = or_none(shell), cx), of_save.clone());
                let page = page.clone();
                cx.spawn(async move |cx| {
                    saved.await?;
                    // From now on what is stored says whether it is an own one.
                    shells.borrow_mut().is_typed = false;
                    let _ = page.update(cx, |_, cx| cx.notify());
                    Ok(())
                })
            },
            window,
            cx,
        );
        let editor = Line::setting(
            words(|cx| cx.t("settings.tools.externalEditor")),
            |ui| &mut ui.external_editor,
            window,
            cx,
        );
        let merge = Line::setting(
            words(|cx| cx.t("settings.tools.mergeTool")),
            |ui| &mut ui.tools.merge_tool,
            window,
            cx,
        );
        let diff = Line::setting(
            words(|cx| cx.t("settings.tools.diffTool")),
            |ui| &mut ui.tools.diff_tool,
            window,
            cx,
        );
        let of_tool = || words(|cx| cx.t("settings.tools.toolPlaceholder"));
        let mut this = Self {
            shells,
            shell,
            typed: typed.placeholder(words(|cx| cx.t("settings.tools.shellPlaceholder")), window, cx),
            editor: editor.placeholder(words(|cx| cx.t("settings.tools.editorPlaceholder")), window, cx),
            found: None,
            rows: Vec::new(),
            is_adding: false,
            merge: merge.placeholder(of_tool(), window, cx),
            diff: diff.placeholder(of_tool(), window, cx),
            _changes: changes,
        };
        this.follow(window, cx);
        this
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.follow(cx);
        // A new one that could not be saved stays as well.
        let is_unsaved =
            |row: &Row| [&row.name, &row.program].into_iter().any(|line| line.field.read(cx).is_unsaved());
        let unsaved = self.rows.iter().rposition(is_unsaved).map_or(0, |at| at + 1);
        let rows = unsaved.max(settings(cx).editor_profiles.len() + usize::from(self.is_adding));
        self.rows.truncate(rows);
        while self.rows.len() < rows {
            let row = self.row(self.rows.len(), window, cx);
            self.rows.push(row);
        }
        for line in [&self.typed, &self.editor, &self.merge, &self.diff] {
            line.follow(window, cx);
        }
        for row in &self.rows {
            row.name.follow(window, cx);
            row.program.follow(window, cx);
        }
        self.look_for_editor(cx);
        cx.notify();
    }

    fn look_for_editor(&mut self, cx: &mut Context<Self>) {
        let editor = settings(cx).external_editor.clone();
        if self.found.as_ref().is_some_and(|(of, _)| *of == editor) {
            return;
        }
        self.found = Some((editor.clone(), None));
        let model = AppModel::get(cx).read(cx);
        let done = move |this: &mut Self, found: Result<Option<String>, String>, cx: &mut Context<Self>| {
            if this.found.as_ref().is_some_and(|(of, _)| *of == editor) {
                let is_there = found.is_ok_and(|found| found.as_deref() == Some("code"));
                this.found = Some((editor, Some(is_there)));
                cx.notify();
            }
        };
        // Behind the change that made it necessary.
        let (bridge, ticket) = (model.bridge().clone(), model.ticket());
        bridge.call_ordered(ticket, |core| core.resolve_editor(), done, cx);
    }

    fn row(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Row {
        type Part = fn(&mut EditorProfile) -> &mut String;
        let mut line = |label: fn(&App) -> SharedString, hint: fn(&App) -> SharedString, of: Part| {
            let this = cx.weak_entity();
            let now = move |cx: &App| {
                let row = settings(cx).editor_profiles.get(at).cloned();
                row.map(|mut row| std::mem::take(of(&mut row))).unwrap_or_default().into()
            };
            let save = move |text: String, cx: &mut App| {
                // When the page is gone already, there is no row to look after.
                let _ = this.update(cx, |this, cx| {
                    if at >= settings(cx).editor_profiles.len() {
                        this.is_adding = false;
                    }
                });
                let write = |all: &mut Vec<EditorProfile>| match all.get_mut(at) {
                    Some(row) => *of(row) = text,
                    None => {
                        let mut row = EditorProfile { name: String::new(), program: String::new() };
                        *of(&mut row) = text;
                        all.push(row);
                    }
                };
                editors(write, cx)
            };
            // Each has a name of its own for screen readers.
            let label = words(move |cx| format!("{} {}", label(cx), at + 1).into());
            Line::new(label, now, save, window, cx).placeholder(words(hint), window, cx)
        };
        let hint = |cx: &App| cx.t("settings.tools.editorProgramPlaceholder");
        let name = line(
            |cx| cx.t("profiles.name"),
            |cx| cx.t("settings.tools.editorNamePlaceholder"),
            |row| &mut row.name,
        );
        let program = line(|cx| cx.t("settings.tools.program"), hint, |row| &mut row.program);
        let saved = [&name, &program]
            .map(|line| cx.observe_in(&line.field, window, |this, _, window, cx| this.follow(window, cx)));
        Row { name, program, _saved: saved }
    }

    fn drawn_row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let stored = settings(cx).editor_profiles.len();
        let swap = |other: usize| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.save_rows(window, cx);
                let swap = move |all: &mut Vec<EditorProfile>| {
                    if at.max(other) < all.len() {
                        all.swap(at, other);
                    }
                };
                cx.defer(move |cx| tell_failure(editors(swap, cx), cx));
            })
        };
        let up = IconButton::new("up", IconName::Up, cx.t("settings.tools.moveUp"))
            .disabled(at == 0 || at >= stored)
            .on_click(swap(at.saturating_sub(1)));
        let down = IconButton::new("down", IconName::Down, cx.t("settings.tools.moveDown"))
            .disabled(at + 1 >= stored)
            .on_click(swap(at + 1));
        let remove = cx.listener(move |this, _, window, cx| this.remove(at, window, cx));
        let remove = IconButton::new("remove", IconName::Cross, cx.t("common.remove")).on_click(remove);
        let field = |line: &Line| div().flex_1().min_w_0().child(line.field.clone());
        div()
            .id(("editor", at))
            .flex()
            .items_center()
            .gap(px(6.))
            .py(px(3.))
            .child(field(&row.name))
            .child(field(&row.program))
            .children([up, down, remove])
    }

    /// Tries again what could not be saved, before the rows get other places:
    /// a field belongs to its place.
    fn save_rows(&self, window: &mut Window, cx: &mut App) {
        for line in self.rows.iter().flat_map(|row| [&row.name, &row.program]) {
            line.save(window, cx);
        }
    }

    fn remove(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        for line in self.rows.get(at).iter().flat_map(|row| [&row.name, &row.program]) {
            line.field.update(cx, |field, _| field.end());
        }
        self.save_rows(window, cx);
        for line in self.rows.drain(at..).flat_map(|row| [row.name, row.program]) {
            line.field.update(cx, |field, _| field.end());
        }
        if at < settings(cx).editor_profiles.len() {
            let remove = move |all: &mut Vec<EditorProfile>| {
                if at < all.len() {
                    all.remove(at);
                }
            };
            cx.defer(move |cx| tell_failure(editors(remove, cx), cx));
        } else {
            self.is_adding = false;
        }
        self.follow(window, cx);
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_adding = true;
        self.follow(window, cx);
        if let Some(row) = self.rows.last() {
            row.name.focus(window, cx);
        }
    }
}

impl Render for ToolsTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = settings(cx);
        let is_custom = self.shells.borrow().is_custom(ui.terminal_shell.as_deref());
        let shell = self.shell.row(cx);
        let shell = match ui.terminal_shell {
            Some(_) => shell,
            None => shell.hint(cx.t("settings.tools.shellAutoHint")),
        };
        let terminal = SettingSection::new(cx.t("settings.tools.terminal"))
            .hint(cx.t("settings.tools.shellStaticHint"))
            .child(shell)
            .children(is_custom.then(|| self.typed.row(cx)));
        let found = self.found.as_ref().filter(|(editor, _)| editor.is_none()).and_then(|(_, found)| *found);
        let hint = found.map(|found| match found {
            true => cx.t("settings.tools.editorAutoFound"),
            false => cx.t("settings.tools.editorAutoMissing"),
        });
        let program = self.editor.row_as(cx.t("settings.tools.program"), cx);
        let program = match hint {
            Some(hint) => program.hint(hint),
            None => program,
        };
        let tokens = tokens(cx);
        let named = cx.t("settings.tools.namedEditors");
        let heading = div()
            .id("named-editors")
            .role(Role::Heading)
            .aria_label(named.clone())
            .mt(px(18.))
            .mb(px(2.))
            .font_weight(tokens.semibold)
            .child(named);
        let about = paragraph(cx.t("settings.tools.namedEditorsHint"))
            .mb(px(10.))
            .line_height(relative(1.5))
            .text_color(tokens.fg_dim);
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| self.drawn_row(at, row, cx).into_any_element())
            .collect();
        let add = Button::new("add-editor", cx.t("settings.tools.addEditor"))
            .disabled(self.is_adding)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let editors = SettingSection::new(cx.t("settings.tools.externalEditor"))
            .child(program)
            .child(heading)
            .child(about)
            .children(rows)
            .child(buttons().child(add));
        let tools = SettingSection::new(cx.t("settings.tools.mergeDiff"))
            .hint(cx.t("settings.tools.toolsHint"))
            .child(self.merge.row(cx))
            .child(self.diff.row(cx));
        div().child(terminal).child(editors).child(tools)
    }
}
