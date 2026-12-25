//! Windows-only helpers: running apps, Windows volume, Dolby Access automation,
//! autostart, single instance and the one-time permission fix.

use crate::core::{device_match, looks_like_game, Config, Snapshot};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HWND, LPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern, TreeScope_Children,
    TreeScope_Descendants, UIA_InvokePatternId, UIA_ListItemControlTypeId, UIA_LegacyIAccessiblePatternId, UIA_SelectionItemPatternId,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
    SW_SHOWNORMAL,
};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::RegKey;

pub fn com_init_sta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn com_init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Keeps a named mutex for the life of the process. False if another copy is running.
pub fn single_instance(name: &str) -> bool {
    unsafe {
        let h = CreateMutexW(None, BOOL::from(true), &HSTRING::from(name));
        match h {
            Ok(h) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(h);
                    false
                } else {
                    // intentionally leaked: released when the process exits
                    true
                }
            }
            Err(_) => true,
        }
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// After an update: ends the other copies of this app (old windows still running the replaced
/// exe; the old tray has already exited). Returns how many were stopped.
pub fn kill_other_copies() -> usize {
    let me = std::process::id();
    let my_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .unwrap_or_else(|| "edition-xs.exe".into());
    let mut n = 0;
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return 0 };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(h, &mut e).is_ok() {
            loop {
                let name = wide_to_string(&e.szExeFile).to_lowercase();
                if e.th32ProcessID != me && name == my_name {
                    if let Ok(p) = OpenProcess(PROCESS_TERMINATE, BOOL::from(false), e.th32ProcessID) {
                        if TerminateProcess(p, 0).is_ok() {
                            n += 1;
                        }
                        let _ = CloseHandle(p);
                    }
                }
                if Process32NextW(h, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(h);
    }
    n
}

/// (process id, exe name) of everything running, including elevated games.
fn processes() -> Vec<(u32, String)> {
    let mut v = vec![];
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(h, &mut e).is_ok() {
            loop {
                v.push((e.th32ProcessID, wide_to_string(&e.szExeFile)));
                if Process32NextW(h, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(h);
    }
    v
}

unsafe fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(h, &mut buf);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    pid
}

/// The window in front, to notice a change at once.
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

unsafe fn fills_monitor(h: HWND) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut r = RECT::default();
    GetWindowRect(h, &mut r).is_ok()
        && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
        && r.left <= m.rcMonitor.left
        && r.top <= m.rcMonitor.top
        && r.right >= m.rcMonitor.right
        && r.bottom >= m.rcMonitor.bottom
}

struct Proc {
    exe: String,
    path: String,
    filled: bool,
    /// Its name, once it was recognised as a game.
    game: Option<String>,
}

/// Follows what is running, and works out which programs are games.
pub struct Watcher {
    known: Vec<String>,
    known_at: Option<std::time::Instant>,
    procs: HashMap<u32, Proc>,
    pub front_pid: u32,
    pub front_exe: String,
    pub front_title: String,
}

/// Games that Windows has noted for Game Mode and the Game Bar.
fn windows_game_list() -> Vec<String> {
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"System\GameConfigStore\Children", KEY_READ) else {
        return vec![];
    };
    k.enum_keys()
        .flatten()
        .filter_map(|n| k.open_subkey_with_flags(n, KEY_READ).ok()?.get_value::<String, _>("MatchedExeFullPath").ok())
        .collect()
}

impl Watcher {
    pub fn new() -> Watcher {
        Watcher {
            known: vec![],
            known_at: None,
            procs: HashMap::new(),
            front_pid: 0,
            front_exe: String::new(),
            front_title: String::new(),
        }
    }

