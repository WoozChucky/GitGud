//! The window as Windows sees it: where it is, when it can be seen, and how it
//! goes.
//!
//! It is drawn before anybody can see it. Until then it is cloaked, which means
//! that Windows treats it as visible but does not show it; a hidden window is
//! not drawn at all. While another GitGud still has its place, it also has no
//! button in the taskbar and stays away from the focus.
//!
//! What sends messages to the window (everything here but the attributes and
//! `needs_paint`) must
//! not be called while GPUI is being updated: it could not answer them. So
//! these functions are for the time between two updates.

use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui::{
    prelude::*, px, size, AnyWindowHandle, AsyncApp, Context, SharedString, TitlebarOptions, Window,
    WindowHandle, WindowOptions,
};
use gpui_base::Root;
use gud_app::placement::Placement;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, IsIconic, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPlacement, ShowWindow, GWL_EXSTYLE, SW_HIDE, SW_RESTORE, SW_SHOWMAXIMIZED,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WINDOWPLACEMENT, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
};

use crate::{fail, problems};

/// As in `tauri.conf.json`.
const SIZE: (f32, f32) = (1280., 800.);
const SMALLEST: (f32, f32) = (900., 600.);

/// Drawing has to work by then. Usually it takes a tenth of a second. Less than
/// whoever started the program waits, or the reason would be lost.
const PATIENCE: Duration = Duration::from_secs(8);

/// A window of ours, by its `HWND`. When it is gone, all of this does nothing.
#[derive(Clone, Copy)]
pub(crate) struct Native(isize);

impl Native {
    pub(crate) fn of(window: &Window) -> Option<Self> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get())),
            _ => None,
        }
    }

    fn attribute(self, attribute: i32, on: bool) -> bool {
        let value = i32::from(on);
        // SAFETY: both attributes take a BOOL, which lives as long as the call.
        unsafe { DwmSetWindowAttribute(self.0 as HWND, attribute as u32, (&raw const value).cast(), 4) == 0 }
    }

    /// Whether Windows shows it although it counts as visible.
    fn cloak(self, on: bool) -> bool {
        self.attribute(DWMWA_CLOAK, on)
    }

    /// GitGud is dark whatever Windows is.
    fn dark_title_bar(self) {
        self.attribute(DWMWA_USE_IMMERSIVE_DARK_MODE, true);
    }

    fn show(self, how: i32) {
        // SAFETY: no pointers but the handle.
        unsafe { ShowWindow(self.0 as HWND, how) };
    }

    /// Without a button in the taskbar and without the focus, however it is
    /// shown. Gives back the style it had.
    fn keep_away(self) -> isize {
        // SAFETY: no pointers but the handle.
        let style = unsafe { GetWindowLongPtrW(self.0 as HWND, GWL_EXSTYLE) };
        self.set_style(style & !(WS_EX_APPWINDOW as isize) | WS_EX_NOACTIVATE as isize);
        style
    }

    fn set_style(self, style: isize) {
        // SAFETY: as above.
        unsafe { SetWindowLongPtrW(self.0 as HWND, GWL_EXSTYLE, style) };
    }

    /// Whether the user can do anything with it. It looks the same.
    fn takes_input(self, does: bool) {
        // SAFETY: as above.
        unsafe { EnableWindow(self.0 as HWND, does.into()) };
    }

    /// Windows asks for that once no message waits any more. This itself sends
    /// none, so it may be called at any time. For a window that is gone Windows
    /// says yes as well, although it does nothing.
    pub(crate) fn needs_paint(self) -> bool {
        // SAFETY: no pointers but the handle; none means all of the window.
        unsafe { InvalidateRect(self.0 as HWND, std::ptr::null(), 0) != 0 }
    }

    /// Where it belongs when nothing is remembered: in the middle of the main
    /// screen, without the taskbar. GPUI would only put it there in its own
    /// `activate_window`, for which see `come_to_the_front`.
    fn first_bounds(self) -> Option<[i32; 4]> {
        let mut screen =
            MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut across, mut down) = (96, 96);
        let (mut outside, mut inside) = (RECT::default(), RECT::default());
        // SAFETY: each writes to one of the values above, whose size is given.
        let known = unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            GetMonitorInfoW(monitor, &mut screen) != 0
                && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut across, &mut down) == 0
                && GetWindowRect(self.0 as HWND, &mut outside) != 0
                && GetClientRect(self.0 as HWND, &mut inside) != 0
        };
        let frame = (
            (outside.right - outside.left) - (inside.right - inside.left),
            (outside.bottom - outside.top) - (inside.bottom - inside.top),
        );
        known.then(|| in_the_middle(screen.rcWork, across as f32 / 96., frame))
    }

    /// Windows only allows it to a program the user has just started or used, and
    /// lets the button in the taskbar blink otherwise. GPUI's `activate_window`
    /// gets around that with a made-up press of Alt, which goes to the program that
    /// is in front and can open its menu. So nothing here uses that.
    fn come_to_the_front(self) {
        // SAFETY: as above.
        unsafe { SetForegroundWindow(self.0 as HWND) };
    }

    fn placement(self) -> Option<WINDOWPLACEMENT> {
        let length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        let mut placement = WINDOWPLACEMENT { length, ..Default::default() };
        // SAFETY: `length` is set as required.
        (unsafe { GetWindowPlacement(self.0 as HWND, &mut placement) } != 0).then_some(placement)
    }

    /// The bounds it has when it is not maximized.
    fn normal_bounds(self) -> Option<[i32; 4]> {
        let RECT { left, top, right, bottom } = self.placement()?.rcNormalPosition;
        Some([left, top, right, bottom])
    }

    fn place(self, [left, top, right, bottom]: [i32; 4], how: i32) {
        let Some(mut placement) = self.placement() else { return };
        placement.showCmd = how as u32;
        placement.rcNormalPosition = RECT { left, top, right, bottom };
        // SAFETY: `length` came with the rest.
        unsafe { SetWindowPlacement(self.0 as HWND, &placement) };
    }
}

