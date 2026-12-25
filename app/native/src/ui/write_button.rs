use std::rc::Rc;

use gpui::{div, prelude::*, px, App, ElementId, SharedString, Window};

use super::{Button, ButtonKind, IconName};
use crate::texts::Translate as _;

/// What the AI does or can do for a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writing {
    /// No provider is connected.
    SetUp,
    Ready {
        /// What it wrote has taken the place of something else.
        can_undo: bool,
    },
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritePress {
    SetUp,
    Write,
    Stop,
    Undo,
}

type OnPress = Rc<dyn Fn(WritePress, &mut Window, &mut App)>;

/// Lets the AI write a text: a commit message, a pull request.
#[derive(IntoElement)]
pub struct WriteButton {
    id: ElementId,
    writing: Writing,
    disabled: bool,
    is_lit: bool,
    write_title: SharedString,
    set_up: (SharedString, SharedString),
    on_press: OnPress,
}

impl WriteButton {
    /// With the texts for a commit message. `title` explains the button that
    /// writes, or says why it is disabled.
    pub fn new(
        id: impl Into<ElementId>,
        writing: Writing,
        title: impl Into<SharedString>,
        on_press: impl Fn(WritePress, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Self {
        Self {
            id: id.into(),
            writing,
            disabled: false,
            is_lit: false,
            write_title: title.into(),
            set_up: (cx.t("tabs.changes.setUpAi"), cx.t("tabs.changes.setUpAiTitle")),
            on_press: Rc::new(on_press),
        }
    }

    /// There is nothing to write about.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its icon has the colour of GitGud, as beside a commit message.
    pub fn lit(mut self) -> Self {
        self.is_lit = true;
        self
    }

    /// Another text for the button without a provider, and for its tooltip.
    pub fn set_up(mut self, label: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        self.set_up = (label.into(), title.into());
        self
    }
}

impl RenderOnce for WriteButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let press = |button: Button, what: WritePress| {
            let on_press = self.on_press.clone();
            button.on_click(move |_, window, cx| on_press(what, window, cx))
        };
        let id = self.id.clone();
        // One button, whatever it does now, so that it keeps the keyboard.
        let main = |label: SharedString| Button::new((id.clone(), "write"), label).icon_lit(self.is_lit);
        let undo = matches!(self.writing, Writing::Ready { can_undo: true }).then(|| {
            let undo = Button::new((id.clone(), "undo"), cx.t("tabs.changes.undoWriting"));
            let undo = undo.kind(ButtonKind::Ghost).tooltip(cx.t("tabs.changes.undoWritingTitle"));
            press(undo, WritePress::Undo)
        });
        let main = match self.writing {
            Writing::SetUp => {
                let (label, title) = self.set_up.clone();
                let button = main(label).kind(ButtonKind::Ghost).icon(IconName::Sparkle).tooltip(title);
                press(button, WritePress::SetUp)
            }
            Writing::Running => press(main(cx.t("tabs.changes.stopWriting")).busy(), WritePress::Stop),
            Writing::Ready { .. } => {
                let button = main(cx.t("tabs.changes.write")).icon(IconName::Sparkle);
                press(button.tooltip(self.write_title.clone()).disabled(self.disabled), WritePress::Write)
            }
        };
        div().flex().items_center().gap(px(6.)).children(undo).child(main)
    }
}
