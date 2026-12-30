//! The dialogs of Windows, with large text and named buttons.

use settings::APP_NAME;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::{BOOL, HRESULT, HSTRING, PCWSTR, s, w};

/// The icon that `resource` puts into every program.
const ICON: PCWSTR = PCWSTR(1 as _);
const FIRST: i32 = 100;

type Show =
    unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> HRESULT;

pub struct Dialog<'a> {
    pub title: &'a str,
    pub text: &'a str,
    /// What the button on the left does. The other one always cancels.
    pub button: Option<&'a str>,
    pub check: Option<&'a str>,
}

/// `Some` when the button was pressed, with whether the box was checked.
pub fn show(dialog: &Dialog) -> Option<bool> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Asked for by name, because older parts of Windows do not have it, and tests get those.
        let library = LoadLibraryW(w!("comctl32.dll")).ok()?;
        let found = GetProcAddress(library, s!("TaskDialogIndirect"))?;
        let task: Show = std::mem::transmute(found);
        let own = GetModuleHandleW(None).unwrap_or_default();
        let text = |text: Option<&str>| HSTRING::from(text.unwrap_or_default());
        let (name, title, body) = (
            text(Some(APP_NAME)),
            text(Some(dialog.title)),
            text(Some(dialog.text)),
        );
        let (label, check) = (text(dialog.button), text(dialog.check));
        let buttons = [TASKDIALOG_BUTTON {
            nButtonID: FIRST,
            pszButtonText: PCWSTR(label.as_ptr()),
        }];
        let close = if dialog.button.is_some() {
            TDCBF_CANCEL_BUTTON
        } else {
            TDCBF_CLOSE_BUTTON
        };
        let config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hInstance: own.into(),
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
            dwCommonButtons: close,
            pszWindowTitle: PCWSTR(name.as_ptr()),
            Anonymous1: TASKDIALOGCONFIG_0 { pszMainIcon: ICON },
            pszMainInstruction: PCWSTR(title.as_ptr()),
            pszContent: PCWSTR(body.as_ptr()),
            cButtons: u32::from(dialog.button.is_some()),
            pButtons: buttons.as_ptr(),
            nDefaultButton: FIRST,
            pszVerificationText: if dialog.check.is_some() {
                PCWSTR(check.as_ptr())
            } else {
                PCWSTR::null()
            },
            ..Default::default()
        };
        let (mut pressed, mut checked) = (0, BOOL(0));
        task(&config, &mut pressed, std::ptr::null_mut(), &mut checked)
            .ok()
            .ok()?;
        (pressed == FIRST).then_some(checked.as_bool())
    }
}
