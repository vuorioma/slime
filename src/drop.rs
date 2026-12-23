//! Files dropped on the window.
//!
//! winit only takes drops that carry a file list, which is what Explorer
//! sends. An editor such as VSCodium sends the file's path as text instead,
//! so this drop target reads either.

use std::{cell::Cell, path::PathBuf};

use windows::{
    core::implement,
    Win32::{
        Foundation::{HGLOBAL, HWND, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium,
                CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
                DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
};
use winit::{
    event_loop::EventLoopProxy,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

/// Sends the path of every file dropped on the window to the event loop.
pub fn accept(window: &Window, proxy: EventLoopProxy<PathBuf>) -> Result<(), String> {
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("not a Win32 window".into());
    };
    let target: IDropTarget = Target {
        proxy,
        usable: Cell::new(false),
    }
    .into();
    unsafe {
        OleInitialize(None).map_err(|e| e.to_string())?;
        RegisterDragDrop(HWND(handle.hwnd.get() as *mut _), &target).map_err(|e| e.to_string())
    }
}

#[implement(IDropTarget)]
struct Target {
    proxy: EventLoopProxy<PathBuf>,
    /// The drag that is over the window carries a file.
    usable: Cell<bool>,
}

impl Target {
    /// Tells the source what a drop here would do. Never a move, which
    /// would let the source delete the file.
    fn answer(&self, effect: *mut DROPEFFECT) {
        if effect.is_null() {
            return;
        }
        unsafe {
            let allowed = (*effect).0;
            *effect = if !self.usable.get() {
                DROPEFFECT_NONE
            } else if allowed & DROPEFFECT_COPY.0 != 0 {
                DROPEFFECT_COPY
            } else if allowed & DROPEFFECT_LINK.0 != 0 {
                DROPEFFECT_LINK
            } else {
                DROPEFFECT_NONE
            };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Option<&IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.usable.set(data.and_then(file).is_some());
        self.answer(effect);
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.answer(effect);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.usable.set(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Option<&IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let dropped = data.and_then(file);
        self.usable.set(dropped.is_some());
        self.answer(effect);
        self.usable.set(false);
        if let Some(path) = dropped {
            // Fails only when the event loop has ended.
            let _ = self.proxy.send_event(path);
        }
        Ok(())
    }
}

/// The file a drag carries: the first of a file list, or else text that is
/// the path or the file: address of a file that exists.
fn file(data: &IDataObject) -> Option<PathBuf> {
    let listed = global(data, CF_HDROP.0, |memory| unsafe {
        let list = HDROP(memory.0);
        let length = DragQueryFileW(list, 0, None) as usize;
        let mut name = vec![0u16; length + 1];
        let length = DragQueryFileW(list, 0, Some(&mut name)) as usize;
        (length > 0).then(|| PathBuf::from(String::from_utf16_lossy(&name[..length])))
    });
    if let Some(Some(path)) = listed {
        return Some(path);
    }
    let text = global(data, CF_UNICODETEXT.0, |memory| unsafe {
        let start = GlobalLock(memory) as *const u16;
        if start.is_null() {
            return String::new();
        }
        let units = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let _ = GlobalUnlock(memory);
        text
    })?;
    path_in(&text).filter(|path| path.is_file())
}

/// Asks the drag for one format as a block of memory and hands it to `read`.
fn global<R>(data: &IDataObject, format: u16, read: impl FnOnce(HGLOBAL) -> R) -> Option<R> {
    let wanted = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let mut medium = data.GetData(&wanted).ok()?;
        let result = read(medium.u.hGlobal);
        ReleaseStgMedium(&mut medium);
        Some(result)
    }
}

/// The path that dragged text names: its first line, as a path or as a
/// file: address.
fn path_in(text: &str) -> Option<PathBuf> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let Some(address) = line.strip_prefix("file:///") else {
        return Some(PathBuf::from(line));
    };
    // Undo the %XX escapes of the address.
    let mut bytes = Vec::with_capacity(address.len());
    let mut rest = address.as_bytes();
    while let [first, tail @ ..] = rest {
        let escaped = (*first == b'%' && tail.len() >= 2)
            .then(|| std::str::from_utf8(&tail[..2]).ok())
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    Some(PathBuf::from(
        String::from_utf8_lossy(&bytes).replace('/', "\\"),
    ))
}

#[cfg(test)]
mod tests {
    use super::path_in;
    use std::path::PathBuf;

    #[test]
    fn dragged_text_names_a_path() {
        let duck = Some(PathBuf::from(r"e:\rust\examples\duck.slime"));
        assert_eq!(path_in("e:\\rust\\examples\\duck.slime\r\n"), duck);
        assert_eq!(path_in("file:///e%3A/rust/examples/duck.slime"), duck);
        assert_eq!(
            path_in("file:///c:/my%20shapes/a.slime\nfile:///c:/b.slime"),
            Some(PathBuf::from(r"c:\my shapes\a.slime"))
        );
        assert_eq!(path_in("  \n"), None);
    }
}
