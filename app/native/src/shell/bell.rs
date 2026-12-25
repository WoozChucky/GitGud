//! How much is unread, and the list of it.

use gpui::{
    deferred, div, prelude::*, px, App, Context, Entity, FocusHandle, KeyDownEvent, MouseDownEvent, Role,
    ScrollHandle, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, SelectableText, TestSupportExt as _};
use gud_ui_core::history::SettingsTab;
use gud_ui_core::notices::{Facts, Notice};

use crate::app::{actions, notices, AppModel, NoticeStore};
use crate::dates;
use crate::overlay::layer;
use crate::settings;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    in_sight, tooltip, tooltips_only_in, Anchor, Button, Icon, IconButton, IconName, Press, ToggleRow,
};

pub struct Bell {
    store: Entity<NoticeStore>,
    place: Anchor,
    /// Where the list is.
    card: Anchor,
    button: FocusHandle,
    /// The list has the keyboard while it is open.
    list: FocusHandle,
    is_open: bool,
    only_unread: bool,
    scroll: ScrollHandle,
    _changes: Subscription,
}

fn icon(facts: &Facts) -> IconName {
    match facts {
        Facts::Update { .. } => IconName::Pull,
        Facts::Commits { .. } => IconName::Commit,
        Facts::Pull { .. } | Facts::Pulls { .. } => IconName::Pulls,
        Facts::Issue { .. } | Facts::Issues { .. } => IconName::Ring,
        Facts::Kept { .. } => IconName::Stash,
        Facts::Error { .. } => IconName::Cross,
        Facts::Native => IconName::Sparkle,
    }
}

impl Bell {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = notices(cx);
        Self {
            place: Anchor::default(),
            card: Anchor::default(),
            button: cx.focus_handle(),
            list: cx.focus_handle(),
            is_open: false,
            only_unread: false,
            scroll: ScrollHandle::new(),
            _changes: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open {
            return self.close(window, cx);
        }
        self.is_open = true;
        self.only_unread = false;
        tooltips_only_in(Some(&self.card), cx);
        self.list.focus(window, cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.list.contains_focused(window, cx) {
            self.button.focus(window, cx);
        }
        self.is_open = false;
        tooltips_only_in(None, cx);
        cx.notify();
    }

    fn change(&self, cx: &mut Context<Self>, read: bool, which: impl Fn(&Notice) -> bool) {
        self.store.update(cx, |store, cx| store.change(cx, |all| all.set_read(read, which)));
    }

    /// What a notice leads to; nothing for an error and for what has a button.
    fn follow(&mut self, notice: &Notice, window: &mut Window, cx: &mut Context<Self>) {
        self.change(cx, true, |other| other.id == notice.id);
        self.close(window, cx);
        match &notice.facts {
            Facts::Error { .. } | Facts::Kept { .. } => {}
            Facts::Update { .. } => window.defer(cx, |window, cx| {
                AppModel::get(cx).update(cx, |model, cx| model.install_update(window, cx));
            }),
            _ => {
                let notice = notice.clone();
                cx.defer(move |cx| AppModel::get(cx).update(cx, |model, cx| model.open_notice(&notice, cx)));
            }
        }
    }

    fn bring_back(&self, notice: &Notice, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Facts::Kept { path, copy, .. } = &notice.facts else { return None };
        let (path, copy, id) = (path.clone(), copy.clone(), notice.id.clone());
        let button = Button::new("bring-back", cx.t("notices.bringBack"))
            .tooltip(cx.t("notices.bringBackTitle"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change(cx, true, |other| other.id == id);
                this.close(window, cx);
                actions::bring_back(path.clone(), copy.clone(), cx);
            }));
        Some(div().flex().mt(px(4.)).child(button))
    }

