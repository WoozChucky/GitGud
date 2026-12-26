//! What is remembered from one start to the next beside the settings: sizes of
//! panes, hidden branches, drafts. Both interfaces share the keys, which are
//! those of the web page: `gg.` and a name.

use std::collections::BTreeMap;

use gpui::{App, Global};
use gud_app::Core;
use gud_ui_core::Save;
use serde_json::Value;

struct Memory {
    core: Core,
    values: BTreeMap<String, Value>,
}

impl Global for Memory {}

/// Before anything asks for a value.
pub(crate) fn init(core: &Core, cx: &mut App) {
    let values = core.ui_state_all().map(|state| state.values).unwrap_or_default();
    cx.set_global(Memory { core: core.clone(), values });
}

pub fn get(key: &str, cx: &App) -> Option<Value> {
    cx.try_global::<Memory>()?.values.get(key).cloned()
}

/// Everything, for what is spread over many keys.
pub(crate) fn all(cx: &App) -> impl Iterator<Item = (&str, &Value)> {
    let memory = cx.try_global::<Memory>().into_iter();
    memory.flat_map(|memory| memory.values.iter().map(|(key, value)| (key.as_str(), value)))
}

/// The core writes it to its file a moment later, and at the end of the program.
pub fn set(save: impl Into<Option<Save>>, cx: &mut App) {
    let Some(Save { key, value }) = save.into() else { return };
    if !cx.has_global::<Memory>() {
        return; // the gallery
    }
    let memory = cx.global_mut::<Memory>();
    if value.is_null() {
        memory.values.remove(&key);
    } else {
        memory.values.insert(key.clone(), value.clone());
    }
    let _ = memory.core.ui_state_set(key, value); // it only changes what is in memory
}
