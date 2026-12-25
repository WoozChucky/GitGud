//! Every component in every state, to look at and to try: start a debug build
//! with `--gallery`, or with `--gallery=fields` to begin at that page. Nothing
//! else of GitGud runs meanwhile. Its own texts are for developers only.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, SharedString,
    Subscription, Task, UniformListScrollHandle, Window,
};
use gpui_base::Scrollbar;
use gud_integrations::{Comment, Label, UserRef};
use gud_markdown::Breaks;

use crate::app::{DraftKey, Moment};
use crate::frame::Frame;
use crate::overlay::{self, ConfirmDialog, FormDialog, FormField, Menu, MenuItem, PromptDialog, Toast};
use crate::theme::tokens;
use crate::ui::pictures::PictureOf;
use crate::ui::{
    badge, caps, card_head, card_labels, card_user, card_value, day_and_time_ago, key_cap, label_chips,
    Avatar, Button, ButtonKind, Checkbox, Chip, ChipKind, CommentTexts, Comments, DetailCard, EmptyState,
    FileTree, HoverCard, Icon, IconButton, IconName, Markdown, PaneSize, Segment, Select, SelectOption,
    SettingRow, SettingSection, SettingText, Shown, Side, SortedFiles, Spinner, Splitter, TextArea,
    TextField, ToggleRow, TreeRow, WriteButton, Writing,
};
use crate::{texts, window};

macro_rules! pages {
    ($($page:ident $name:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Page { $($page,)* }

        impl Page {
            pub const ALL: &[Self] = &[$(Self::$page,)*];

            fn name(self) -> &'static str {
                match self { $(Self::$page => $name,)* }
            }
        }
    };
}

pages! {
    Controls "controls",
    Fields "fields",
    Lists "lists",
    Markdown "markdown",
    Hosts "hosts",
    Settings "settings",
    Menus "menus",
    Confirm "confirm",
    Prompt "prompt",
    Form "form",
    Toasts "toasts",
}

impl Page {
    /// The page the command line asks for, if it asks for the gallery.
    pub fn from_args(args: &[String]) -> Option<Self> {
        let wanted = args.iter().find_map(|arg| arg.strip_prefix("--gallery"))?;
        let name = wanted.strip_prefix('=').unwrap_or_default();
        Some(Self::ALL.iter().copied().find(|page| page.name() == name).unwrap_or(Self::Controls))
    }
}

pub fn open(page: Page, cx: &mut App) -> Task<Result<(), String>> {
    texts::init(Some("en"), cx);
    cx.spawn(async move |cx| {
        let content = move |window: &mut Window, cx: &mut Context<_>| {
            let gallery = cx.new(|cx| Gallery::new(page, window, cx));
            Frame::root(gallery, window, cx)
        };
        let window = window::open("GitGud gallery", false, content, cx).await?;
        let _ = window.handle.update(cx, |_, window, cx| {
            window.on_window_should_close(cx, |_, cx| {
                cx.quit();
                true
            });
        });
        Ok(())
    })
}

