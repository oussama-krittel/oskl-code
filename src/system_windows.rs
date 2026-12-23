//! `system` on Windows: the same questions, asked of Windows itself.

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};
use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Whether a process is still running.
pub fn running(pid: u32) -> bool {
    // What `GetExitCodeProcess` says of a process that hasn't ended.
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let process = Handle(process);
        let mut code = 0;
        GetExitCodeProcess(process.0, &mut code) != 0 && code == STILL_ACTIVE
    }
}

/// Text as Windows takes it.
pub fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// What `ShellExecute` says when it can't: 31 is a kind of file no app is set for.
const NO_APP: isize = 31;

/// Opens a file or an address with its default app.
pub fn open(target: &OsStr) -> Result<(), String> {
    let (verb, target) = (wide(OsStr::new("open")), wide(target));
    let said = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } as isize;
    match said {
        33.. => Ok(()),
        NO_APP => Err("no app is set to open this kind of file".into()),
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}

/// Shows files selected in File Explorer, a window for each folder they are in.
pub fn reveal(paths: &[PathBuf]) -> std::io::Result<()> {
    let paths = paths.to_vec();
    // It waits for Explorer: away from the main thread, with COM of its own.
    std::thread::Builder::new().name("reveal".into()).spawn(move || unsafe {
        let started = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let mut folders: Vec<&Path> = paths.iter().filter_map(|p| p.parent()).collect();
        folders.dedup();
        for folder in folders {
            let parent = ILCreateFromPathW(wide(folder.as_os_str()).as_ptr());
            if parent.is_null() {
                continue;
            }
            let items: Vec<_> = paths.iter().filter(|p| p.parent() == Some(folder)).map(|p| ILCreateFromPathW(wide(p.as_os_str()).as_ptr())).filter(|i| !i.is_null()).collect();
            SHOpenFolderAndSelectItems(parent, items.len() as u32, items.as_ptr().cast(), 0);
            for i in items {
                ILFree(i);
            }
            ILFree(parent);
        }
        if started {
            CoUninitialize();
        }
    })?;
    Ok(())
}

/// Closed when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Whether a process has started others that haven't ended.
pub fn has_children(pid: u32) -> bool {
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return false;
        }
        let all = Handle(all);
        let mut one: PROCESSENTRY32W = std::mem::zeroed();
        one.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all.0, &mut one);
        while more != 0 {
            // (The window a console program is shown in is a child too.)
            if one.th32ParentProcessID == pid && one.th32ProcessID != pid && !is_console_host(&one.szExeFile) {
                return true;
            }
            more = Process32NextW(all.0, &mut one);
        }
        false
    }
}

fn is_console_host(name: &[u16]) -> bool {
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    let name = OsString::from_wide(&name[..end]);
    name.eq_ignore_ascii_case("conhost.exe") || name.eq_ignore_ascii_case("openconsole.exe")
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Basic {
    status: usize,
    peb: usize,
    rest: [usize; 4],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(process: HANDLE, class: i32, out: *mut c_void, len: u32, got: *mut u32) -> i32;
}

/// The folder a process is in now, read where Windows keeps it: in the process's own parameters.
/// (64-bit only, as the app is.)
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    // In `PEB`, the parameters; in them, the current folder: its length in bytes, then its text.
    const PARAMETERS: usize = 0x20;
    const FOLDER: usize = 0x38;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if process.is_null() {
            return None;
        }
        let process = Handle(process);
        let read = |at: usize, out: *mut c_void, len: usize| {
            let mut got = 0;
            ReadProcessMemory(process.0, at as *const c_void, out, len, &mut got) != 0 && got == len
        };
        let mut basic: Basic = std::mem::zeroed();
        if NtQueryInformationProcess(process.0, 0, (&raw mut basic).cast(), size_of::<Basic>() as u32, std::ptr::null_mut()) < 0 || basic.peb == 0 {
            return None;
        }
        let mut parameters = 0usize;
        if !read(basic.peb + PARAMETERS, (&raw mut parameters).cast(), size_of::<usize>()) {
            return None;
        }
        // A UNICODE_STRING: length, room, then where the text is.
        let mut text = [0usize; 2];
        if !read(parameters + FOLDER, text.as_mut_ptr().cast(), size_of::<[usize; 2]>()) {
            return None;
        }
        let mut name = vec![0u16; (text[0] & 0xffff) / 2];
        if name.is_empty() || !read(text[1], name.as_mut_ptr().cast(), name.len() * 2) {
            return None;
        }
        // It ends with a separator, which only a drive's own folder needs.
        if name.len() > 3 && name.last() == Some(&(b'\\' as u16)) {
            name.pop();
        }
        Some(PathBuf::from(OsString::from_wide(&name)))
    }
}

/// Ends a process and all it started.
pub fn end_tree(pid: u32) {
    super::command("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output().ok();
}

/// The window as Windows knows it.
fn handle(window: &gpui::Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get() as _),
        _ => None,
    }
}

/// Goes on with a press on the app's own bar as one on a title bar: the window follows the
/// pointer, and snaps where Windows snaps.
pub fn move_window(window: &gpui::Window) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{HTCAPTION, PostMessageW, SC_MOVE, WM_SYSCOMMAND};
    if let Some(w) = handle(window) {
        unsafe {
            ReleaseCapture();
            PostMessageW(w, WM_SYSCOMMAND, (SC_MOVE | HTCAPTION) as usize, 0);
        }
    }
}

/// Fills the screen, or goes back to the size before.
pub fn maximize_or_restore(window: &gpui::Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync};
    if let Some(w) = handle(window) {
        unsafe { ShowWindowAsync(w, if IsZoomed(w) != 0 { SW_RESTORE } else { SW_MAXIMIZE }) };
    }
}

/// The shell terminals start: PowerShell 7 if there's one, else Windows' own. It keeps its folder
/// to itself: said to Windows at each prompt, a terminal's tab can show it (`folder_of`).
pub fn shell() -> (String, Vec<String>) {
    const TELL: &str = "$global:__oskl = $function:prompt; function global:prompt { $said = & $global:__oskl; if ($PWD.Provider.Name -eq 'FileSystem') { [Environment]::CurrentDirectory = $PWD.ProviderPath }; $said }";
    let program = crate::tools::search_path().into_iter().find_map(|d| crate::tools::runs_from(&d, "pwsh")).map_or("powershell.exe".into(), |p| p.to_string_lossy().into_owned());
    (program, ["-NoLogo", "-NoExit", "-Command", TELL].map(String::from).into())
}
