//! The Windows clipboard as UTF-16 text (`CF_UNICODETEXT`).

use std::ptr;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

/// How often opening the clipboard is tried: another process can hold it
/// open for a moment, and `OpenClipboard` fails rather than waits.
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_RETRY: Duration = Duration::from_millis(20);

/// The clipboard, open on this thread until dropped.
struct Open;

impl Open {
    fn acquire() -> Option<Self> {
        for _ in 0..OPEN_ATTEMPTS {
            // SAFETY: a null owner associates the open clipboard with this
            // task; the guard closes it on every path.
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                return Some(Self);
            }
            thread::sleep(OPEN_RETRY);
        }
        tracing::warn!("the clipboard stayed busy");
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this guard exists only while this thread holds the
        // clipboard open.
        unsafe {
            CloseClipboard();
        }
    }
}

/// The clipboard's text, or `None` when it holds no text.
pub(super) fn read() -> Option<String> {
    let _open = Open::acquire()?;
    // SAFETY: the clipboard is open; the handle stays owned by the clipboard.
    let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT)) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: CF_UNICODETEXT data is a movable global memory block.
    let data = unsafe { GlobalLock(handle) }.cast::<u16>();
    if data.is_null() {
        return None;
    }
    let mut len = 0usize;
    // SAFETY: CF_UNICODETEXT is NUL-terminated UTF-16 inside the locked
    // block, so every read up to the terminator is in bounds.
    while unsafe { *data.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units before the terminator were just read.
    let units = unsafe { std::slice::from_raw_parts(data, len) };
    let text = String::from_utf16_lossy(units);
    // SAFETY: balances the GlobalLock above.
    unsafe {
        GlobalUnlock(handle);
    }
    Some(text)
}

/// Replace the clipboard's contents with `text`. Returns whether it did.
pub(super) fn write(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * size_of::<u16>();
    let Some(_open) = Open::acquire() else {
        return false;
    };
    // SAFETY: the clipboard is open on this thread.
    if unsafe { EmptyClipboard() } == 0 {
        return false;
    }
    // SAFETY: allocating a movable block is how clipboard data is handed over.
    let block = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if block.is_null() {
        return false;
    }
    // SAFETY: `block` is a live movable allocation of `bytes` bytes.
    let target = unsafe { GlobalLock(block) }.cast::<u16>();
    if target.is_null() {
        // SAFETY: nobody else owns the block yet.
        unsafe { GlobalFree(block) };
        return false;
    }
    // SAFETY: `target` points to `bytes` writable bytes, exactly `units`.
    unsafe {
        ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
        GlobalUnlock(block);
    }
    // SAFETY: on success the clipboard takes ownership of `block`.
    let placed: HANDLE = unsafe { SetClipboardData(u32::from(CF_UNICODETEXT), block) };
    if placed.is_null() {
        // SAFETY: the clipboard refused the block, so it is still ours.
        unsafe { GlobalFree(block) };
        return false;
    }
    true
}
