//! Which AI writes texts, and how. The keys are never read back from the core.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{div, prelude::*, AnyWindowHandle, App, Context, SharedString, Subscription, Window};
use gud_app::ai::{AiConfigView, AiProviderView};
use gud_app::{without, Core, CoreTask, ProfileId};

use super::parts::{buttons, card, Choice, Line};
use crate::accounts::Owner;
use crate::app::{tell_error, AppModel};
use crate::bridge::Epoch;
use crate::overlay::{ConfirmDialog, FormDialog, FormField, FormValues};
use crate::texts::{error_text, texts, words, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    badge, paragraph, visible, Button, ButtonKind, EmptyState, IconButton, IconName, SelectOption,
    SettingSection,
};

/// They only fill the form.
struct Preset {
    label: &'static str,
    name: &'static str,
    url: &'static str,
    models: &'static str,
}

const PRESETS: [Preset; 3] = [
    Preset {
        label: "OpenAI",
        name: "openai",
        url: "https://api.openai.com/v1",
        models: "gpt-4o-mini, gpt-4o",
    },
    Preset {
        label: "Ollama",
        name: "ollama",
        url: "http://localhost:11434/v1",
        models: "llama3.1, qwen2.5-coder",
    },
    Preset { label: "LM Studio", name: "lmstudio", url: "http://localhost:1234/v1", models: "" },
];

#[derive(Default)]
enum State {
    #[default]
    Loading,
    Failed(String),
    Known(AiConfigView),
}

impl State {
    fn config(&self) -> Option<&AiConfigView> {
        match self {
            Self::Known(config) => Some(config),
            _ => None,
        }
    }
}

type Shared = Rc<RefCell<State>>;

pub struct AiTab {
    owner: Owner,
    state: Shared,
    /// Only the last answer says what is stored now.
    asked: Epoch,
    active: Choice,
    commit: Choice,
    explain: Choice,
    instructions: Line,
    _changes: Subscription,
}

/// What a provider offers, or all do while none is in use, and the one that was
/// chosen before.
fn models(config: &AiConfigView, chosen: Option<&String>, cx: &App) -> Vec<SelectOption> {
    let is_used = |one: &&AiProviderView| config.active.as_ref().is_none_or(|active| *active == one.name);
    let mut seen = BTreeSet::new();
    let offered = config.providers.iter().filter(is_used).flat_map(|one| &one.models);
    let mut options = vec![SelectOption::new("", cx.t("settings.ai.providerDefault"))];
    options.extend(
        offered.filter(|model| seen.insert(*model)).map(|one| SelectOption::new(one.clone(), one.clone())),
    );
    if let Some(model) = chosen.filter(|model| !seen.contains(model)) {
        let label = texts(cx).with("settings.ai.customModel", &[("model", model)]);
        options.push(SelectOption::new(model.clone(), label));
    }
    options
}

