// TMNF-Steam : petite interface Windows (API Win32 directe, aucune dependance externe).
// Elle lance le script PowerShell integre SANS fenetre console, affiche son journal en direct
// et propose Hote / Invite / Solo.
#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::io::{BufRead, BufReader};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

const SCRIPT: &str = include_str!("../../tmnf-steam.ps1");
const NO_WINDOW: u32 = 0x0800_0000; // CREATE_NO_WINDOW

type HWND = isize;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}
#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}
#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    w_param: WPARAM,
    l_param: LPARAM,
    time: u32,
    pt: POINT,
}
#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(c: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: isize, inst: isize, param: *mut c_void) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> i32;
    fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn UpdateWindow(h: HWND) -> i32;
    fn DestroyWindow(h: HWND) -> i32;
    fn EnableWindow(h: HWND, en: i32) -> i32;
    fn SetWindowTextW(h: HWND, s: *const u16) -> i32;
    fn GetWindowTextLengthW(h: HWND) -> i32;
    fn MessageBoxW(h: HWND, text: *const u16, cap: *const u16, t: u32) -> i32;
    fn LoadCursorW(inst: isize, name: *const u16) -> isize;
    fn AdjustWindowRect(r: *mut RECT, style: u32, menu: i32) -> i32;
    fn GetSystemMetrics(i: i32) -> i32;
    fn GetDpiForSystem() -> u32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, outprec: u32, clipprec: u32, quality: u32, pitch: u32, face: *const u16) -> isize;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> isize;
    fn SetInformationJobObject(job: isize, class: i32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
}

// Job Windows : si l'interface disparait (fermeture, crash), tout ce qu'elle a lance est tue avec elle.
#[repr(C)]
struct JobBasicLimit {
    per_process_user_time: i64,
    per_job_user_time: i64,
    limit_flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}
#[repr(C)]
struct JobExtendedLimit {
    basic: JobBasicLimit,
    io_counters: [u64; 6],
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}
static JOB: AtomicIsize = AtomicIsize::new(0);

unsafe fn create_kill_on_close_job() {
    let job = CreateJobObjectW(null(), null());
    if job == 0 {
        return;
    }
    let mut info: JobExtendedLimit = std::mem::zeroed();
    info.basic.limit_flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    SetInformationJobObject(job, 9, &info as *const _ as *const c_void, std::mem::size_of::<JobExtendedLimit>() as u32);
    JOB.store(job, Relaxed);
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetFolderPathW(hwnd: isize, csidl: i32, token: isize, flags: u32, path: *mut u16) -> i32;
}
#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControls();
}

// Messages et styles Win32
const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_SETFONT: u32 = 0x0030;
const WM_COMMAND: u32 = 0x0111;
const WM_APP: u32 = 0x8000;
const WM_APP_DONE: u32 = 0x8001;
const WM_APP_GAME_GONE: u32 = 0x8002;
const EM_SETSEL: u32 = 0x00B1;
const EM_SCROLLCARET: u32 = 0x00B7;
const EM_REPLACESEL: u32 = 0x00C2;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_WINDOW: u32 = 0x00CA_0000; // titre + menu systeme + reduire, taille fixe
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_READONLY: u32 = 0x0800;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const MB_YESNO: u32 = 0x0004;
const MB_ICONQUESTION: u32 = 0x0020;
const MB_ICONINFORMATION: u32 = 0x0040;
const IDYES: i32 = 6;

const ID_HOST: isize = 101;
const ID_CLIENT: isize = 102;
const ID_SOLO: isize = 103;
const ID_STOP: isize = 104;
const ID_LOGS: isize = 105;

static DPI: AtomicI32 = AtomicI32::new(96);
static LOG_EDIT: AtomicIsize = AtomicIsize::new(0);
static STATUS: AtomicIsize = AtomicIsize::new(0);
static B_HOST: AtomicIsize = AtomicIsize::new(0);
static B_CLIENT: AtomicIsize = AtomicIsize::new(0);
static B_SOLO: AtomicIsize = AtomicIsize::new(0);
static B_STOP: AtomicIsize = AtomicIsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static PID: AtomicU32 = AtomicU32::new(0);
static SOLO: AtomicBool = AtomicBool::new(false);

