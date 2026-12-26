//! What is really on the screen, and when. Desktop Duplication hands over every
//! picture Windows has composed, with the time it was shown. That is the same
//! for both programs, whatever they draw with, and needs no rights.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};

pub fn now() -> i64 {
    let mut value = 0;
    unsafe { QueryPerformanceCounter(&mut value).unwrap() };
    value
}

/// Milliseconds between two values of `now`.
pub fn ms(from: i64, to: i64) -> f64 {
    let mut each = 0;
    unsafe { QueryPerformanceFrequency(&mut each).unwrap() };
    (to - from) as f64 * 1e3 / each as f64
}

/// The time between two refreshes of the screen, as Windows measures it. While a
/// lot goes on it measures wrong, and a budget must not grow with that: then it is
/// what the screen is set to.
pub fn refresh_ms() -> f64 {
    let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    let known = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool()
        && mode.dmDisplayFrequency > 1;
    let set = 1e3 / f64::from(mode.dmDisplayFrequency.max(1));
    let measured = refresh_measured();
    if known && (measured / set - 1.).abs() > 0.01 {
        set
    } else {
        measured
    }
}

fn refresh_measured() -> f64 {
    let mut info =
        DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    unsafe { DwmGetCompositionTimingInfo(Default::default(), &mut info).unwrap() };
    ms(0, info.qpcRefreshPeriod as i64)
}

/// One picture that Windows has shown.
pub struct Shown {
    pub at: i64,
    /// When this tool got it.
    pub got: i64,
    /// Pictures that Windows has put into this one because the tool was late.
    pub merged: u32,
    /// Whether the watched part looks different from the picture before.
    pub changed: bool,
    /// A number for each line of pixels, and 0 for lines of a single colour.
    pub lines: Vec<u64>,
}

pub struct Watch {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<Vec<Shown>, String>>,
}

impl Watch {
    /// Watches a part of the main screen until `end`. Returns when it is running.
    pub fn start(area: RECT) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, is_ready) = mpsc::channel();
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL).ok() };
            let result = watch(area, &stopped, &ready);
            if let Err(problem) = &result {
                let _ = ready.send(Err(format!("{problem:?}")));
            }
            result.map_err(|e| format!("the screen cannot be watched: {e}"))
        });
        is_ready.recv().map_err(|_| "the watching thread died".to_string())??;
        Ok(Self { stop, thread })
    }

    pub fn end(self) -> Result<Vec<Shown>, String> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().map_err(|_| "the watching thread died".to_string())?
    }
}