    fn row(&self, notice: &Notice, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let text: SharedString = notice.facts.label().text(&texts(cx)).into();
        let is_error = matches!(notice.facts, Facts::Error { .. });
        let from: SharedString = match notice.facts.repo() {
            Some(repo) => repo.to_owned().into(),
            None if is_error => cx.t("notices.error"),
            None => "GitGud".into(),
        };
        let leads_nowhere = is_error || matches!(notice.facts, Facts::Kept { .. });
        // Where a press leads somewhere it cannot select too.
        let said = match leads_nowhere {
            true => SelectableText::new("said", text.clone())
                .in_paint_order()
                .selection_color(tokens.accent_selection)
                .into_any_element(),
            false => text.clone().into_any_element(),
        };
        let at = notice.at.div_euclid(1000);
        let head = div()
            .flex()
            .gap(px(8.))
            .text_size(tokens.text_sm)
            .text_color(tokens.fg_dim)
            .child(div().min_w_0().truncate().font_weight(tokens.semibold).child(from))
            .child(
                div()
                    .id("time")
                    .flex_none()
                    .tooltip(tooltip(dates::date_and_time(at)))
                    .child(dates::when(at, cx)),
            );
        let body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .text_size(tokens.text_md)
            .child(head)
            .child(
                div()
                    .id("text")
                    .test_support()
                    .max_h(tokens.text_md * 9.)
                    .overflow_y_scroll()
                    .line_height(gpui::relative(1.45))
                    .child(said),
            )
            .children(self.bring_back(notice, cx));
        let body = if !leads_nowhere {
            let mut press = Press::new("follow", text);
            let of = notice.clone();
            press.on_click =
                Some(Box::new(cx.listener(move |this, _, window, cx| this.follow(&of, window, cx))));
            let element = press.element(0., tokens.radius_sm).flex_1().min_w_0();
            element.hover(|style| style.text_color(tokens.fg).underline()).child(body).into_any_element()
        } else {
            div().flex_1().min_w_0().child(body).into_any_element()
        };
        let colour = match notice.read {
            _ if is_error => tokens.red,
            false => tokens.accent,
            true => tokens.fg_dim,
        };
        let (id, removed, is_read) = (notice.id.clone(), notice.id.clone(), notice.read);
        let (eye, label) = match is_read {
            true => (IconName::EyeOff, cx.t("notices.markUnread")),
            false => (IconName::Eye, cx.t("notices.markRead")),
        };
        div()
            .id(SharedString::from(notice.id.clone()))
            .flex_none()
            .flex()
            .items_start()
            .gap(px(2.))
            .py(px(8.))
            .pr(px(8.))
            .pl(px(12.))
            .border_b_1()
            .border_color(tokens.border)
            .text_color(if is_read { tokens.fg_dim } else { tokens.fg })
            .when(!is_read, |this| this.bg(tokens.wash_white))
            .child(
                div()
                    .flex_none()
                    .mt(px(3.))
                    .mr(px(8.))
                    .child(Icon::new(icon(&notice.facts)).size(px(15.)).colour(colour)),
            )
            .child(body)
            .child(IconButton::new("read", eye, label).on_click(
                cx.listener(move |this, _, _, cx| this.change(cx, !is_read, |other| other.id == id)),
            ))
            .child(IconButton::new("delete", IconName::Trash, cx.t("common.delete")).on_click(cx.listener(
                move |this, _, window, cx| {
                    // The button goes, and the keyboard with it.
                    this.list.focus(window, cx);
                    this.store.update(cx, |store, cx| store.change(cx, |all| all.remove(&removed)));
                },
            )))
    }

