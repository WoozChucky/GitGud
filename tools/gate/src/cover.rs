//! Windows of this tool: one that covers the screen, and one that behaves badly
//! on purpose, to see whether the tool notices.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::screen::{ms, now};

/// Window handles belong to a thread but can be used from any.
#[derive(Clone, Copy)]
pub struct Cover(isize);

impl Cover {
    /// Makes a dark window as large as the screen, not shown yet. It lives as
    /// long as this tool.
    pub fn new() -> Self {
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            let window = make(w!("gate-cover"), WS_POPUP, (0, 0), unsafe {
                (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
            });
            let _ = tell.send(window.0 as isize);
            pump();
        });
        Self(told.recv().expect("the window for the background is made"))
    }

    pub fn window(self) -> HWND {
        HWND(self.0 as _)
    }

    pub fn show(self, shown: bool) {
        unsafe {
            let _ = ShowWindow(self.window(), if shown { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

fn pump() {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn make(name: windows::core::PCWSTR, style: WINDOW_STYLE, at: (i32, i32), size: (i32, i32)) -> HWND {
    unsafe extern "system" fn answer(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
        if message == WM_DESTROY {
            PostQuitMessage(0);
        }
        DefWindowProcW(window, message, first, second)
    }
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(answer),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: name,
            hbrBackground: CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x0020_1a18)),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            name,
            name,
            style,
            at.0,
            at.1,
            size.0,
            size.1,
            None,
            None,
            Some(class.hInstance),
            None,
        )
        .expect("a window can be made")
    }
}

/// How often the picture stays the same although it should have moved, and for
/// how many refreshes each time.
const REPEATS: [(u32, u32); 6] = [(60, 1), (120, 1), (180, 2), (240, 3), (300, 6), (420, 1)];
const PICTURES: u32 = 480;

/// The window that is known: it moves its picture at every refresh but at
/// `REPEATS`, then answers each key after a known time, and writes down when it
/// did what. `late` is how long it waits before it shows anything.
pub fn known(truth: &Path, late: u64, answer_after: u64) -> windows::core::Result<()> {
    let (width, height) = (1600u32, 1000u32);
    std::thread::sleep(Duration::from_millis(late));
    unsafe {
        let window = make(w!("gate-known"), WS_POPUP, (100, 40), (width as i32, height as i32));
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (device.unwrap(), context.unwrap());
        let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
        let wanted = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let chain = factory.CreateSwapChainForHwnd(&device, window, &wanted, None, None)?;
        // Lines of noise, higher than the window, of which it shows a part.
        let tall = 8000u32;
        let mut seed = 7u32;
        let noise: Vec<u32> = (0..width * tall)
            .map(|at| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if (at / width) % 28 < 14 {
                    0xff18_1a20
                } else {
                    seed | 0xff00_0000
                }
            })
            .collect();
        let all = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: tall,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let content = D3D11_SUBRESOURCE_DATA {
            pSysMem: noise.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut paper = None;
        device.CreateTexture2D(&all, Some(&content), Some(&mut paper))?;
        let paper = paper.unwrap();
        let show = |top: u32| -> windows::core::Result<()> {
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            let part = D3D11_BOX { left: 0, top, right: width, bottom: top + height, front: 0, back: 1 };
            context.CopySubresourceRegion(&back, 0, 0, 0, 0, &paper, 0, Some(&part));
            chain.Present(1, DXGI_PRESENT(0)).ok()
        };
        show(0)?;
        let shown_at = now();
        let _ = ShowWindow(window, SW_SHOW);
        let mut message = MSG::default();
        let (mut picture, mut top, mut wait, mut moved, mut answers) =
            (0u32, 0, 0, Vec::new(), Vec::<Value>::new());
        // Moves only after it was asked to with the first key.
        let mut asked = false;
        'all: loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                match message.message {
                    WM_QUIT => break 'all,
                    WM_CLOSE => {
                        let _ = DestroyWindow(window);
                    }
                    WM_KEYDOWN if !asked => (asked, picture) = (true, 0),
                    WM_KEYDOWN if picture >= PICTURES => {
                        let came = now();
                        while ms(came, now()) < answer_after as f64 {
                            std::hint::spin_loop();
                        }
                        top = (top + 28) % (tall - height);
                        show(top)?;
                        answers.push(json!({ "came": came, "after_ms": answer_after }));
                    }
                    _ => {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
            if !asked || picture >= PICTURES {
                std::thread::sleep(Duration::from_millis(1));
                if picture == PICTURES {
                    picture += 1;
                    let text = json!({ "shown_at": shown_at, "moved": moved, "repeats": REPEATS.map(|(_, times)| times) });
                    let _ = std::fs::write(truth, text.to_string());
                }
                continue;
            }
            if wait > 0 {
                wait -= 1;
            } else {
                picture += 1;
                top += 10;
                wait = REPEATS.iter().find(|(at, _)| *at == picture).map_or(0, |(_, times)| *times);
                moved.push(now());
            }
            show(top)?;
        }
    }
    Ok(())
}