/// The bounds of a window whose content has the size of [`SIZE`], or as much of it
/// as the screen has room for. `frame` is what Windows puts around that.
fn in_the_middle(screen: RECT, scale: f32, frame: (i32, i32)) -> [i32; 4] {
    let side = |from: i32, to: i32, size: f32, frame: i32| {
        let size = ((size * scale).round() as i32).min(to - from);
        let start = from + (to - from - size) / 2 - frame / 2;
        (start, start + size + frame)
    };
    let (left, right) = side(screen.left, screen.right, SIZE.0, frame.0);
    let (top, bottom) = side(screen.top, screen.bottom, SIZE.1, frame.1);
    [left, top, right, bottom]
}

/// Whether Windows still tells the window where the mouse is while a button is
/// down, also beside it. GPUI asks for that, but does not hear when it ends.
pub fn has_mouse(window: &Window) -> bool {
    // SAFETY: only asks, about the windows of this thread.
    Native::of(window).is_none_or(|native| unsafe { GetCapture() } as isize == native.0)
}

/// What the program needs of its window later on.
#[derive(Clone)]
pub struct MainWindow {
    pub handle: WindowHandle<Root>,
    native: Native,
    /// Remembers where the window is.
    placement: Option<Rc<Placement>>,
}

/// Opens the window where it was last time if `remember` says so, and shows it
/// once it is drawn. The error is for the problem log.
pub async fn open(
    title: &'static str,
    remember: bool,
    content: impl FnOnce(&mut Window, &mut Context<Root>) -> Root + 'static,
    cx: &mut AsyncApp,
) -> Result<MainWindow, String> {
    prepare(title, cx).await?.show(remember, content, cx).await
}

/// A window that can be drawn, which nobody notices yet.
pub struct Prepared {
    handle: WindowHandle<Root>,
    native: Native,
    /// The style it has to get back, see [`Native::keep_away`].
    style: isize,
}