fn sc(x: i32) -> i32 {
    x * DPI.load(Relaxed) / 96
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn work_dir() -> PathBuf {
    let mut buf = [0u16; 260];
    unsafe {
        SHGetFolderPathW(0, 5, 0, 0, buf.as_mut_ptr()); // CSIDL_PERSONAL = Documents
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(260);
    PathBuf::from(String::from_utf16_lossy(&buf[..n])).join("TMNF-Steam")
}

fn tool_present(dir: &Path) -> bool {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if tool_present(&p) {
                    return true;
                }
            } else if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
                let l = n.to_lowercase();
                if l.ends_with(".exe") && !l.contains("unins") && !l.contains("vc_redist") {
                    return true;
                }
            }
        }
    }
    false
}

unsafe fn msgbox(hwnd: HWND, text: &str, caption: &str, flags: u32) -> i32 {
    MessageBoxW(hwnd, wide(text).as_ptr(), wide(caption).as_ptr(), flags)
}

unsafe fn append_log(text: &str) {
    let h = LOG_EDIT.load(Relaxed);
    let mut w: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().collect();
    w.extend_from_slice(&[13, 10, 0]);
    let len = GetWindowTextLengthW(h);
    SendMessageW(h, EM_SETSEL, len as usize, len as isize);
    SendMessageW(h, EM_REPLACESEL, 0, w.as_ptr() as isize);
    SendMessageW(h, EM_SCROLLCARET, 0, 0);
}

unsafe fn set_status(text: &str) {
    SetWindowTextW(STATUS.load(Relaxed), wide(text).as_ptr());
}

unsafe fn set_busy(busy: bool) {
    let en = if busy { 0 } else { 1 };
    EnableWindow(B_HOST.load(Relaxed), en);
    EnableWindow(B_CLIENT.load(Relaxed), en);
    EnableWindow(B_SOLO.load(Relaxed), en);
    EnableWindow(B_STOP.load(Relaxed), if busy { 1 } else { 0 });
}

fn hidden(program: &str) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(NO_WINDOW);
    c
}

fn kill_tree() {
    let pid = PID.load(Relaxed);
    if pid != 0 {
        let _ = hidden("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).status();
    }
}

fn kill_game() {
    for exe in ["TmForever.exe", "TmForeverLauncher.exe"] {
        let _ = hidden("taskkill").args(["/IM", exe, "/F"]).status();
    }
}

fn game_running() -> bool {
    hidden("tasklist")
        .args(["/FI", "IMAGENAME eq TmForever.exe", "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("TmForever.exe"))
        .unwrap_or(false)
}

// Mode solo : quand TrackMania se ferme, l'interface se ferme aussi.
fn watch_solo(hwnd: HWND) {
    if SOLO.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let t0 = Instant::now();
        let mut seen = false;
        loop {
            std::thread::sleep(Duration::from_secs(3));
            if game_running() {
                seen = true;
            } else if seen {
                unsafe {
                    PostMessageW(hwnd, WM_APP_GAME_GONE, 0, 0);
                }
                return;
            } else if t0.elapsed() > Duration::from_secs(600) {
                SOLO.store(false, Relaxed);
                return;
            }
        }
    });
}

fn pump<R: std::io::Read + Send + 'static>(r: R, hwnd: HWND) {
    std::thread::spawn(move || {
        let mut br = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match br.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let s = String::from_utf8_lossy(&buf).trim_end().to_string();
                    if s.is_empty() {
                        continue;
                    }
                    let b = Box::into_raw(Box::new(s));
                    unsafe {
                        PostMessageW(hwnd, WM_APP, 0, b as isize);
                    }
                }
            }
        }
    });
}