    /// Everything running and what is in front. None if Windows would not say (then nothing changes).
    pub fn look(&mut self) -> Option<Snapshot> {
        let list = processes();
        if list.len() < 5 {
            return None;
        }
        if self.known_at.is_none_or(|t| t.elapsed().as_secs() > 300) {
            self.known = windows_game_list();
            self.known_at = Some(std::time::Instant::now());
        }
        let (h, pid, title) = unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                (h, 0, String::new())
            } else {
                (h, window_pid(h), window_title(h))
            }
        };
        let alive: HashSet<u32> = list.iter().map(|p| p.0).collect();
        self.procs.retain(|p, _| alive.contains(p));
        for (id, exe) in &list {
            // Windows reuses process numbers, so the name must still fit.
            if self.procs.get(id).is_some_and(|p| p.exe == *exe) {
                continue;
            }
            let path = exe_path(*id).unwrap_or_else(|| exe.clone());
            let mut p = Proc { exe: exe.clone(), path, filled: false, game: None };
            p.check(&self.known);
            self.procs.insert(*id, p);
        }
        self.front_pid = pid;
        self.front_exe = String::new();
        if let Some(p) = self.procs.get_mut(&pid).filter(|_| pid != 0) {
            self.front_exe = p.exe.clone();
            if !p.filled && unsafe { fills_monitor(h) } {
                p.filled = true;
                p.check(&self.known);
            }
        }
        self.front_title = title;
        Some(Snapshot {
            fg_exe: self.front_exe.to_lowercase(),
            fg_title: self.front_title.to_lowercase(),
            games: self.procs.values().filter_map(|p| Some((p.exe.to_lowercase(), p.game.clone()?))).collect(),
            processes: list.into_iter().map(|p| p.1.to_lowercase()).collect(),
            playing: None,
        })
    }
}

impl Proc {
    fn check(&mut self, known: &[String]) {
        if self.game.is_none() && looks_like_game(&self.path, known, self.filled) {
            self.game = Some(friendly(&self.path, &self.exe));
        }
    }
}

/// A name for people: the description in the exe unless it is the engine's, else the file name.
fn friendly(path: &str, exe: &str) -> String {
    description(path)
        .filter(|d| !["unreal", "bootstrap", "unity"].iter().any(|w| d.to_lowercase().contains(w)))
        .unwrap_or_else(|| exe.trim_end_matches(".exe").trim_end_matches("-Win64-Shipping").to_string())
}

pub fn app_name(pid: u32, exe: &str) -> String {
    friendly(&exe_path(pid).unwrap_or_default(), exe)
}

/// An app the user can pick from the list.
#[derive(Clone, Debug, PartialEq)]
pub struct AppInfo {
    pub exe: String,
    pub name: String,
}

/// Apps that have a window right now.
pub fn open_apps() -> Vec<AppInfo> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(u32, String)>);
        if IsWindowVisible(h).as_bool() {
            let t = window_title(h);
            if !t.is_empty() {
                v.push((window_pid(h), t));
            }
        }
        BOOL::from(true)
    }
    let mut wins: Vec<(u32, String)> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize));
    }
    const SKIP: [&str; 9] = [
        "explorer.exe",
        "edition-xs.exe",
        "applicationframehost.exe",
        "textinputhost.exe",
        "systemsettings.exe",
        "searchhost.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "lockapp.exe",
    ];
    let procs = processes();
    let mut out: Vec<AppInfo> = vec![];
    for (pid, title) in wins {
        let Some((_, exe)) = procs.iter().find(|p| p.0 == pid) else { continue };
        let low = exe.to_lowercase();
        if SKIP.contains(&low.as_str()) || out.iter().any(|a| a.exe.eq_ignore_ascii_case(exe)) {
            continue;
        }
        let name = exe_path(pid).and_then(|p| description(&p)).unwrap_or(title);
        out.push(AppInfo { exe: exe.clone(), name });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL::from(false), pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// The friendly name stored in an exe ("Google Chrome").
pub fn description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    unsafe {
        let p = HSTRING::from(path);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return None;
        }
        let mut data = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, 0, n, data.as_mut_ptr() as *mut _).ok()?;
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool()
            || len < 4
        {
            return None;
        }
        let lang = std::ptr::read_unaligned(ptr as *const [u16; 2]);
        let key = HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]));
        if !VerQueryValueW(data.as_ptr() as *const _, &key, &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let d = wide_to_string(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let d = d.trim().to_string();
        (!d.is_empty() && d.chars().count() < 60).then_some(d)
    }
}