fn some(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

/// `name` when the provider is there already.
fn save(
    core: &Core,
    profile: ProfileId,
    name: String,
    is_new: bool,
    values: &FormValues,
) -> Result<AiConfigView, String> {
    let is_first = core.ai_get_config(profile.clone())?.providers.is_empty();
    let models = values.text("models").split(',').filter_map(some).collect();
    let url = values.text("url").trim().to_owned();
    let saved = core.ai_save_provider(
        profile.clone(),
        name.clone(),
        url,
        models,
        some(&values.text("model")),
        some(&values.text("key")),
    )?;
    // The only one there is must be the one to use.
    if is_first && is_new {
        core.ai_set_active(profile, Some(name))
    } else {
        Ok(saved)
    }
}

fn delete(core: &Core, profile: ProfileId, name: String) -> Result<AiConfigView, String> {
    core.ai_delete_provider(profile, name)
}

/// What else can be chosen or typed.
#[derive(Clone)]
enum Change {
    Active(Option<String>),
    Model { task: &'static str, model: Option<String> },
    Instructions(String),
}

fn set(core: &Core, profile: ProfileId, change: Change) -> Result<AiConfigView, String> {
    match change {
        Change::Active(name) => core.ai_set_active(profile, name),
        Change::Model { task, model } => core.ai_set_task_model(profile, task.into(), model),
        Change::Instructions(text) => core.ai_set_instructions(profile, text),
    }
}

impl AiTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = Owner::now(cx);
        let state = Shared::default();
        // The language can be another one.
        let changes = cx.observe_in(&AppModel::get(cx), window, |this: &mut Self, _, window, cx| {
            this.follow(window, cx);
        });
        let of = state.clone();
        let active = Choice::new(
            words(|cx| cx.t("settings.aiGeneral.active")),
            move |cx| {
                let state = of.borrow();
                let config = state.config();
                let names = config.iter().flat_map(|config| &config.providers).map(|one| &one.name);
                let none = SelectOption::new("", cx.t("settings.ai.noneDisabled"));
                let options = names.map(|name| SelectOption::new(name.clone(), name.clone()));
                let now = config.and_then(|config| config.active.clone()).unwrap_or_default();
                (std::iter::once(none).chain(options).collect(), now.into())
            },
            |this: &mut Self, name, window, cx| this.change(Change::Active(some(&name)), window, cx),
            window,
            cx,
        );
        let mut model = |label, task, chosen: fn(&AiConfigView) -> Option<&String>| {
            let of = state.clone();
            let now = move |cx: &App| {
                let state = of.borrow();
                let Some(config) = state.config() else { return Default::default() };
                let chosen = chosen(config);
                (models(config, chosen, cx), chosen.cloned().unwrap_or_default().into())
            };
            let choose =
                move |this: &mut Self, model: SharedString, window: &mut Window, cx: &mut Context<Self>| {
                    this.change(Change::Model { task, model: some(&model) }, window, cx);
                };
            Choice::new(label, now, choose, window, cx)
        };
        let commit = model(words(|cx| cx.t("settings.aiGeneral.commitModel")), "commit", |config| {
            config.commit_message_model.as_ref()
        });
        let explain = model(words(|cx| cx.t("settings.aiGeneral.explainModel")), "explain", |config| {
            config.explain_model.as_ref()
        });
        let instructions = Self::instructions(&owner, &state, window, cx);
        let mut this = Self {
            owner,
            state,
            asked: Epoch::default(),
            active,
            commit,
            explain,
            instructions,
            _changes: changes,
        };
        this.load(window, cx);
        this
    }

    fn instructions(owner: &Owner, state: &Shared, window: &mut Window, cx: &mut Context<Self>) -> Line {
        let (of, owner, this, on) = (state.clone(), owner.clone(), cx.weak_entity(), window.window_handle());
        let now = move |_: &App| {
            let state = of.borrow();
            state.config().map(|config| config.user_instructions.clone()).unwrap_or_default().into()
        };
        let save = move |text: String, cx: &mut App| {
            let change = Change::Instructions(text);
            let here = {
                let (this, change) = (this.clone(), change.clone());
                on.update(cx, |_, window, cx| this.update(cx, |this, cx| this.change(change, window, cx)))
            };
            if !matches!(here, Ok(Ok(()))) {
                // The page was closed while it was typed.
                let saved = owner.run_ordered(move |core, profile| set(core, profile, change), cx);
                cx.spawn(async move |cx| {
                    if let Err(error) = saved.await {
                        cx.update(|cx| tell_error(error, cx));
                    }
                })
                .detach();
            }
        };
        let label = words(|cx| cx.t("settings.aiGeneral.instructions"));
        let line = Line::area(label, now, save, window, cx);
        line.placeholder(words(|cx| cx.t("settings.aiGeneral.instructionsPlaceholder")), window, cx)
    }

    // ---- what the core is asked for ----

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        *self.state.borrow_mut() = State::Loading;
        let task = self.owner.run_ordered(|core, profile| core.ai_get_config(profile), cx);
        self.apply(task, window, cx);
    }

    fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.owner.run_ordered(move |core, profile| set(core, profile, change), cx);
        self.apply(task, window, cx);
    }

    fn apply(&mut self, task: CoreTask<AiConfigView>, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.asked.next();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.owner.is_shown() {
                    return;
                }
                if let Err(error) = this.answered(answer, cx) {
                    if this.state.borrow().config().is_some() {
                        tell_error(error, cx);
                    } else {
                        *this.state.borrow_mut() = State::Failed(error);
                        cx.notify();
                    }
                }
                // Another change is on its way, and shown.
                if latest.holds() {
                    this.follow(window, cx);
                }
            });
        })
        .detach();
    }

    fn answered(
        &mut self,
        answer: Result<AiConfigView, String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let config = answer?;
        let active = config.active.clone();
        *self.state.borrow_mut() = State::Known(config);
        AppModel::get(cx).update(cx, |model, cx| model.set_ai(active, cx));
        cx.notify();
        Ok(())
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.borrow().config().is_some() {
            for choice in [&self.active, &self.commit, &self.explain] {
                choice.follow(cx);
            }
            self.instructions.follow(window, cx);
        }
        cx.notify();
    }

    // ---- the form ----

    fn edit(
        &mut self,
        provider: Option<&AiProviderView>,
        preset: Option<&Preset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = match provider {
            Some(provider) => texts(cx).with("settings.aiForm.edit", &[("name", &provider.name)]).into(),
            None => cx.t("settings.aiForm.add"),
        };
        let key_hint = match provider {
            Some(provider) if provider.has_key => cx.t("settings.aiForm.keyKept"),
            _ => cx.t("settings.aiForm.keyHint"),
        };
        let of = |saved: Option<String>, preset: Option<&'static str>| {
            saved.or(preset.map(str::to_owned)).unwrap_or_default()
        };
        // The name says which one it is, and where its key is.
        let name = provider.is_none().then(|| {
            let field = FormField::text("name", cx.t("settings.aiForm.name")).placeholder("openai");
            field.value(preset.map(|preset| preset.name).unwrap_or_default()).required()
        });
        let url = of(provider.map(|one| one.base_url.clone()), preset.map(|one| one.url));
        let models = of(provider.map(|one| one.models.join(", ")), preset.map(|one| one.models));
        let model = of(provider.and_then(|one| one.default_model.clone()), None);
        let rest = [
            FormField::text("url", cx.t("settings.aiForm.url"))
                .placeholder("https://api.openai.com/v1")
                .value(url)
                .required(),
            FormField::text("models", cx.t("settings.aiForm.models"))
                .value(models)
                .hint(cx.t("settings.aiForm.modelsHint")),
            FormField::text("model", cx.t("settings.aiForm.defaultModel")).value(model),
            FormField::password("key", cx.t("settings.aiForm.key")).hint(key_hint),
        ];
        let (this, known) = (cx.weak_entity(), provider.map(|one| one.name.clone()));
        let submit = move |values: FormValues, window: &mut Window, cx: &mut App| {
            let sent = this.update(cx, |this, cx| this.submit(known.clone(), values, window, cx));
            sent.unwrap_or_else(|_| gpui::Task::ready(Ok(())))
        };
        let fields = name.into_iter().chain(rest).collect();
        window.defer(cx, move |window, cx| {
            drop(FormDialog::new(title, cx.t("common.save"), fields, submit).ask(window, cx));
        });
    }

    fn submit(
        &mut self,
        known: Option<String>,
        values: FormValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        let is_new = known.is_none();
        let name = known.unwrap_or_else(|| values.text("name").trim().to_owned());
        let is_taken = {
            let state = self.state.borrow();
            state.config().is_some_and(|config| config.providers.iter().any(|one| one.name == name))
        };
        if is_new && is_taken {
            // It would take the key of that one to another address.
            let error = texts(cx).with("settings.aiForm.nameTaken", &[("name", &name)]);
            return gpui::Task::ready(Err(error));
        }
        let key = values.text("key");
        let task =
            self.owner.run_ordered(move |core, profile| save(core, profile, name, is_new, &values), cx);
        let latest = self.asked.next();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await.map_err(|error| without(&error, &[&key]))?;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.owner.is_shown() && this.answered(Ok(answer), cx).is_ok() && latest.holds() {
                    this.follow(window, cx);
                }
            });
            Ok(())
        })
    }

    fn remove(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = texts(cx).with("settings.aiForm.removeTitle", &[("name", &name)]);
        let dialog = ConfirmDialog::new(title).message(cx.t("settings.aiForm.removeHint"));
        let dialog = dialog.confirm_label(cx.t("common.remove")).danger();
        let (this, on): (_, AnyWindowHandle) = (cx.weak_entity(), window.window_handle());
        window.defer(cx, move |window, cx| {
            let answer = dialog.ask(window, cx);
            cx.spawn(async move |cx| {
                if answer.await {
                    let _ = on.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            let task =
                                this.owner.run_ordered(move |core, profile| delete(core, profile, name), cx);
                            this.apply(task, window, cx);
                        })
                    });
                }
            })
            .detach();
        });
    }

    fn card(&self, provider: &AiProviderView, cx: &Context<Self>) -> impl IntoElement {
        let about = [(crate::ui::one_line(&provider.base_url), tokens(cx).fg_dim)];
        let id = SharedString::from(provider.name.clone()).into();
        let (of, name) = (provider.name.clone(), provider.name.clone());
        let edit =
            Button::new("edit", cx.t("common.edit")).on_click(cx.listener(move |this, _, window, cx| {
                let state = this.state.clone();
                let state = state.borrow();
                let provider =
                    state.config().and_then(|config| config.providers.iter().find(|one| one.name == of));
                if provider.is_some() {
                    this.edit(provider, None, window, cx);
                }
            }));
        let remove = IconButton::new("remove", IconName::Trash, cx.t("common.remove"))
            .on_click(cx.listener(move |this, _, window, cx| this.remove(name.clone(), window, cx)));
        card(id, None, &provider.name, &about, cx)
            .children(provider.has_key.then(|| badge(cx.t("settings.ai.keyStored"), cx)))
            .child(edit)
            .child(remove)
    }
}

