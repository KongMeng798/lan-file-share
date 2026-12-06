//! 系统文件/目录选择器、剪贴板和 Shell 打开操作。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DialogBoxIndirectParamW, EndDialog, GWLP_USERDATA, GetDlgItem, GetWindowLongPtrW,
    MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW, SW_SHOWNORMAL, SetWindowLongPtrW,
    WM_CLOSE, WM_COMMAND, WM_INITDIALOG, WS_BORDER, WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows_sys::core::GUID;

use super::win32::wide;

/// 清单未启用 `Win32_System_DataExchange`，剪贴板四个函数直接链接 user32。
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn OpenClipboard(hwnd_new_owner: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
}

const CLSID_FILE_OPEN_DIALOG: GUID = GUID {
    data1: 0xDC1C_5A9C,
    data2: 0xE88A,
    data3: 0x4DDE,
    data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
};
const IID_IFILE_OPEN_DIALOG: GUID = GUID {
    data1: 0xD57C_7288,
    data2: 0xD4AD,
    data3: 0x4768,
    data4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
};

const FOS_ALLOWMULTISELECT: u32 = 0x0000_0200;
const FOS_PICKFOLDERS: u32 = 0x0000_0020;
const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
const FOS_FILEMUSTEXIST: u32 = 0x0000_1000;
const FOS_PATHMUSTEXIST: u32 = 0x0000_0800;
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

type ShowFn = unsafe extern "system" fn(*mut c_void, HWND) -> i32;
type GetOptionsFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type SetOptionsFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
type GetResultFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type GetResultsFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type GetCountFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type GetItemAtFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetDisplayNameFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32;
type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;

/// 多选文件。成功但用户取消时返回空列表。
pub fn pick_files(hwnd: HWND) -> Result<Vec<PathBuf>, String> {
    pick_with_dialog(hwnd, true, false)
}

/// 选择接收目录。
pub fn pick_folder(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    Ok(pick_with_dialog(hwnd, false, true)?.into_iter().next())
}

fn pick_with_dialog(hwnd: HWND, multiple: bool, folder: bool) -> Result<Vec<PathBuf>, String> {
    unsafe {
        let mut dialog: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_FILE_OPEN_DIALOG,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_OPEN_DIALOG,
            &mut dialog,
        );
        if hr < 0 || dialog.is_null() {
            if folder {
                return Err("无法打开目录选择器".into());
            }
            return Ok(fallback_open_file(hwnd, multiple));
        }

        let get_options: GetOptionsFn = vfn(dialog, 10);
        let set_options: SetOptionsFn = vfn(dialog, 9);
        let mut options = 0u32;
        let _ = get_options(dialog, &mut options);
        options |= FOS_FORCEFILESYSTEM;
        if multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        if folder {
            options |= FOS_PICKFOLDERS | FOS_PATHMUSTEXIST;
        } else {
            options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
        }
        let _ = set_options(dialog, options);

        let show: ShowFn = vfn(dialog, 3);
        let shown = show(dialog, hwnd);
        if shown < 0 {
            com_release(dialog);
            return Err("文件选择器打开失败".into());
        }
        if shown != 0 {
            com_release(dialog);
            return Ok(Vec::new());
        }

        let mut paths = Vec::new();
        if multiple {
            let get_results: GetResultsFn = vfn(dialog, 27);
            let mut results: *mut c_void = null_mut();
            if get_results(dialog, &mut results) >= 0 && !results.is_null() {
                let count_fn: GetCountFn = vfn(results, 7);
                let item_at: GetItemAtFn = vfn(results, 8);
                let mut count = 0u32;
                if count_fn(results, &mut count) >= 0 {
                    for index in 0..count {
                        let mut item: *mut c_void = null_mut();
                        if item_at(results, index, &mut item) >= 0 && !item.is_null() {
                            if let Some(path) = item_path(item) {
                                paths.push(path);
                            }
                            com_release(item);
                        }
                    }
                }
                com_release(results);
            }
        } else {
            let get_result: GetResultFn = vfn(dialog, 20);
            let mut item: *mut c_void = null_mut();
            if get_result(dialog, &mut item) >= 0 && !item.is_null() {
                if let Some(path) = item_path(item) {
                    paths.push(path);
                }
                com_release(item);
            }
        }
        com_release(dialog);
        Ok(paths)
    }
}