/// Windows' "open file" box. Shortcuts (.lnk) come back as the file they point to.
fn browse(filter: &str, title: &str) -> Option<PathBuf> {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let filter: Vec<u16> = filter.replace('|', "\0").encode_utf16().chain([0, 0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 2048];
    let mut o = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    unsafe {
        o.hwndOwner = GetForegroundWindow();
        GetOpenFileNameW(&mut o).as_bool().then(|| PathBuf::from(wide_to_string(&buf)))
    }
}

pub fn browse_app() -> Option<AppInfo> {
    let p = browse("Apps and shortcuts|*.exe;*.lnk", "Pick the app or its shortcut")?;
    let exe = p.file_name()?.to_string_lossy().into_owned();
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    Some(AppInfo { name: description(&p.to_string_lossy()).unwrap_or(stem), exe })
}

pub fn browse_eq() -> Option<PathBuf> {
    browse("EQ files|*.txt;*.csv;*.cfg|All files|*.*", "Pick an EQ file")
}

// ------------------------------------------------------------------ what is playing

pub type Playing = Arc<Mutex<Option<(std::time::Instant, String)>>>;

/// Asks Windows every two seconds which song or video is playing (the same thing the volume
/// flyout shows), on its own thread because the answer can be slow.
pub fn watch_playing() -> Playing {
    let out: Playing = Arc::new(Mutex::new(None));
    let to = out.clone();
    std::thread::spawn(move || {
        com_init_mta();
        loop {
            let now = now_playing().ok().flatten();
            if let Ok(mut g) = to.lock() {
                *g = now.map(|t| (std::time::Instant::now(), t));
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
    out
}

fn now_playing() -> windows::core::Result<Option<String>> {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as State,
    };
    let m = Manager::RequestAsync()?.get()?;
    // The one Windows shows in its volume flyout first, then any other that is playing.
    let mut all = vec![];
    all.extend(m.GetCurrentSession().ok());
    let list = m.GetSessions()?;
    for i in 0..list.Size()? {
        all.extend(list.GetAt(i).ok());
    }
    for s in all {
        if s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).ok() != Some(State::Playing) {
            continue;
        }
        let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.get()) else { continue };
        let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
        let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
        let t = [title.trim(), artist.trim()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" – ");
        if !t.is_empty() {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

// ------------------------------------------------------------------ outputs

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// As Windows shows it: "Edition XS (DX1 II)".
    pub name: String,
    /// "{b2f0e8a9-...}", also used by Equalizer APO.
    pub id: String,
    pub default: bool,
}

impl Output {
    /// How Equalizer APO writes it in config.txt.
    pub fn apo_line(&self) -> String {
        let n = self.name.replace(['(', ')'], " ");
        format!("{} {}", n.split_whitespace().collect::<Vec<_>>().join(" "), self.id)
    }
}

unsafe fn enumerator() -> Option<IMMDeviceEnumerator> {
    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()
}

unsafe fn device_info(d: &IMMDevice) -> Output {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
    let name = d
        .OpenPropertyStore(STGM_READ)
        .and_then(|ps| ps.GetValue(&PKEY_Device_FriendlyName))
        .map(|v| v.to_string())
        .unwrap_or_default();
    let id = d
        .GetId()
        .map(|p| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            s.rsplit_once('.').map(|x| x.1.to_string()).unwrap_or(s)
        })
        .unwrap_or_default();
    Output { name, id, default: false }
}

unsafe fn devices() -> Vec<(IMMDevice, Output)> {
    let mut v = vec![];
    let Some(en) = enumerator() else { return v };
    let def = en.GetDefaultAudioEndpoint(eRender, eConsole).ok().map(|d| device_info(&d).id).unwrap_or_default();
    if let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
        for i in 0..col.GetCount().unwrap_or(0) {
            if let Ok(d) = col.Item(i) {
                let mut o = device_info(&d);
                o.default = !o.id.is_empty() && o.id == def;
                v.push((d, o));
            }
        }
    }
    v
}

/// Every output that is plugged in and switched on.
pub fn outputs() -> Vec<Output> {
    unsafe { devices().into_iter().map(|d| d.1).collect() }
}

/// Windows volume in dB (0 = 100 %) and mute of the output that matches `device`.
pub fn volume_db(device: &str) -> Option<(f32, bool)> {
    unsafe {
        let (d, _) = devices().into_iter().find(|d| device_match(&d.1.name, device))?;
        let vol: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None).ok()?;
        let db = vol.GetMasterVolumeLevel().ok()?;
        Some((db, vol.GetMute().map(|b| b.as_bool()).unwrap_or(false)))
    }
}

/// Live level of an output, for the meter in the window.
pub struct Meter(IAudioMeterInformation);

impl Meter {
    pub fn open(device: &str) -> Option<Meter> {
        unsafe {
            let (d, _) = devices().into_iter().find(|d| device_match(&d.1.name, device))?;
            d.Activate(CLSCTX_ALL, None).ok().map(Meter)
        }
    }
    /// 0.0 - 1.0. None when the device is gone.
    pub fn peak(&self) -> Option<f32> {
        unsafe { self.0.GetPeakValue().ok() }
    }
}

// ------------------------------------------------------------------ notification

/// Windows notification from our tray icon. Windows itself holds these back while a full-screen
/// game or "do not disturb" is on.
pub fn notify(title: &str, text: &str) {
    fn put(dst: &mut [u16], s: &str) {
        let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
        dst[..v.len()].copy_from_slice(&v);
    }
    unsafe {
        let me = std::process::id();
        let mut h = HWND::default();
        // The tray icon belongs to a hidden window of the tray-icon crate.
        while let Ok(n) = FindWindowExW(HWND::default(), h, w!("tray_icon_app"), PCWSTR::null()) {
            if n.0.is_null() {
                return;
            }
            h = n;
            if window_pid(h) == me {
                for uid in 1..=8 {
                    let mut d = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: h,
                        uID: uid,
                        uFlags: NIF_INFO,
                        dwInfoFlags: NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
                        ..Default::default()
                    };
                    put(&mut d.szInfoTitle, title);
                    put(&mut d.szInfo, text);
                    if Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
                        return;
                    }
                }
                return;
            }
        }
    }
}