pub struct Gallery {
    page: Page,
    focus: FocusHandle,
    scroll: gpui::ScrollHandle,
    chosen: usize,
    ticked: bool,
    fields: Vec<(&'static str, Entity<TextField>)>,
    area: Entity<TextArea>,
    selects: Vec<(&'static str, Entity<Select>)>,
    files: Vec<String>,
    sorted: SortedFiles,
    collapsed: HashSet<String>,
    selected: Option<usize>,
    tree: UniformListScrollHandle,
    text: Entity<Markdown>,
    comments: Entity<Comments>,
    settings: [Entity<SettingText>; 2],
    left: Entity<PaneSize>,
    top: Entity<PaneSize>,
    _panes: [Subscription; 2],
}

impl Focusable for Gallery {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const STATES: [(&str, Shown); 4] = [
    ("normal", Shown::Real),
    ("under the mouse", Shown::Hovered),
    ("pressed", Shown::Pressed),
    ("keyboard focus", Shown::Focused),
];

impl Gallery {
    pub fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = Self::fields(window, cx);
        let selects = Self::selects(cx);
        let area = cx.new(|cx| {
            let area = TextArea::new("Message", window, cx).rows(6);
            area.set_text("Several lines.\nTab leaves the field.\n\nEnter starts a new line, and once there are more than fit, they scroll.", window, cx);
            area
        });
        let left = cx.new(|_| PaneSize::new(Side::Left, None, 260., 180., 480.));
        let top = cx.new(|_| PaneSize::new(Side::Top, None, 50., 10., 90.));
        let panes = [cx.observe(&left, |_, _, cx| cx.notify()), cx.observe(&top, |_, _, cx| cx.notify())];
        // Not before the window has its size: a menu closes when that changes.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            this.update_in(cx, |this, window, cx| this.go(page, window, cx))
        })
        .detach();
        let files = Self::files();
        Self {
            page,
            focus: cx.focus_handle(),
            scroll: gpui::ScrollHandle::new(),
            chosen: 1,
            ticked: true,
            fields,
            area,
            selects,
            sorted: SortedFiles::new(files.iter().map(String::as_str)),
            files,
            collapsed: HashSet::from(["docs".into()]),
            selected: Some(2),
            tree: UniformListScrollHandle::new(),
            text: cx.new(|cx| Markdown::new(TEXT, Breaks::Kept, cx)),
            comments: Self::comments(window, cx),
            settings: Self::settings(window, cx),
            left,
            top,
            _panes: panes,
        }
    }

    fn fields(window: &mut Window, cx: &mut Context<Self>) -> Vec<(&'static str, Entity<TextField>)> {
        let mut field = |label: &'static str, text: &'static str, change: fn(TextField) -> TextField| {
            let field = cx.new(|cx| {
                let field = change(TextField::new(label, window, cx)).placeholder("Nothing yet", window, cx);
                field.set_text(text, window, cx);
                field
            });
            (label, field)
        };
        let mut fields = vec![
            field("empty", "", |field| field),
            field("with a text", "feature/native-ui", |field| field),
            field("focused", "feature/native-ui", |field| field.shown(Shown::Focused)),
            field("disabled", "feature/native-ui", |field| field),
            field("of a dialog", "feature/native-ui", TextField::in_dialog),
            field("of a dialog, focused", "feature/native-ui", |field| {
                field.in_dialog().shown(Shown::Focused)
            }),
            field("for git's password", "feature/native-ui", TextField::of_git),
            field("spaces become dashes", "", |field| field.transform(|text| text.replace(' ', "-"))),
            field(
                "long",
                "A text that is much longer than the field it is in, so that it is cut off",
                |field| field,
            ),
        ];
        if let Some((_, disabled)) = fields.get(3) {
            disabled.update(cx, |field, cx| field.set_disabled(true, cx));
        }
        let secret = cx.new(|cx| {
            let field = TextField::new("password", window, cx).masked(window, cx);
            field.set_text("not a password", window, cx);
            field
        });
        fields.push(("password", secret));
        fields
    }