unsafe fn item_path(item: *mut c_void) -> Option<PathBuf> {
    let get_name: GetDisplayNameFn = vfn(item, 5);
    let mut name: *mut u16 = null_mut();
    if get_name(item, SIGDN_FILESYSPATH, &mut name) < 0 || name.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < 32768 && *name.add(len) != 0 {
        len += 1;
    }
    let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
    CoTaskMemFree(name as *const c_void);
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

unsafe fn vfn<F: Copy>(object: *mut c_void, index: usize) -> F {
    let vtbl = *(object as *mut *const *const c_void);
    let slot = *vtbl.add(index);
    std::mem::transmute_copy::<*const c_void, F>(&slot)
}

unsafe fn com_release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let release: ReleaseFn = vfn(object, 2);
    release(object);
}

/// COM 对话框不可用时的保守回退；目录选择没有回退实现。
unsafe fn fallback_open_file(hwnd: HWND, multiple: bool) -> Vec<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let filter: Vec<u16> = "所有文件\0*.*\0\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.Flags = OFN_EXPLORER
        | OFN_FILEMUSTEXIST
        | OFN_NOCHANGEDIR
        | if multiple { OFN_ALLOWMULTISELECT } else { 0 };
    if GetOpenFileNameW(&mut ofn) == 0 {
        return Vec::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    for i in 0..buffer.len() {
        if buffer[i] == 0 {
            if i == start {
                break;
            }
            parts.push(String::from_utf16_lossy(&buffer[start..i]));
            start = i + 1;
        }
    }
    if parts.len() <= 1 {
        return parts.into_iter().map(PathBuf::from).collect();
    }
    let base = PathBuf::from(&parts[0]);
    parts
        .into_iter()
        .skip(1)
        .map(|name| base.join(name))
        .collect()
}

/// 把 UTF-16 文本放进剪贴板。值只从引擎/命令结果直接写入，不经过日志。
pub fn copy_text(hwnd: HWND, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("没有可复制的配对码".into());
    }
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let bytes = utf16.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return Err("剪贴板正被其他程序占用".into());
        }
        let _ = EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if handle.is_null() {
            CloseClipboard();
            return Err("无法分配剪贴板内存".into());
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            CloseClipboard();
            return Err("无法写入剪贴板".into());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr() as *const u8, ptr as *mut u8, bytes);
        let _ = GlobalUnlock(handle);
        if SetClipboardData(CF_UNICODETEXT as u32, handle).is_null() {
            CloseClipboard();
            return Err("无法设置剪贴板内容".into());
        }
        CloseClipboard();
    }
    Ok(())
}

const TEXT_EDIT: u16 = 101;
const TEXT_OK: u16 = 1;
const TEXT_CANCEL: u16 = 2;