fn watch(
    area: RECT,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<(), String>>,
) -> windows::core::Result<Vec<Shown>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        // The screen at 0,0 is the main one.
        let (mut adapter_index, mut found) = (0, None);
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            adapter_index += 1;
            let mut output_index = 0;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                output_index += 1;
                let place = output.GetDesc()?.DesktopCoordinates;
                if place.left == 0 && place.top == 0 {
                    found.get_or_insert((adapter.clone(), output.cast::<IDXGIOutput1>()?));
                }
            }
        }
        let (adapter, output) = found.ok_or_else(|| windows::core::Error::from(DXGI_ERROR_NOT_FOUND))?;
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (device.unwrap(), context.unwrap());
        let (width, height) = ((area.right - area.left) as u32, (area.bottom - area.top) as u32);
        let wanted = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        // The pictures are read later than they are taken, so that Windows never
        // waits for this tool and the next one is not missed.
        let mut free = Vec::new();
        for _ in 0..8 {
            let mut copy = None;
            device.CreateTexture2D(&wanted, None, Some(&mut copy))?;
            free.extend(copy);
        }
        let part = D3D11_BOX {
            left: area.left as u32,
            top: area.top as u32,
            right: area.right as u32,
            bottom: area.bottom as u32,
            front: 0,
            back: 1,
        };
        let mut screen = output.DuplicateOutput(&device)?;
        let _ = ready.send(Ok(()));

        let mut all: Vec<Shown> = Vec::with_capacity(4096);
        let mut taken: VecDeque<(ID3D11Texture2D, i64, u32, i64)> = VecDeque::new();
        loop {
            let stopping = stop.load(Ordering::Relaxed);
            if stopping && taken.is_empty() {
                return Ok(all);
            }
            let (mut info, mut resource) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            let wait = if taken.is_empty() { 50 } else { 1 };
            match screen.AcquireNextFrame(wait, &mut info, &mut resource) {
                // Without a time only the pointer has moved.
                Ok(()) if info.LastPresentTime != 0 && !stopping => {
                    let got = now();
                    let texture: ID3D11Texture2D = resource.unwrap().cast()?;
                    if free.is_empty() {
                        let first = taken.pop_front().unwrap();
                        all.push(read(&context, &first, width, height, true, all.last())?.unwrap());
                        free.push(first.0);
                    }
                    let copy = free.pop().unwrap();
                    context.CopySubresourceRegion(&copy, 0, 0, 0, 0, &texture, 0, Some(&part));
                    context.Flush();
                    screen.ReleaseFrame()?;
                    taken.push_back((
                        copy,
                        info.LastPresentTime,
                        info.AccumulatedFrames.saturating_sub(1),
                        got,
                    ));
                }
                Ok(()) => screen.ReleaseFrame()?,
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    drop(screen);
                    screen = output.DuplicateOutput(&device)?;
                }
                Err(e) => return Err(e),
            }
            while let Some(first) = taken.front() {
                let Some(shown) = read(&context, first, width, height, stopping, all.last())? else { break };
                all.push(shown);
                free.extend(taken.pop_front().map(|taken| taken.0));
            }
        }
    }
}

/// Makes numbers of a picture that was taken. `None` when it is not there yet
/// and nobody wants to wait.
unsafe fn read(
    context: &ID3D11DeviceContext,
    (copy, at, merged, got): &(ID3D11Texture2D, i64, u32, i64),
    width: u32,
    height: u32,
    wait: bool,
    before: Option<&Shown>,
) -> windows::core::Result<Option<Shown>> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let how = if wait { 0 } else { D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32 };
    match context.Map(copy, 0, D3D11_MAP_READ, how, Some(&mut mapped)) {
        Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
        other => other?,
    }
    let lines: Vec<u64> = (0..height as usize)
        .map(|y| {
            let line = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize).cast::<u32>();
            number(std::slice::from_raw_parts(line, width as usize))
        })
        .collect();
    context.Unmap(copy, 0);
    let changed = before.is_none_or(|before| before.lines != lines);
    Ok(Some(Shown { at: *at, got: *got, merged: *merged, changed, lines }))
}

fn number(line: &[u32]) -> u64 {
    let first = line[0];
    if line.iter().all(|pixel| *pixel == first) {
        return 0;
    }
    line.iter().fold(0xcbf2_9ce4_8422_2325, |sum: u64, pixel| {
        (sum ^ u64::from(*pixel)).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(5)
    }) | 1
}

/// How far everything has moved up from one picture to the next, in pixels.
/// `None` when nothing fits, such as after a jump.
pub fn moved(before: &[u64], after: &[u64], most: i32) -> Option<i32> {
    let height = before.len() as i32;
    let score = |by: i32| {
        let (mut same, mut all) = (0, 0);
        for y in 0.max(-by)..height.min(height - by) {
            let (old, new) = (before[(y + by) as usize], after[y as usize]);
            if old != 0 || new != 0 {
                all += 1;
                same += i32::from(old == new);
            }
        }
        (same, all)
    };
    let mut best = (0, 0);
    for by in -most..=most {
        let (same, all) = score(by);
        if all > 40 && same * 10 >= all * 7 && same > best.1 {
            best = (by, same);
        }
    }
    (best.1 > 0).then_some(best.0)
}

/// The highest part of the picture with nothing in it, in lines of pixels.
pub fn hole(lines: &[u64]) -> usize {
    let (mut most, mut run) = (0, 0);
    for line in lines {
        run = if *line == 0 { run + 1 } else { 0 };
        most = most.max(run);
    }
    most
}