pub fn local_time() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Sleeps up to `ms`, waking at once for tray clicks and other window messages.
pub fn wait(ms: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, QS_ALLINPUT};
    unsafe {
        MsgWaitForMultipleObjects(None, BOOL::from(false), ms, QS_ALLINPUT);
    }
}

// ------------------------------------------------------------------ Equalizer APO paths

pub fn apo_config_dir(cfg: &Config) -> PathBuf {
    if !cfg.apo_config_dir.trim().is_empty() {
        return PathBuf::from(cfg.apo_config_dir.trim());
    }
    let from_reg = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\EqualizerAPO", KEY_READ)
        .and_then(|k| k.get_value::<String, _>("ConfigPath"))
        .ok();
    PathBuf::from(from_reg.unwrap_or_else(|| r"C:\Program Files\EqualizerAPO\config".into()))
}

pub fn apo_installed() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SOFTWARE\EqualizerAPO", KEY_READ).is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ApoOnDevice {
    Yes,
    No,
    /// Installed, but "audio enhancements" are switched off for the device in Windows.
    EnhancementsOff,
    Unknown,
}

/// Is Equalizer APO attached to this output? Driver updates sometimes silently remove it.
pub fn apo_on_device(id: &str) -> ApoOnDevice {
    // Equalizer APO's pre-mix and post-mix effect ids.
    const IDS: [&str; 2] = ["eacd2258-fcac-4ff4-b36d-419e924a6d79", "ec1cc9ce-faed-4822-828a-82a81a6f018f"];
    const NO_FX: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
    let path = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{id}\FxProperties");
    let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_READ) else {
        return ApoOnDevice::Unknown;
    };
    if k.get_value::<u32, _>(NO_FX).is_ok_and(|v| v == 1) {
        return ApoOnDevice::EnhancementsOff;
    }
    let found = k.enum_values().flatten().any(|(_, v)| {
        let text = String::from_utf16_lossy(
            &v.bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>(),
        )
        .to_lowercase();
        IDS.iter().any(|i| text.contains(i))
    });
    if found {
        ApoOnDevice::Yes
    } else {
        ApoOnDevice::No
    }
}