/// Native multiline editor/viewer so selection, keyboard navigation and IME use OS controls.
pub fn text_dialog(
    hwnd: HWND,
    title: &str,
    initial: &str,
    read_only: bool,
) -> Result<Option<String>, String> {
    const DS_SETFONT: u32 = 0x40;
    const DS_MODALFRAME: u32 = 0x80;
    const DS_CENTER: u32 = 0x800;
    const ES_MULTILINE: u32 = 4;
    const ES_AUTOVSCROLL: u32 = 0x40;
    const ES_WANTRETURN: u32 = 0x1000;
    const ES_READONLY: u32 = 0x800;
    const BS_DEFPUSHBUTTON: u32 = 1;
    let style = WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_SETFONT | DS_CENTER;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        3,
        0,
        0,
        290,
        150,
        0,
        0,
    ];
    words.extend(wide(title));
    words.push(9);
    words.extend(wide("Segoe UI"));
    let mut control = |style: u32, rect: [u16; 4], id: u16, class: u16, label: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        let style = style | WS_CHILD | WS_VISIBLE | WS_TABSTOP;
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id, 0xffff, class]);
        words.extend(wide(label));
        words.push(0); // No creation data.
    };
    control(
        WS_BORDER
            | WS_VSCROLL
            | ES_MULTILINE
            | ES_AUTOVSCROLL
            | ES_WANTRETURN
            | if read_only { ES_READONLY } else { 0 },
        [9, 9, 272, 108],
        TEXT_EDIT,
        0x81,
        "",
    );
    control(
        BS_DEFPUSHBUTTON,
        [164, 125, 55, 16],
        TEXT_OK,
        0x80,
        if read_only { "复制文本" } else { "发送" },
    );
    control(
        0,
        [226, 125, 55, 16],
        TEXT_CANCEL,
        0x80,
        if read_only { "关闭" } else { "取消" },
    );
    if words.len() % 2 != 0 {
        words.push(0);
    }
    // DLGTEMPLATE and each DLGITEMTEMPLATE start at DWORD-aligned addresses.
    let template: Vec<u32> = words
        .chunks_exact(2)
        .map(|p| p[0] as u32 | ((p[1] as u32) << 16))
        .collect();
    let mut context = TextDialog {
        content: initial.to_owned(),
        read_only,
    };
    let result = unsafe {
        DialogBoxIndirectParamW(
            null_mut(),
            template.as_ptr().cast(),
            hwnd,
            Some(text_dialog_proc),
            &mut context as *mut TextDialog as isize,
        )
    };
    match result {
        -1 => Err("无法打开文本窗口".into()),
        1 => Ok(Some(context.content)),
        _ => Ok(None),
    }
}

struct TextDialog {
    content: String,
    read_only: bool,
}

unsafe extern "system" fn text_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    // DialogBoxIndirectParamW owns the message loop and synchronously borrows
    // the context until the dialog closes.
    unsafe {
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
                let context = &*(lparam as *const TextDialog);
                let display = context
                    .content
                    .replace("\r\n", "\n")
                    .replace(['\r', '\n'], "\r\n");
                super::win32::set_text(GetDlgItem(hwnd, TEXT_EDIT.into()), &display);
                1
            }
            WM_COMMAND if wparam as u16 == TEXT_OK => {
                let context = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TextDialog;
                if !(*context).read_only {
                    let text = super::win32::get_text(GetDlgItem(hwnd, TEXT_EDIT.into()))
                        .replace("\r\n", "\n");
                    if !lan_file_share::is_transfer_text_valid(&text) {
                        let message = wide("请输入有效文本，且不超过 4 KB");
                        MessageBoxW(
                            hwnd,
                            message.as_ptr(),
                            wide("发送文本").as_ptr(),
                            MB_ICONWARNING,
                        );
                        return 1;
                    }
                    (*context).content = text;
                }
                EndDialog(hwnd, 1);
                1
            }
            WM_CLOSE => {
                EndDialog(hwnd, 0);
                1
            }
            WM_COMMAND if wparam as u16 == TEXT_CANCEL => {
                EndDialog(hwnd, 0);
                1
            }
            _ => 0,
        }
    }
}

pub fn open_path(hwnd: HWND, path: &str) -> bool {
    let path = wide(path);
    let operation = wide("open");
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            operation.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

pub fn open_folder(hwnd: HWND, directory: &std::path::Path) -> bool {
    directory.is_dir() && open_path(hwnd, &directory.to_string_lossy())
}

pub fn confirm_exit(hwnd: HWND, active: usize) -> bool {
    let text =
        format!("仍有 {active} 项传输未完成。退出会中断传输，已保存的文件不受影响。\n\n确定退出？");
    let text = wide(&text);
    let title = wide("Lan File Share");
    let result = unsafe {
        MessageBoxW(
            hwnd,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING,
        )
    };
    result == 6 // IDYES
}

pub fn confirm_group_switch(hwnd: HWND) -> bool {
    let text = wide(
        "配对成功后本机将切换到新组，旧组的共享会停止。本机文件和传输记录会保留。\n\n确定加入新组？",
    );
    let title = wide("切换设备组");
    let choice = unsafe {
        MessageBoxW(
            hwnd,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    choice == 6 // IDYES
}

/// 简单的错误提示，用于启动前无法绘制窗口的情况。
pub fn error_box(text: &str) {
    let text = wide(text);
    let title = wide("Lan File Share");
    unsafe {
        MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), 0x0000_0010);
    }
}
