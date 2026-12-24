//! Puts text on the clipboard and knows whether it got there. GPUI does it
//! without saying, and another program can have the clipboard open at any time.

use std::ptr::null_mut;
use std::thread::sleep;
use std::time::Duration;

use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

/// False when another program did not let go of it in time.
pub fn write(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: the memory is as large as what is copied into it. It belongs to
    // Windows once `SetClipboardData` worked, and is freed here when it did not.
    unsafe {
        let mut tries = 0;
        while OpenClipboard(null_mut()) == 0 {
            tries += 1;
            if tries == 10 {
                return false;
            }
            sleep(Duration::from_millis(5));
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * size_of::<u16>());
        let place = GlobalLock(memory).cast::<u16>();
        let mut written = false;
        if !place.is_null() {
            place.copy_from_nonoverlapping(units.as_ptr(), units.len());
            GlobalUnlock(memory);
            written = !SetClipboardData(CF_UNICODETEXT.into(), memory).is_null();
        }
        if !written && !memory.is_null() {
            GlobalFree(memory);
        }
        CloseClipboard();
        written
    }
}
