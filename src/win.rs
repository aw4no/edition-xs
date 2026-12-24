//! Windows-only helpers: running apps, Windows volume, Dolby Access automation,
//! autostart, single instance and the one-time permission fix.

use crate::core::{Config, Snapshot};
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HWND};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern, TreeScope_Children,
    TreeScope_Descendants, UIA_InvokePatternId, UIA_ListItemControlTypeId, UIA_LegacyIAccessiblePatternId, UIA_SelectionItemPatternId,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetWindowTextW, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE,
    SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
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

/// Running exe names and the title of the window in front, lowercase.
pub fn snapshot() -> Snapshot {
    let mut s = Snapshot::default();
    unsafe {
        if let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(h, &mut e).is_ok() {
                loop {
                    s.processes.push(wide_to_string(&e.szExeFile).to_lowercase());
                    if Process32NextW(h, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(h);
        }
        let hwnd: HWND = GetForegroundWindow();
        if !hwnd.0.is_null() {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 {
                s.fg_title = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
            }
        }
    }
    s
}

/// Windows volume in dB (0 = 100 %) and mute of the playback device whose name contains
/// `device` (the Edition XS DAC), falling back to the default device. Also returns its name.
pub fn volume_db(device: &str) -> Option<(f32, bool, String)> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{IMMDevice, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::STGM_READ;
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let name_of = |d: &IMMDevice| -> String {
            d.OpenPropertyStore(STGM_READ)
                .and_then(|ps| ps.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default()
        };
        let mut pick: Option<IMMDevice> = None;
        let want = device.trim().to_lowercase();
        if !want.is_empty() {
            if let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for i in 0..col.GetCount().unwrap_or(0) {
                    if let Ok(d) = col.Item(i) {
                        if name_of(&d).to_lowercase().contains(&want) {
                            pick = Some(d);
                            break;
                        }
                    }
                }
            }
        }
        let dev = match pick {
            Some(d) => d,
            None => en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?,
        };
        let name = name_of(&dev);
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        let db = vol.GetMasterVolumeLevel().ok()?;
        let mute = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        Some((db, mute, name))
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

/// Writes the Dolby Access UI tree to the log (for fixing the automation).
pub fn dolby_dump() {
    com_init_mta();
    unsafe {
        let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return };
        let Some(win) = dolby_window(&uia) else {
            crate::paths::log("dolby-dump: Dolby Access window not found");
            return;
        };
        let Ok(cond) = uia.CreateTrueCondition() else { return };
        let Ok(all) = win.FindAll(TreeScope_Descendants, &cond) else { return };
        let n = all.Length().unwrap_or(0);
        crate::paths::log(&format!("dolby-dump: {n} elements"));
        for i in 0..n.min(400) {
            if let Ok(e) = all.GetElement(i) {
                let ct = e.CurrentControlType().map(|c| c.0).unwrap_or(0);
                let id = e.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                let cls = e.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                let r = e.CurrentBoundingRectangle().unwrap_or_default();
                crate::paths::log(&format!(
                    "  {i} type={ct} name={:?} id={id:?} class={cls:?} rect=({},{},{},{})",
                    name_of(&e), r.left, r.top, r.right, r.bottom
                ));
            }
        }
    }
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