/// Equalizer APO's own "which devices" window.
pub fn open_apo_devices(apo_dir: &Path) {
    let base = apo_dir.parent().unwrap_or(apo_dir);
    for exe in ["DeviceSelector.exe", "Configurator.exe"] {
        let p = base.join(exe);
        if p.exists() {
            unsafe {
                ShellExecuteW(HWND::default(), w!("runas"), &HSTRING::from(p.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
            return;
        }
    }
}

/// One-time fix: lets this user write <config>\XS and config.txt. Shows a UAC prompt.
pub fn fix_permissions(apo_dir: &Path) {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.is_empty() {
        return;
    }
    let xs = apo_dir.join("XS");
    let cfg = apo_dir.join("config.txt");
    let params = format!(
        "/c mkdir \"{xs}\" 2>nul & icacls \"{xs}\" /grant \"{user}\":(OI)(CI)M & icacls \"{cfg}\" /grant \"{user}\":M",
        xs = xs.display(),
        cfg = cfg.display(),
        user = user
    );
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            w!("cmd.exe"),
            &HSTRING::from(params),
            PCWSTR::null(),
            SW_HIDE,
        );
    }
}

// ------------------------------------------------------------------ autostart

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "EditionXS";

pub fn autostart_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|k| k.get_value::<String, _>(RUN_NAME))
        .is_ok()
}

/// If the exe was moved, point the startup entry at its new place.
pub fn refresh_autostart() {
    if autostart_enabled() {
        set_autostart(true);
    }
}

pub fn set_autostart(on: bool) -> bool {
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE) {
        Ok(k) => k,
        Err(_) => return false,
    };
    if on {
        match std::env::current_exe() {
            Ok(exe) => key.set_value(RUN_NAME, &format!("\"{}\"", exe.display())).is_ok(),
            Err(_) => false,
        }
    } else {
        let _ = key.delete_value(RUN_NAME);
        true
    }
}

// ------------------------------------------------------------------ Dolby Access (UI Automation)

unsafe fn name_of(e: &IUIAutomationElement) -> String {
    e.CurrentName().map(|b| b.to_string()).unwrap_or_default()
}

unsafe fn press(e: &IUIAutomationElement) -> bool {
    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
        if p.Select().is_ok() {
            return true;
        }
    }
    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
        if p.Invoke().is_ok() {
            return true;
        }
    }
    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
        if p.DoDefaultAction().is_ok() {
            return true;
        }
    }
    false
}

/// Finds a clickable element for `name`. Dolby Access names its profile rows
/// "Movie profile: " (AutomationId SoundProfileNavigation_movie) with a plain "Movie" text inside,
/// so list items win over text with the same name.
unsafe fn find_named(uia: &IUIAutomation, root: &IUIAutomationElement, name: &str) -> Option<IUIAutomationElement> {
    let cond = uia.CreateTrueCondition().ok()?;
    let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
    let n = all.Length().ok()?;
    let want = name.trim().to_lowercase();
    let key = want.replace(' ', "");
    let (mut by_id, mut by_item, mut exact) = (None, None, None);
    for i in 0..n {
        let Ok(e) = all.GetElement(i) else { continue };
        let nm = name_of(&e).trim().to_lowercase();
        let is_item = e.CurrentControlType().ok() == Some(UIA_ListItemControlTypeId);
        if is_item {
            let id = e.CurrentAutomationId().map(|b| b.to_string().to_lowercase()).unwrap_or_default();
            if let Some(rest) = id.strip_prefix("soundprofilenavigation_") {
                if rest == key || rest.starts_with(&format!("{key}_")) {
                    by_id.get_or_insert(e.clone());
                }
            }
            if nm == want || nm.starts_with(&format!("{want} profile")) {
                by_item.get_or_insert(e.clone());
            }
        }
        if nm == want {
            exact.get_or_insert(e);
        }
    }
    by_id.or(by_item).or(exact)
}