    fn selects(cx: &mut Context<Self>) -> Vec<(&'static str, Entity<Select>)> {
        let options = || {
            let options = [("merge", "Create a merge commit"), ("squash", "Squash"), ("rebase", "Rebase")];
            options.map(|(value, label)| SelectOption::new(value, label)).to_vec()
        };
        let mut select = |label: &'static str, change: fn(Select) -> Select| {
            (label, cx.new(|cx| change(Select::new(label, options(), "squash", cx))))
        };
        vec![
            select("select", |select| select),
            select("focused", |select| select.shown(Shown::Focused)),
            select("disabled", |select| select.disabled(true)),
            select("of a dialog", Select::in_dialog),
            select("of a dialog, focused", |select| select.in_dialog().shown(Shown::Focused)),
        ]
    }

    fn files() -> Vec<String> {
        let mut files: Vec<String> = [
            "README.md",
            "Cargo.toml",
            "app/native/src/ui/button.rs",
            "app/native/src/ui/field.rs",
            "app/native/src/overlay/menu.rs",
            "app/native/Cargo.toml",
            "docs/native-parity.md",
        ]
        .map(str::to_owned)
        .to_vec();
        files.extend((1..=200).map(|at| format!("app/ui/generated/part-{at:03}.ts")));
        files
    }

    pub fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        window.defer(cx, move |window, cx| match page {
            Page::Menus => show_menu(point(px(360.), px(200.)), window, cx),
            Page::Confirm => confirm(true, window, cx),
            Page::Prompt => prompt(window, cx),
            Page::Form => form(window, cx),
            Page::Toasts => overlay::show_toast(Toast::new("Pushed main to origin"), cx),
            _ => {}
        });
    }

    fn controls(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (kind, name) in
            ButtonKind::ALL.into_iter().zip(["Plain", "Primary", "Success", "Danger", "Ghost", "Link"])
        {
            let states = STATES.map(|(state, shown)| {
                Button::new(SharedString::from(format!("{name} {state}")), name).kind(kind).shown(shown)
            });
            let off = Button::new(SharedString::from(format!("{name} off")), name).kind(kind).disabled(true);
            let icon = Button::new(SharedString::from(format!("{name} icon")), name).kind(kind);
            let icon = icon.icon(IconName::Branch).tooltip("A button with an icon and a tooltip");
            rows.push(row(name, cx).children(states).child(off).child(icon).into_any_element());
        }
        let icons = STATES.map(|(state, shown)| {
            IconButton::new(state, IconName::Fetch, SharedString::from(state)).shown(shown)
        });
        rows.push(
            row("Icon buttons", cx)
                .children(icons)
                .child(IconButton::new("icon on", IconName::Terminal, "on").pressed(true))
                .child(IconButton::new("icon off", IconName::Push, "disabled").disabled(true))
                .child(IconButton::new("icon busy", IconName::Fetch, "busy").busy(true))
                .child(Spinner::new("spinner"))
                .into_any_element(),
        );
        let this = cx.weak_entity();
        let choose = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.chosen = at;
                cx.notify();
            });
        };
        let options = ["Unified", "Split", "File", "Blame"];
        let shown = STATES.map(|(_, shown)| shown);
        rows.push(
            row("Segments", cx)
                .child(Segment::new("segment", options).chosen(self.chosen).on_choose(choose.clone()))
                .child(Segment::new("segment states", options).chosen(1).shown(shown))
                .child(Segment::new("segment off", options).chosen(1).disabled(true))
                .into_any_element(),
        );
        rows.push(
            row("Toggle rows", cx)
                .child(ToggleRow::new("toggle", options).chosen(self.chosen).on_choose(choose))
                .child(ToggleRow::new("toggle states", options).chosen(0).shown(shown))
                .child(ToggleRow::new("toggle off", options).chosen(1).disabled(true))
                .into_any_element(),
        );
        let tick = Checkbox::new("tick", "Try me", self.ticked).on_change(cx.listener(
            |this, checked: &bool, _, cx| {
                this.ticked = *checked;
                cx.notify();
            },
        ));
        rows.push(
            row("Checkboxes", cx)
                .child(tick)
                .child(Checkbox::new("empty box", "Not ticked", false))
                .child(Checkbox::new("focused box", "Focused", true).shown(Shown::Focused))
                .child(Checkbox::new("disabled box", "Disabled", true).disabled(true))
                .into_any_element(),
        );
        rows.push(
            row("Small things", cx)
                .child(badge("12 commits", cx))
                .child(key_cap("Ctrl+Shift+P", cx))
                .child(caps("Local branches", cx))
                .into_any_element(),
        );
        let colour = tokens(cx).fg_dim;
        let icons = IconName::ALL.iter().map(|icon| Icon::new(*icon).size(px(16.)).colour(colour));
        rows.push(row("Icons", cx).children(icons).into_any_element());
        rows
    }

    fn all_fields(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line = |label: &'static str, field: AnyElement, cx: &App| {
            row(label, cx).child(div().w(px(320.)).child(field)).into_any_element()
        };
        let fields =
            self.fields.iter().map(|(label, field)| line(label, field.clone().into_any_element(), cx));
        let selects =
            self.selects.iter().map(|(label, select)| line(label, select.clone().into_any_element(), cx));
        let area = line("several lines", self.area.clone().into_any_element(), cx);
        fields.chain([area]).chain(selects).collect()
    }

    fn lists(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let rows = Rc::new(self.sorted.rows(&self.collapsed));
        let this = cx.weak_entity();
        let toggle = cx.listener(|this: &mut Self, path: &SharedString, _, cx| {
            if !this.collapsed.remove(path.as_str()) {
                this.collapsed.insert(path.to_string());
            }
            cx.notify();
        });
        let (names, selected) = (self.files.clone(), self.selected);
        let shown: usize = rows.iter().filter(|row| matches!(row, TreeRow::File { .. })).count();
        let tree = FileTree::new("tree", rows, &self.tree, toggle, move |at, depth, window, cx| {
            let tokens = crate::theme::tokens(cx);
            let path: SharedString = names.get(at).cloned().unwrap_or_default().into();
            let name = path.rsplit('/').next().unwrap_or_default().to_owned();
            let this = this.clone();
            let details = path.clone();
            let line = div()
                .id(("file", at))
                .role(gpui::Role::TreeItem)
                .aria_label(path)
                .w_full()
                .h(px(28.))
                .flex()
                .items_center()
                .gap(px(8.))
                .pl(FileTree::indent(depth))
                .pr(px(8.))
                .when(selected == Some(at), |this| this.bg(tokens.wash_selected))
                .when(selected != Some(at), |this| this.hover(|style| style.bg(tokens.wash_row)))
                .on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.selected = Some(at);
                        cx.notify();
                    });
                })
                .child(div().truncate().child(name));
            let card = HoverCard::new(("file", at), move |_, _| {
                div().child(details.clone()).child("Shown a moment after the mouse came.").into_any_element()
            });
            card.on(line, window, cx).into_any_element()
        });

        let width = px(self.left.read(cx).size());
        let share = gpui::relative(self.top.read(cx).size() / 100.);
        let list =
            div().relative().flex_none().w(width).h_full().child(PaneSize::measure(&self.left)).child(tree);
        let always = HoverCard::new("always", |_, _| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Describe the change"))
                .child("A card beside its row. It turns to the other side where there is no room.")
                .into_any_element()
        });
        let row = div().id("always").w(px(180.)).h(px(28.)).bg(tokens.wash_row).child("A row with a card");
        let empty = EmptyState::new(IconName::Folder, "No changes")
            .hint("What you change in the working tree is listed here, ready to be committed.")
            .action("open", "Open a repository", |_, _, cx| overlay::show_toast(Toast::new("Pressed"), cx));
        let small = EmptyState::new(IconName::Stash, "Nothing stashed").hint("Set changes aside").compact();
        let upper = div()
            .relative()
            .flex_none()
            .h(share)
            .overflow_hidden()
            .child(PaneSize::measure(&self.top))
            .child(div().p(px(16.)).child(always.always().on(row, window, cx)))
            .child(div().px(px(16.)).child(format!("{shown} files in the tree")));
        let lower =
            div().flex_1().min_h_0().overflow_hidden().flex().justify_around().child(empty).child(small);
        let right = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(PaneSize::measure_whole(&self.top))
            .child(upper)
            .child(Splitter::new("rows", "Resize rows", &self.top))
            .child(lower);
        div()
            .size_full()
            .flex()
            .child(list)
            .child(Splitter::new("columns", "Resize columns", &self.left))
            .child(right)
            .into_any_element()
    }

    fn comments(window: &mut Window, cx: &mut Context<Self>) -> Entity<Comments> {
        let texts = CommentTexts {
            empty: "No comments".into(),
            placeholder: "Write a comment".into(),
            send: "Comment".into(),
        };
        let send = |text: String, cx: &mut App| {
            let wait = cx.background_executor().timer(Duration::from_millis(900));
            cx.background_executor().spawn(async move {
                wait.await;
                match text.contains("fail") {
                    true => Err("The host does not answer".into()),
                    false => Ok(comment(3, "you", &text)),
                }
            })
        };
        let key = DraftKey::new("gallery", "comments", cx);
        cx.new(|cx| {
            let mut comments = Comments::new("comments", key, texts, send, window, cx);
            let texts = [
                "Looks good. With \u{201c}fail\u{201d} in a comment, sending it fails.",
                "See `src/main.rs` and [the plan](https://example.com):\n\n- one\n- two",
            ];
            let there = vec![comment(1, "ada", texts[0]), comment(2, "bob", texts[1])];
            comments.set(Moment::now(), there, cx);
            comments
        })
    }

    fn hosts(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let label = |name: &str, color: &str| Label { name: name.into(), color: color.into() };
        let labels = [label("bug", "d73a4a"), label("good first issue", "7057ff"), label("docs", "#fbca04")];
        let ada = UserRef { login: "ada".into(), avatar_url: None };
        let chips = ChipKind::ALL.map(|kind| Chip::state(kind, &format!("{kind:?}")));
        let mut rows = vec![
            row("States", cx).children(chips).into_any_element(),
            row("Labels", cx).children(label_chips(&labels)).into_any_element(),
            row("People", cx)
                .child(Avatar::of_user(&ada, 20.))
                .child(Avatar::new(PictureOf::Mail("".into()), "", 32.))
                .into_any_element(),
        ];
        let small = {
            let labels = labels.clone();
            move |_: &mut Window, cx: &mut App| {
                let lines = div().flex().flex_col().gap(px(6.));
                let opened = day_and_time_ago("2026-01-05T10:00:00Z", cx);
                lines
                    .child(card_head("Say why a push was refused", Some("#12".into()), cx))
                    .child(card_user(Some(&ada), cx))
                    .child(card_value("Opened".into(), opened, cx))
                    .children(card_labels(&labels, cx))
                    .into_any_element()
            }
        };
        let large = move |window: &mut Window, cx: &mut App| {
            let opened = day_and_time_ago("2026-01-05T10:00:00Z", cx).into_any_element();
            let labels = div().flex().flex_wrap().gap(px(4.)).children(label_chips(&labels));
            let card = DetailCard {
                title: "Say why a push was refused, and what to do about it".into(),
                number: "#12".into(),
                facts: vec![
                    ("status".into(), "Open".into_any_element()),
                    ("labels".into(), labels.into_any_element()),
                    ("opened".into(), opened),
                ],
                body: DetailCard::body("large".into(), &TEXT.repeat(2), window, cx),
            };
            card.into_any_element()
        };
        let place = |id: &'static str, cx: &App| {
            div().id(id).w(px(100.)).h(px(28.)).bg(tokens(cx).wash_row).child("A row")
        };
        let (first, second) = (place("small", cx), place("large", cx));
        let first = HoverCard::new("small", small).always().on(first, window, cx);
        let large = HoverCard::new("large", large).width(DetailCard::WIDTH).always();
        let second = large.on(second, window, cx);
        rows.push(row("A card", cx).child(first).pb(px(110.)).into_any_element());
        rows.push(row("With all of it", cx).child(second).into_any_element());
        rows
    }

    fn settings(window: &mut Window, cx: &mut Context<Self>) -> [Entity<SettingText>; 2] {
        let save = |text: String, cx: &mut App| {
            overlay::show_toast(Toast::new(format!("Saved: {text}")), cx);
            Task::ready(Ok(()))
        };
        [
            cx.new(|cx| SettingText::new("Editor", "code", save, window, cx)),
            cx.new(|cx| SettingText::area("Rules", "Short and plain.", save, window, cx)),
        ]
    }

    fn all_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let [editor, rules] = &self.settings;
        let writing = [
            ("set up", Writing::SetUp),
            ("ready", Writing::Ready { can_undo: false }),
            ("running", Writing::Running),
            ("written", Writing::Ready { can_undo: true }),
        ];
        let writing = writing.map(|(id, writing)| {
            let press = |press, _: &mut Window, cx: &mut App| {
                overlay::show_toast(Toast::new(format!("Pressed: {press:?}")), cx);
            };
            WriteButton::new(id, writing, "With Claude", press, cx)
        });
        let tools = SettingSection::new("Tools")
            .hint("What opens files. It is saved when the field is left.")
            .child(SettingRow::new("Editor").hint("A name or a path.").child(editor.clone()))
            .child(SettingRow::new("Rules for messages").child(rules.clone()));
        let talk = SettingSection::new("Comments").child(self.comments.clone());
        div()
            .max_w(px(784.))
            .px(px(32.))
            .py(px(22.))
            .child(tools)
            .child(row("The AI", cx).children(writing).mb(px(28.)))
            .child(talk)
            .into_any_element()
    }

    fn floating(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let menu = Button::new("menu", "Menu").on_click(|event, window, cx| {
            show_menu(event.position() + point(px(0.), px(8.)), window, cx);
        });
        let sure = Button::new("sure", "Confirm").on_click(|_, window, cx| confirm(false, window, cx));
        let delete =
            Button::new("delete", "Confirm, dangerous").on_click(|_, window, cx| confirm(true, window, cx));
        let name = Button::new("name", "Prompt").on_click(|_, window, cx| prompt(window, cx));
        let fill = Button::new("fill", "Form").on_click(|_, window, cx| form(window, cx));
        let said = Button::new("said", "Message")
            .on_click(|_, _, cx| overlay::show_toast(Toast::new("Pushed main to origin"), cx));
        let failed = Button::new("failed", "Error").on_click(|_, _, cx| {
            overlay::show_toast(Toast::error("The remote refused the push: main is protected"), cx);
        });
        vec![
            row("Menus", cx).child(menu).into_any_element(),
            row("Dialogs", cx).child(sure).child(delete).child(name).child(fill).into_any_element(),
            row("Messages", cx).child(said).child(failed).into_any_element(),
        ]
    }
}