/// What is drawn to see whether that works: text and colours, for which the
/// graphics card has different programs.
struct Trial;

impl Render for Trial {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::text(cx).size_full().bg(crate::theme::tokens(cx).bg).child("GitGud")
    }
}

/// Opens the window, and finds out whether anything can be drawn at all. Reads
/// nothing of the user.
pub async fn prepare(title: &'static str, cx: &mut AsyncApp) -> Result<Prepared, String> {
    if fail::at("window") {
        return Err("the window fails on purpose".into());
    }
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_min_size: Some(size(px(SMALLEST.0), px(SMALLEST.1))),
            titlebar: Some(TitlebarOptions { title: Some(SharedString::from(title)), ..Default::default() }),
            show: false,
            focus: false,
            // Fetches and pushes go on while another program has the focus, and
            // what they say should not come later.
            inactive_frame_interval: None,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let trial = cx.new(|_| Trial);
            cx.new(|cx| Root::new(trial, window, cx))
        })
    });
    let handle = opening.await.map_err(|e| format!("the window does not open: {e:#}"))?;
    let native = handle.update(cx, |_, window, _| Native::of(window)).ok().flatten();
    let native = native.ok_or("the window closed at once")?;

    native.cloak(true);
    native.dark_title_bar();
    let style = native.keep_away();
    if let Some(bounds) = native.first_bounds() {
        native.place(bounds, SW_HIDE);
    }
    native.show(SW_SHOWNOACTIVATE);
    if fail::at("hang") {
        std::thread::sleep(Duration::from_secs(60));
    }
    match is_drawn(handle, cx).await {
        true => Ok(Prepared { handle, native, style }),
        false => Err("nothing can be drawn".into()),
    }
}

impl Prepared {
    /// Gives it its content and shows it, as [`open`] does. Whoever had its place
    /// has let go of it: this takes the focus.
    pub async fn show(
        self,
        remember: bool,
        content: impl FnOnce(&mut Window, &mut Context<Root>) -> Root + 'static,
        cx: &mut AsyncApp,
    ) -> Result<MainWindow, String> {
        let Self { handle, native, style } = self;
        // Windows only makes a button for the taskbar when a window is shown.
        native.show(SW_HIDE);
        native.set_style(style);
        let filled = AnyWindowHandle::from(handle).update(cx, |_, window, cx| {
            window.replace_root(cx, content);
        });
        filled.map_err(|_| "the window closed at once")?;
        show(handle, native, remember, cx).await
    }
}

async fn show(
    handle: WindowHandle<Root>,
    native: Native,
    remember: bool,
    cx: &mut AsyncApp,
) -> Result<MainWindow, String> {
    // Nobody has moved it yet, so only what changes that comes from the file.
    let before = native.normal_bounds();
    let placement = remember.then(|| Rc::new(Placement::restore(native.0)));
    let saved = native.normal_bounds().filter(|bounds| Some(*bounds) != before);

    let maximized = placement.as_ref().is_some_and(|placement| placement.maximized());
    let how = if maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL };
    match saved.or_else(|| native.first_bounds()) {
        Some(bounds) => native.place(bounds, how),
        None => native.show(how),
    }

    if !is_drawn(handle, cx).await {
        return Err("nothing can be drawn".into());
    }
    let _ = handle.update(cx, |_, window, cx| {
        // Windows' own colours changed, and GPUI follows them.
        let watch = window.observe_window_appearance(move |_, _| native.dark_title_bar());
        watch.detach();
        let Some(placement) = placement.clone() else { return };
        let (moved, left) = (placement.clone(), placement);
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                left.save();
            }
        });
        activation.detach();
        cx.observe_window_bounds(window, move |_, _, _| moved.save_toggle()).detach();
    });
    if !native.cloak(false) {
        return Err("the window cannot be shown".into());
    }
    native.come_to_the_front();
    Ok(MainWindow { handle, native, placement })
}