unsafe fn dolby_window(uia: &IUIAutomation) -> Option<IUIAutomationElement> {
    let root = uia.GetRootElement().ok()?;
    let cond = uia.CreateTrueCondition().ok()?;
    let kids = root.FindAll(TreeScope_Children, &cond).ok()?;
    for i in 0..kids.Length().unwrap_or(0) {
        if let Ok(e) = kids.GetElement(i) {
            if name_of(&e).to_lowercase().contains("dolby access") {
                return Some(e);
            }
        }
    }
    None
}

const DOLBY_APP: &str = r"shell:AppsFolder\DolbyLaboratories.DolbyAccess_rz1tebttyb220!App";

pub fn dolby_installed() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
            KEY_READ,
        )
        .map(|k| k.enum_keys().flatten().any(|n| n.starts_with("DolbyLaboratories.DolbyAccess_")))
        .unwrap_or(false)
}

fn dolby_hwnd() -> Option<HWND> {
    unsafe { FindWindowW(PCWSTR::null(), w!("Dolby Access")).ok().filter(|h| !h.0.is_null()) }
}

pub fn dolby_is_open() -> bool {
    dolby_hwnd().is_some()
}

/// Opens Dolby Access and minimises it as soon as its window appears.
pub fn dolby_open_minimised() -> Result<(), String> {
    if dolby_is_open() {
        return Ok(());
    }
    unsafe {
        ShellExecuteW(HWND::default(), w!("open"), w!("explorer.exe"), &HSTRING::from(DOLBY_APP), PCWSTR::null(), SW_SHOWMINNOACTIVE);
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Some(h) = dolby_hwnd() {
                // Let it finish loading, or it comes back up by itself.
                std::thread::sleep(std::time::Duration::from_millis(2500));
                let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
                return Ok(());
            }
        }
    }
    Err("Dolby Access did not open.".into())
}

/// Selects a profile ("Game", "Movie", "Music", "Voice", "Custom 1"...) in the Dolby Access app.
/// Dolby Access must be open (it can be minimised).
pub fn dolby_select(profile: &str) -> Result<String, String> {
    com_init_mta();
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("UI Automation: {e}"))?;
        let win = dolby_window(&uia).ok_or("Dolby Access is not open. Open it once and leave it minimised.")?;
        // A minimised Store app stops updating its UI, so show it for a moment without focus.
        let hwnd = win.CurrentNativeWindowHandle().unwrap_or_default();
        let was_min = !hwnd.0.is_null() && IsIconic(hwnd).as_bool();
        if was_min {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            std::thread::sleep(std::time::Duration::from_millis(1200));
        }
        let r = dolby_pick(&uia, &win, profile);
        if was_min {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        r
    }
}

unsafe fn dolby_pick(uia: &IUIAutomation, win: &IUIAutomationElement, profile: &str) -> Result<String, String> {
    {
        let target = match find_named(uia, win, profile) {
            Some(t) => t,
            None => {
                // The profile list lives on the SETTINGS page.
                if let Some(s) = find_named(uia, win, "SETTINGS").or_else(|| find_named(uia, win, "Settings")) {
                    press(&s);
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
                find_named(uia, win, profile).ok_or(format!("'{profile}' not found in Dolby Access"))?
            }
        };
        if press(&target) {
            Ok(format!("Dolby: {profile}"))
        } else {
            Err(format!("Could not click '{profile}' in Dolby Access"))
        }
    }
}


/// Restore and focus an existing top-level window with this exact title. False if none is visible.
pub fn focus_window(title: &str) -> bool {
    unsafe {
        match FindWindowW(PCWSTR::null(), &HSTRING::from(title)) {
            Ok(h) if !h.0.is_null() && IsWindowVisible(h).as_bool() => {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
                true
            }
            _ => false,
        }
    }
}

/// Open a text file in Notepad.
pub fn edit(p: &Path) {
    let _ = std::process::Command::new("notepad.exe").arg(p).spawn();
}

/// Open a web page or a Windows settings page.
pub fn open(target: &str) {
    unsafe {
        ShellExecuteW(HWND::default(), w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}