/// One of everything that a description can have.
const TEXT: &str = "\
A push that the server refuses says only **failed**. It should say _why_, see
[the report](https://example.com/report) and `src/push.rs`.

#### What to do

1. Read what git says
2. Show it
   - in the message
   - behind the bell

- [x] in English
- [ ] in Spanish

> The remote refused the push:
> main is protected

```rust
fn refused(output: &str) -> Option<&str> {
    output.lines().find(|line| line.starts_with(\" ! [remote rejected]\")) // a long line that scrolls to the side
}
```

| Server | Says why | Since |
|---|---|---|
| GitHub | yes, with a [link](https://example.com) | always |
| GitLab | yes | 12.0 |

---

The end, with ~~nothing~~ more.

";

fn comment(id: u64, login: &str, body: &str) -> Comment {
    let author = UserRef { login: login.into(), avatar_url: None };
    Comment { id: id.to_string(), author, body: body.into(), created_at: "2026-01-05T10:00:00Z".into() }
}

fn row(label: &'static str, cx: &App) -> Div {
    let tokens = tokens(cx);
    let label =
        div().flex_none().w(px(140.)).text_color(tokens.fg_dim).text_size(tokens.text_sm).child(label);
    div().flex().flex_wrap().items_center().gap(px(12.)).child(label)
}

fn show_menu(at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    let item = |label: &'static str| {
        MenuItem::new(label, move |_, cx| overlay::show_toast(Toast::new(format!("Picked: {label}")), cx))
    };
    let resets = vec![item("Soft"), item("Mixed"), item("Hard").danger()];
    let items = vec![
        MenuItem::hint("feature/native-ui"),
        item("Check out"),
        item("Merge into main"),
        item("Rename").disabled(true),
        MenuItem::more("Reset main to here", resets).separated(),
        item("Copy name"),
        item("Delete").danger().separated(),
    ];
    overlay::open_menu(Menu::new(at, items), window, cx);
}

fn tell<T: Default + std::fmt::Debug + 'static>(answer: overlay::Answer<T>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| overlay::show_toast(Toast::new(format!("Answer: {answer:?}")), cx));
    })
    .detach();
}