impl MainWindow {
    /// Remembers where the window is.
    pub fn save_place(&self) {
        if let Some(placement) = &self.placement {
            placement.save();
        }
    }

    /// For somebody who starts GitGud again, and wants to see it.
    pub fn come_to_the_front(&self) {
        // SAFETY: no pointers but the handle.
        if unsafe { IsIconic(self.native.0 as HWND) } != 0 {
            self.native.show(SW_RESTORE);
        }
        self.native.come_to_the_front();
    }

    /// For the time in which the other interface takes over.
    pub fn takes_input(&self, does: bool) {
        self.native.takes_input(does);
    }

    /// For the end of the program, which may still have something to save.
    pub fn hide(&self) {
        self.native.show(SW_HIDE);
    }
}

/// Waits until two whole frames were drawn without an error. One error is not
/// the end: GPUI may get the graphics device back.
async fn is_drawn(handle: WindowHandle<Root>, cx: &mut AsyncApp) -> bool {
    let start = Instant::now();
    while let Some(rest) = PATIENCE.checked_sub(start.elapsed()) {
        let before = problems::drawing_errors();
        if fail::at("draw") {
            log::error!(target: "gpui_renderer_d3d11", "nothing is drawn, on purpose");
        }
        let (sender, drawn) = oneshot::channel();
        // Each callback runs before its own frame, so the third is after two.
        if handle.update(cx, |_, window, _| after_frames(3, sender, window)).is_err() {
            return false;
        }
        let timer = cx.background_executor().timer(rest);
        match select(drawn, Box::pin(timer)).await {
            Either::Left((Ok(()), _)) if problems::drawing_errors() == before => return true,
            Either::Left((Ok(()), _)) => {}
            _ => return false,
        }
    }
    false
}

fn after_frames(count: u32, done: oneshot::Sender<()>, window: &mut Window) {
    // Without this nothing is drawn when nothing changed.
    window.refresh();
    window.on_next_frame(move |window, _| {
        if count > 1 {
            after_frames(count - 1, done, window);
        } else {
            let _ = done.send(()); // it took too long, and nobody waits
        }
    });
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Graphics::Gdi::{GetUpdateRect, ValidateRect};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };

    use super::*;

    #[test]
    fn the_first_place_is_the_middle_of_the_screen() {
        let screen = |left, top, right, bottom| RECT { left, top, right, bottom };
        // The content is 1280 by 800, the frame beside it 16 by 39.
        assert_eq!(in_the_middle(screen(0, 0, 1920, 1040), 1., (16, 39)), [312, 101, 1608, 940]);
        assert_eq!(in_the_middle(screen(0, 0, 3840, 2080), 2., (16, 39)), [632, 221, 3208, 1860]);
        // Beside a taskbar on the left, and with no more room than that.
        assert_eq!(in_the_middle(screen(60, 0, 1110, 700), 1., (0, 0)), [60, 0, 1110, 700]);
    }

    #[test]
    fn windows_is_asked_to_have_a_window_painted() {
        let none = std::ptr::null_mut();
        let class = windows_sys::w!("STATIC");
        let (outside, extra) = (-32000, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
        // SAFETY: a class of Windows itself, and pointers that may be null.
        let window = unsafe {
            let style = WS_POPUP | WS_VISIBLE;
            CreateWindowExW(extra, class, class, style, outside, outside, 9, 9, none, none, none, none.cast())
        };
        assert!(!window.is_null());
        let native = Native(window as isize);
        // SAFETY: the window is there, and the rectangle may be null.
        let is_waiting = || unsafe { GetUpdateRect(window, std::ptr::null_mut(), 0) } != 0;
        // SAFETY: as above.
        unsafe { ValidateRect(window, std::ptr::null()) };
        assert!(!is_waiting());
        assert!(native.needs_paint());
        assert!(is_waiting());
        // SAFETY: it belongs to this thread.
        unsafe { DestroyWindow(window) };
    }
}
