//! OLE 拖放目标。Explorer 拖入多个文件时，落点含义由主窗口当前选择决定。
//!
//! 这里手写最小 COM 虚表，避免把 `IDataObject` 的全部接口搬进源码。

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Ole::{RegisterDragDrop, RevokeDragDrop};
use windows_sys::Win32::UI::Shell::DragQueryFileW;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{WM_APP_DRAG_ENTER, WM_APP_DRAG_LEAVE, WM_APP_DROP_FILES};

const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const DROPEFFECT_NONE: u32 = 0;
const DROPEFFECT_COPY: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropMode {
    None,
    Send { peer: String, name: String },
    Share,
    Blocked { text: String },
}

impl DropMode {
    pub fn allows_drop(&self) -> bool {
        matches!(self, DropMode::Send { .. } | DropMode::Share)
    }

    pub fn effect(&self) -> u32 {
        if self.allows_drop() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    pub fn overlay_text(&self) -> String {
        match self {
            DropMode::Send { name, .. } => format!("松手立即发送给 {name}"),
            DropMode::Share => "松手共享到组 · 成员自行下载".into(),
            DropMode::Blocked { text } => text.clone(),
            DropMode::None => String::new(),
        }
    }
}

/// 主窗口与 OLE 回调共享的拖放状态。
pub struct DropBridge {
    hwnd: HWND,
    mode: Mutex<DropMode>,
    paths: Mutex<Vec<PathBuf>>,
    pending: Mutex<Vec<PathBuf>>,
}

impl DropBridge {
    pub fn new(hwnd: HWND) -> Arc<Self> {
        Arc::new(Self {
            hwnd,
            mode: Mutex::new(DropMode::None),
            paths: Mutex::new(Vec::new()),
            pending: Mutex::new(Vec::new()),
        })
    }

    pub fn set_mode(&self, mode: DropMode) {
        *lock(&self.mode) = mode;
    }

    pub fn mode(&self) -> DropMode {
        lock(&self.mode).clone()
    }

    pub fn path_count(&self) -> usize {
        lock(&self.paths).len()
    }

    pub fn take_pending(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *lock(&self.pending))
    }

    fn clear(&self) {
        lock(&self.paths).clear();
    }