    /// Leads to where it is chosen what is told.
    fn choose(&self, cx: &mut Context<Self>) -> impl IntoElement {
        IconButton::new("choose", IconName::Sliders, cx.t("notices.settings"))
            .disabled(!settings::IS_THERE)
            .on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
                cx.defer(|cx| settings::open(SettingsTab::General, cx));
            }))
    }

    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let store = self.store.clone();
        let items = store.read(cx).items().to_vec();
        let (is_all_read, is_empty) = (items.iter().all(|item| item.read), items.is_empty());
        let shown: Vec<_> = items
            .iter()
            .filter(|item| !self.only_unread || !item.read)
            .map(|item| self.row(item, cx).into_any_element())
            .collect();
        let content = if shown.is_empty() {
            let text = if is_empty { cx.t("notices.none") } else { cx.t("notices.noneUnread") };
            let hint = div().px(px(24.)).py(px(28.)).text_center().text_color(tokens.fg_dim).child(text);
            hint.into_any_element()
        } else {
            let rows = div()
                .id("rows")
                .max_h_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(shown);
            let bar = Scrollbar::vertical(&self.scroll);
            div()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .child(rows)
                .child(in_sight(&self.scroll))
                .child(bar)
                .into_any_element()
        };
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .py(px(8.))
            .pr(px(8.))
            .pl(px(12.))
            .border_b_1()
            .border_color(tokens.border)
            .child(div().font_weight(gpui::FontWeight::BOLD).child(cx.t("notices.title")))
            .child(
                div().ml(px(8.)).child(
                    ToggleRow::new("filter", [cx.t("notices.all"), cx.t("notices.unread")])
                        .small()
                        .chosen(usize::from(self.only_unread))
                        .on_choose({
                            let this = cx.weak_entity();
                            move |chosen, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.only_unread = chosen == 1;
                                    cx.notify();
                                });
                            }
                        }),
                ),
            )
            .child(div().flex_1())
            .child(
                IconButton::new("read-all", IconName::Check, cx.t("notices.readAll"))
                    .disabled(is_all_read)
                    .on_click(cx.listener(|this, _, _, cx| this.change(cx, true, |_| true))),
            )
            .child(
                IconButton::new("clear", IconName::Trash, cx.t("notices.clear")).disabled(is_empty).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.list.focus(window, cx);
                        this.store.update(cx, |store, cx| store.change(cx, |all| all.clear()));
                    }),
                ),
            )
            .child(self.choose(cx));
        let room = window.viewport_size();
        let card = crate::ui::text(cx)
            .id("notices")
            .test_support()
            .role(Role::Dialog)
            .aria_label(cx.t("notices.title"))
            .track_focus(&self.list)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(window, cx);
                }
            }))
            .occlude()
            .absolute()
            .top(px(44.))
            .right(px(8.))
            .w(px(420.).min(room.width - px(16.)))
            .max_h(px(600.).min(room.height - px(84.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_md)
            .shadow(tokens.shadow_menu.boxes())
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                // The bell closes it by itself.
                if !this.place.bounds().contains(&event.position) {
                    this.close(window, cx);
                }
            }))
            .child(self.card.within())
            .child(head)
            .child(content);
        // As large as the window, wherever the bell is.
        let whole = gpui::anchored().position(gpui::point(px(0.), px(0.)));
        let whole = whole.child(div().relative().w(room.width).h(room.height).child(card));
        deferred(whole).with_priority(layer::POPUP)
    }
}

impl Render for Bell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let (unread, badge) = {
            let store = self.store.read(cx);
            (store.unread(), store.badge())
        };
        let label = match unread {
            0 => cx.t("notices.title"),
            n => texts(cx).with("notices.bell", &[("n", &n)]).into(),
        };
        let badge = badge.map(|count| {
            div()
                .absolute()
                .top(px(-2.))
                .right(px(-3.))
                .min_w(px(15.))
                .px(px(4.))
                .rounded(tokens.radius_pill)
                .bg(tokens.accent)
                .text_color(tokens.on_accent)
                .text_size(tokens.text_xs)
                .font_weight(tokens.semibold)
                .line_height(px(15.))
                .text_center()
                .child(count)
        });
        let button = IconButton::new("bell", IconName::Bell, label)
            .opened(self.is_open)
            .track_focus(&self.button)
            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)));
        div()
            .relative()
            .flex_none()
            .rounded(tokens.radius_sm)
            .when(self.is_open, |this| this.bg(tokens.wash_active))
            .child(self.place.around(button))
            .children(badge)
            .children(self.is_open.then(|| self.list(window, cx)))
    }
}

/// For tests and shortcuts: whether anything that floats is open.
pub fn covers(bell: &Entity<Bell>, cx: &App) -> bool {
    bell.read(cx).is_open() || crate::overlay::is_open(cx)
}