impl Render for AiTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.borrow();
        let config = match &*state {
            State::Loading => {
                return div().child(paragraph(cx.t("common.loading")).text_color(tokens(cx).fg_dim))
            }
            State::Failed(error) => {
                let retry = cx.listener(|this, _, window, cx| this.load(window, cx));
                let failed = EmptyState::new(IconName::Sparkle, cx.t("common.loadError"));
                return div().child(failed.hint(visible(&error_text(error, cx))).action(
                    "retry",
                    cx.t("common.retry"),
                    retry,
                ));
            }
            State::Known(config) => config,
        };
        let presets = PRESETS.iter().map(|preset| {
            let edit = cx.listener(move |this, _, window, cx| this.edit(None, Some(preset), window, cx));
            Button::new(preset.name, preset.label).kind(ButtonKind::Ghost).on_click(edit)
        });
        let add = Button::new("add", cx.t("settings.aiForm.add"))
            .on_click(cx.listener(|this, _, window, cx| this.edit(None, None, window, cx)));
        let providers = SettingSection::new(cx.t("settings.ai.providers"))
            .hint(cx.t("settings.ai.byokHint"))
            .children(config.providers.iter().map(|provider| self.card(provider, cx)))
            .child(
                buttons()
                    .child(add)
                    .child(paragraph(cx.t("settings.aiForm.presets")).text_color(tokens(cx).fg_dim))
                    .children(presets),
            );
        let usage = SettingSection::new(cx.t("settings.ai.usage"))
            .child(self.active.row(cx))
            .child(self.commit.row(cx))
            .child(self.explain.row(cx))
            .child(self.instructions.row(cx));
        div().child(providers).child(usage)
    }
}