fn confirm(danger: bool, window: &mut Window, cx: &mut App) {
    let dialog = match danger {
        false => ConfirmDialog::new("Merge main into feature/native-ui?"),
        true => ConfirmDialog::new("Delete feature/native-ui?")
            .message("2 commits are only on this branch:\nDescribe the window\nDraw the window")
            .confirm_label("Delete branch")
            .danger(),
    };
    tell(dialog.ask(window, cx), cx);
}

fn prompt(window: &mut Window, cx: &mut App) {
    let dialog = PromptDialog::new("Rename branch")
        .message("The branch on the remote keeps its name.")
        .value("feature/native-ui")
        .confirm_label("Rename");
    tell(dialog.ask(window, cx), cx);
}

fn form(window: &mut Window, cx: &mut App) {
    let fields = vec![
        FormField::text("name", "Name")
            .placeholder("feature/…")
            .value("fail")
            .hint("With “fail” in it, the form says what went wrong.")
            .required()
            .transform(|text| text.replace(' ', "-")),
        FormField::text("folder", "Folder")
            .value("C:/src")
            .browse(|_, _| Task::ready(Ok(Some("C:/src/somewhere-else".into())))),
        FormField::password("token", "Token").placeholder("Paste it here"),
        FormField::select(
            "how",
            "How",
            vec![SelectOption::new("merge", "Create a merge commit"), SelectOption::new("squash", "Squash")],
        ),
        FormField::multiline("text", "Description").placeholder("What and why"),
        FormField::checkbox("push", "Push it at once", true),
    ];
    let form = FormDialog::new("New branch", "Create", fields, |values, _, cx| {
        let wait = cx.background_executor().timer(Duration::from_millis(700));
        cx.spawn(async move |_| {
            wait.await;
            match values.text("name").contains("fail") {
                true => Err("fatal: a branch named 'fail' already exists".into()),
                false => Ok(()),
            }
        })
    });
    let form = form.message("It starts at the commit you are on.").link("Create a token", |_, _, cx| {
        overlay::show_toast(Toast::new("Would open the browser"), cx);
    });
    tell(form.ask(window, cx), cx);
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let go = cx.listener(|this: &mut Self, at: &usize, window, cx| {
            if let Some(page) = Page::ALL.get(*at) {
                this.go(*page, window, cx);
            }
        });
        let at = Page::ALL.iter().position(|page| *page == self.page).unwrap_or(0);
        let pages = Segment::new("pages", Page::ALL.iter().map(|page| page.name()))
            .chosen(at)
            .on_choose(move |at, window, cx| go(&at, window, cx));
        let rows = |rows: Vec<AnyElement>| div().flex().flex_col().gap(px(14.)).p(px(16.)).children(rows);
        let content = match self.page {
            Page::Controls => rows(self.controls(cx)).into_any_element(),
            Page::Fields => rows(self.all_fields(cx)).into_any_element(),
            Page::Lists => self.lists(window, cx),
            Page::Markdown => {
                div().p(px(16.)).child(div().w(px(560.)).child(self.text.clone())).into_any_element()
            }
            Page::Hosts => rows(self.hosts(window, cx)).into_any_element(),
            Page::Settings => self.all_settings(cx),
            _ => rows(self.floating(cx)).into_any_element(),
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .p(px(12.))
                    .bg(tokens.bg_alt)
                    .border_b_1()
                    .border_color(tokens.border)
                    .child(pages),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("page")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(content),
                    )
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_names_a_page() {
        let page =
            |args: &[&str]| Page::from_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
        assert_eq!(page(&["C:/repo"]), None);
        assert_eq!(page(&["--gallery"]), Some(Page::Controls));
        assert_eq!(page(&["--gallery=form"]), Some(Page::Form));
        assert_eq!(page(&["--gallery=nothing"]), Some(Page::Controls));
    }
}