    fn post(&self, message: u32) {
        unsafe {
            PostMessageW(self.hwnd, message, 0, 0);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IDROP_TARGET: Guid = Guid {
    data1: 0x0000_0122,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

fn guid_eq(a: *const Guid, b: &Guid) -> bool {
    if a.is_null() {
        return false;
    }
    unsafe {
        let a = &*a;
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }
}

#[repr(C)]
struct PointL {
    x: i32,
    y: i32,
}

#[repr(C)]
struct FormatEtc {
    cf_format: u16,
    ptd: *mut c_void,
    dw_aspect: u32,
    lindex: i32,
    tymed: u32,
}

#[repr(C)]
union MediumUnion {
    global: *mut c_void,
    other: *mut c_void,
}

#[repr(C)]
struct StgMedium {
    tymed: u32,
    u: MediumUnion,
    release: *mut c_void,
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn ReleaseStgMedium(medium: *mut StgMedium);
}

type IUnknownQIFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
type IUnknownAddRefFn = unsafe extern "system" fn(*mut c_void) -> u32;
type IUnknownReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
type DropFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *const PointL, *mut u32) -> i32;
type DragLeaveFn = unsafe extern "system" fn(*mut c_void) -> i32;

#[repr(C)]
struct IDataObjectVtbl {
    query_interface: IUnknownQIFn,
    add_ref: IUnknownAddRefFn,
    release: IUnknownReleaseFn,
    get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32,
    rest: [usize; 7],
}

#[repr(C)]
struct IDropTargetVtbl {
    query_interface: IUnknownQIFn,
    add_ref: IUnknownAddRefFn,
    release: IUnknownReleaseFn,
    drag_enter: DropFn,
    drag_over: DropFn,
    drag_leave: DragLeaveFn,
    drop: DropFn,
}

#[repr(C)]
struct DropTarget {
    vtbl: *const IDropTargetVtbl,
    refs: AtomicU32,
    bridge: Arc<DropBridge>,
}

static DROP_TARGET_VTBL: IDropTargetVtbl = IDropTargetVtbl {
    query_interface: drop_query_interface,
    add_ref: drop_add_ref,
    release: drop_release,
    drag_enter: drop_drag_enter,
    drag_over: drop_drag_over,
    drag_leave: drop_drag_leave,
    drop: drop_drop,
};

/// 注册 OLE 拖放。成功后必须用 [`unregister`] 撤销。
pub fn register(hwnd: HWND, bridge: Arc<DropBridge>) -> Option<*mut c_void> {
    let target = Box::new(DropTarget {
        vtbl: &DROP_TARGET_VTBL,
        refs: AtomicU32::new(1),
        bridge,
    });
    let raw = Box::into_raw(target);
    let hr = unsafe { RegisterDragDrop(hwnd, raw as *mut c_void) };
    if hr < 0 {
        unsafe {
            drop(Box::from_raw(raw));
        }
        None
    } else {
        Some(raw as *mut c_void)
    }
}

pub fn unregister(hwnd: HWND, target: *mut c_void) {
    if target.is_null() {
        return;
    }
    unsafe {
        RevokeDragDrop(hwnd);
        drop_release(target);
    }
}

unsafe extern "system" fn drop_query_interface(
    this: *mut c_void,
    riid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    if guid_eq(riid, &IID_IUNKNOWN) || guid_eq(riid, &IID_IDROP_TARGET) {
        drop_add_ref(this);
        *out = this;
        S_OK
    } else {
        *out = null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn drop_add_ref(this: *mut c_void) -> u32 {
    let target = &*(this as *const DropTarget);
    target.refs.fetch_add(1, Ordering::SeqCst) + 1
}

unsafe extern "system" fn drop_release(this: *mut c_void) -> u32 {
    let target = &*(this as *const DropTarget);
    let remaining = target.refs.fetch_sub(1, Ordering::SeqCst) - 1;
    if remaining == 0 {
        drop(Box::from_raw(this as *mut DropTarget));
    }
    remaining
}

unsafe extern "system" fn drop_drag_enter(
    this: *mut c_void,
    data: *mut c_void,
    _keys: u32,
    _point: *const PointL,
    effect: *mut u32,
) -> i32 {
    let target = &*(this as *const DropTarget);
    target.bridge.clear();
    {
        let mut pending = lock(&target.bridge.pending);
        pending.clear();
    }
    let paths = extract_paths(data);
    *lock(&target.bridge.paths) = paths;
    target.bridge.post(WM_APP_DRAG_ENTER);
    if !effect.is_null() {
        *effect = target.bridge.mode().effect();
    }
    S_OK
}

unsafe extern "system" fn drop_drag_over(
    this: *mut c_void,
    _data: *mut c_void,
    _keys: u32,
    _point: *const PointL,
    effect: *mut u32,
) -> i32 {
    let target = &*(this as *const DropTarget);
    if !effect.is_null() {
        *effect = target.bridge.mode().effect();
    }
    S_OK
}

unsafe extern "system" fn drop_drag_leave(this: *mut c_void) -> i32 {
    let target = &*(this as *const DropTarget);
    target.bridge.clear();
    target.bridge.post(WM_APP_DRAG_LEAVE);
    S_OK
}

unsafe extern "system" fn drop_drop(
    this: *mut c_void,
    _data: *mut c_void,
    _keys: u32,
    _point: *const PointL,
    effect: *mut u32,
) -> i32 {
    let target = &*(this as *const DropTarget);
    let mode = target.bridge.mode();
    let paths = std::mem::take(&mut *lock(&target.bridge.paths));
    if mode.allows_drop() && !paths.is_empty() {
        *lock(&target.bridge.pending) = paths;
        target.bridge.post(WM_APP_DROP_FILES);
        if !effect.is_null() {
            *effect = DROPEFFECT_COPY;
        }
    } else {
        if !effect.is_null() {
            *effect = DROPEFFECT_NONE;
        }
    }
    S_OK
}

/// 从 `IDataObject` 读取 `CF_HDROP` 文件列表。只读取路径，不读取文件内容。
unsafe fn extract_paths(data: *mut c_void) -> Vec<PathBuf> {
    if data.is_null() {
        return Vec::new();
    }
    let vtbl = *(data as *mut *const IDataObjectVtbl);
    if vtbl.is_null() {
        return Vec::new();
    }
    let format = FormatEtc {
        cf_format: 15, // CF_HDROP
        ptd: null_mut(),
        dw_aspect: 1, // DVASPECT_CONTENT
        lindex: -1,
        tymed: 1, // TYMED_HGLOBAL
    };
    let mut medium: StgMedium = std::mem::zeroed();
    let hr = ((*vtbl).get_data)(data, &format, &mut medium);
    if hr < 0 {
        return Vec::new();
    }
    let hdrop = medium.u.global;
    if hdrop.is_null() {
        ReleaseStgMedium(&mut medium);
        return Vec::new();
    }
    let count = DragQueryFileW(hdrop, u32::MAX, null_mut(), 0);
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let len = DragQueryFileW(hdrop, index, null_mut(), 0);
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let written = DragQueryFileW(hdrop, index, buf.as_mut_ptr(), buf.len() as u32);
        if written > 0 {
            paths.push(PathBuf::from(String::from_utf16_lossy(
                &buf[..written as usize],
            )));
        }
    }
    ReleaseStgMedium(&mut medium);
    paths
}

#[allow(dead_code)]
fn _keep_null_import() -> *const u16 {
    null()
}