unsafe fn start(hwnd: HWND, role: &str) {
    if RUNNING.load(Relaxed) {
        return;
    }
    let dir = work_dir();
    let _ = std::fs::create_dir_all(&dir);
    let script = dir.join("tmnf-steam.ps1");
    if let Err(e) = std::fs::write(&script, format!("\u{FEFF}{}", SCRIPT)) {
        append_log(&format!("Impossible d'ecrire le script : {}", e));
        return;
    }
    let mut auto = false;
    if !tool_present(&dir.join("outil")) {
        let q = "L'outil de tunnel Steam (Steam P2P Adapter v1.0.0, environ 1,1 Mo, projet communautaire non signé, sans licence) n'est pas installé.\n\nSource : github.com/YAL-Game-Tools/Steam-P2P-Adapter\n\nLe télécharger dans le dossier de travail ?";
        if msgbox(hwnd, q, "Télécharger l'outil", MB_YESNO | MB_ICONQUESTION) != IDYES {
            append_log("Téléchargement refusé : rien n'a été lancé.");
            return;
        }
        auto = true;
    }
    let mut cmd = hidden("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .args(["-Role", role, "-LaunchGame"]);
    if auto {
        cmd.arg("-AutoInstallTool");
    }
    cmd.current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    match cmd.spawn() {
        Ok(mut child) => {
            PID.store(child.id(), Relaxed);
            let job = JOB.load(Relaxed);
            if job != 0 {
                AssignProcessToJobObject(job, child.as_raw_handle() as isize);
            }
            if let Some(o) = child.stdout.take() {
                pump(o, hwnd);
            }
            if let Some(e) = child.stderr.take() {
                pump(e, hwnd);
            }
            RUNNING.store(true, Relaxed);
            set_busy(true);
            set_status(if role == "host" { "En cours : hôte" } else { "En cours : invité" });
            append_log(&format!("--- Démarrage ({}) ---", if role == "host" { "hôte" } else { "invité" }));
            std::thread::spawn(move || {
                let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(0);
                unsafe {
                    PostMessageW(hwnd, WM_APP_DONE, code as usize, 0);
                }
            });
        }
        Err(e) => append_log(&format!("Impossible de lancer PowerShell : {}", e)),
    }
}

unsafe fn ctl(class: &str, text: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, id: isize, font: isize) -> HWND {
    let c = wide(class);
    let t = wide(text);
    let hw = CreateWindowExW(ex, c.as_ptr(), t.as_ptr(), style, sc(x), sc(y), sc(w), sc(h), parent, id, GetModuleHandleW(null()), null_mut());
    SendMessageW(hw, WM_SETFONT, font as usize, 1);
    hw
}

unsafe fn font(pt: i32, weight: i32, face: &str) -> isize {
    CreateFontW(-(pt * DPI.load(Relaxed) / 72), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let f = font(9, 400, "Segoe UI");
            let fb = font(15, 700, "Segoe UI");
            let fm = font(9, 400, "Consolas");
            let vis = WS_CHILD | WS_VISIBLE;
            ctl("STATIC", "TrackMania Nations Forever via Steam", vis, 0, 20, 12, 600, 30, hwnd, 0, fb);
            ctl("STATIC", "Joue en réseau avec un ami, sans VPN ni port à ouvrir. Aucune fenêtre console : tout s'affiche ci-dessous.", vis, 0, 20, 46, 600, 20, hwnd, 0, f);
            B_HOST.store(ctl("BUTTON", "Je suis l'hôte", vis | WS_TABSTOP | BS_DEFPUSHBUTTON, 0, 20, 78, 150, 38, hwnd, ID_HOST, f), Relaxed);
            B_CLIENT.store(ctl("BUTTON", "Je suis l'invité", vis | WS_TABSTOP, 0, 180, 78, 150, 38, hwnd, ID_CLIENT, f), Relaxed);
            B_SOLO.store(ctl("BUTTON", "Solo", vis | WS_TABSTOP, 0, 340, 78, 110, 38, hwnd, ID_SOLO, f), Relaxed);
            B_STOP.store(ctl("BUTTON", "Arrêter", vis | WS_TABSTOP, 0, 460, 78, 160, 38, hwnd, ID_STOP, f), Relaxed);
            let log = ctl("EDIT", "", vis | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY, WS_EX_CLIENTEDGE, 20, 128, 600, 290, hwnd, 200, fm);
            SendMessageW(log, EM_SETLIMITTEXT, 4_000_000, 0);
            LOG_EDIT.store(log, Relaxed);
            STATUS.store(ctl("STATIC", "Prêt.", vis, 0, 20, 430, 430, 22, hwnd, 201, f), Relaxed);
            ctl("BUTTON", "Ouvrir les journaux", vis | WS_TABSTOP, 0, 470, 424, 150, 30, hwnd, ID_LOGS, f);
            EnableWindow(B_STOP.load(Relaxed), 0);
            append_log("Choisis ton rôle. L'hôte crée la partie réseau, l'invité la rejoint. Le détail des étapes s'affichera ici.");
            0
        }
        WM_COMMAND => {
            match (wp & 0xFFFF) as isize {
                ID_HOST => start(hwnd, "host"),
                ID_CLIENT => start(hwnd, "client"),
                ID_SOLO => {
                    let _ = hidden("explorer.exe").arg("steam://rungameid/11020").spawn();
                    append_log("TrackMania Nations Forever demandé à Steam (solo, sans tunnel). L'interface se fermera avec le jeu.");
                    watch_solo(hwnd);
                }
                ID_STOP => {
                    kill_tree();
                    append_log("--- Arrêt demandé ---");
                }
                ID_LOGS => {
                    let logs = work_dir().join("logs");
                    let _ = std::fs::create_dir_all(&logs);
                    let _ = hidden("explorer.exe").arg(logs).spawn();
                }
                _ => {}
            }
            0
        }
        WM_APP => {
            let b = Box::from_raw(lp as *mut String);
            append_log(&b);
            if b.contains("You can now connect") {
                set_status("Prêt : dans TrackMania, rejoins 127.0.0.1:2350");
            } else if b.contains("[ERREUR]") {
                set_status("Une erreur est apparue : voir le journal");
            }
            0
        }
        WM_APP_DONE => {
            RUNNING.store(false, Relaxed);
            PID.store(0, Relaxed);
            set_busy(false);
            if wp == 3 {
                append_log("--- TrackMania s'est fermé : tout est arrêté ---");
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else {
                set_status("Terminé. Le journal complet est dans « Ouvrir les journaux ».");
                append_log("--- Terminé ---");
            }
            0
        }
        WM_APP_GAME_GONE => {
            SOLO.store(false, Relaxed);
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            0
        }
        WM_CLOSE => {
            if RUNNING.load(Relaxed) || SOLO.load(Relaxed) {
                let q = "Quitter arrête le tunnel Steam et ferme TrackMania Nations Forever.\n\nQuitter quand même ?";
                if msgbox(hwnd, q, "Quitter", MB_YESNO | MB_ICONINFORMATION) != IDYES {
                    return 0;
                }
                kill_tree();
                kill_game();
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    unsafe {
        InitCommonControls();
        create_kill_on_close_job();
        DPI.store(GetDpiForSystem() as i32, Relaxed);
        let inst = GetModuleHandleW(null());
        let cls = wide("TmnfSteamWnd");
        let wc = WNDCLASSW {
            style: 0x0003, // CS_HREDRAW | CS_VREDRAW
            lpfn_wnd_proc: wndproc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: inst,
            h_icon: 0,
            h_cursor: LoadCursorW(0, 32512usize as *const u16), // IDC_ARROW
            hbr_background: 16, // COLOR_BTNFACE + 1
            lpsz_menu_name: null(),
            lpsz_class_name: cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let mut r = RECT { left: 0, top: 0, right: sc(640), bottom: sc(468) };
        AdjustWindowRect(&mut r, WS_WINDOW, 0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let x = (GetSystemMetrics(0) - w) / 2;
        let y = (GetSystemMetrics(1) - h) / 2;
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wide("TMNF via Steam").as_ptr(), WS_WINDOW, x, y, w, h, 0, 0, inst, null_mut());
        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
