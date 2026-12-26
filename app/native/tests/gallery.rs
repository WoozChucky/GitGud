//! What the gallery shows is what there is, so whatever holds for all
//! components is tested with it.

#![cfg(debug_assertions)] // as the gallery itself

mod common;

use common::Ui;
use gitgud_native::gallery::{Gallery, Page};
use gpui_kit::{Role, TestAppContext};

#[gpui_kit::test]
fn everything_has_a_role_and_a_name(cx: &mut TestAppContext) {
    let (mut ui, gallery) = Ui::open(cx, |window, cx| Gallery::new(Page::Controls, window, cx));
    ui.wait(400);
    let mut without = Vec::new();
    let mut roles = Vec::new();
    for page in Page::ALL {
        ui.with(|window, cx| gallery.update(cx, |gallery, cx| gallery.go(*page, window, cx)));
        for element in ui.elements() {
            // The frame of a text field is nothing by itself, the field in it
            // is; and a menu is named by what it belongs to.
            let (role, name) = (element.role(), element.label().unwrap_or_default());
            if element.path().last() == Some(&"field".into()) || role == Some(Role::Menu) {
                continue;
            }
            if role.is_none() || name.is_empty() {
                without.push(format!("{page:?} {:?} {role:?}", element.path()));
            }
            roles.extend(role.filter(|role| !roles.contains(role)));
        }
        ui.press("escape");
    }
    assert!(without.is_empty(), "{without:#?}");
    for role in [
        Role::Button,
        Role::CheckBox,
        Role::ComboBox,
        Role::Dialog,
        Role::MenuItem,
        Role::MultilineTextInput,
        Role::PasswordInput,
        Role::Splitter,
        Role::Status,
        Role::TextInput,
        Role::TreeItem,
    ] {
        assert!(roles.contains(&role), "{role:?} was not seen, so nothing was tested");
    }
}
