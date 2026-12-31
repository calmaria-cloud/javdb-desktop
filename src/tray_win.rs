//! Windows 系统托盘与前台窗口显示辅助。

use std::sync::{mpsc::Receiver, Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCmd {
    ShowWindow,
    HideWindow,
    ToggleAutoPoll,
    CheckSubsNow,
    OpenSubsPage,
    OpenDownloadsPage,
    Quit,
}

pub struct TrayHandle {
    #[cfg(target_os = "windows")]
    pub _tray: tray_icon::TrayIcon,
    pub rx: Receiver<TrayCmd>,
    pause_item: Option<tray_icon::menu::CheckMenuItem>,
}

pub const ID_SHOW: &str = "tray_show";
pub const ID_PAUSE_POLL: &str = "tray_pause_poll";
pub const ID_CHECK_SUBS: &str = "tray_check_subs";
pub const ID_OPEN_SUBS: &str = "tray_open_subs";
pub const ID_OPEN_DOWNLOADS: &str = "tray_open_downloads";
pub const ID_QUIT: &str = "tray_quit";

impl TrayHandle {
    /// 在当前线程（UI 主线程）创建托盘图标与右键菜单，并启动事件转发线程。
    pub fn create(
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        auto_poll_initially_on: bool,
    ) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem};
            use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

            let menu = Menu::new();
            let show = MenuItem::with_id(ID_SHOW, "显示主窗口", true, None);
            let pause = CheckMenuItem::with_id(
                ID_PAUSE_POLL,
                "暂停自动追更",
                true,
                !auto_poll_initially_on,
                None,
            );
            let check = MenuItem::with_id(ID_CHECK_SUBS, "立即检查订阅", true, None);
            let subs = MenuItem::with_id(ID_OPEN_SUBS, "打开订阅追更", true, None);
            let dls = MenuItem::with_id(ID_OPEN_DOWNLOADS, "打开下载管理", true, None);
            let quit = MenuItem::with_id(ID_QUIT, "退出 JavDB Desktop", true, None);
            menu.append_items(&[&show, &pause, &check, &subs, &dls, &quit])
                .map_err(|e| format!("创建托盘菜单失败：{e}"))?;

            let icon = tray_icon::Icon::from_rgba(rgba, width, height)
                .map_err(|e| format!("托盘图标格式错误：{e}"))?;
            let tray = TrayIconBuilder::new()
                .with_tooltip("JavDB Desktop")
                .with_icon(icon)
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| format!("创建系统托盘图标失败：{e}"))?;

            let (tx, rx) = std::sync::mpsc::channel::<TrayCmd>();

            // 菜单事件转发
            let tx_menu = tx.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
                let cmd = match ev.id.0.as_str() {
                    ID_SHOW => Some(TrayCmd::ShowWindow),
                    ID_PAUSE_POLL => Some(TrayCmd::ToggleAutoPoll),
                    ID_CHECK_SUBS => Some(TrayCmd::CheckSubsNow),
                    ID_OPEN_SUBS => Some(TrayCmd::OpenSubsPage),
                    ID_OPEN_DOWNLOADS => Some(TrayCmd::OpenDownloadsPage),
                    ID_QUIT => Some(TrayCmd::Quit),
                    _ => None,
                };
                if let Some(c) = cmd {
                    let _ = tx_menu.send(c);
                }
            })));

            // 单击左键唤起窗口
            let tx_click = tx.clone();
            TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    let _ = tx_click.send(TrayCmd::ShowWindow);
                }
            }));

            return Ok(Self {
                _tray: tray,
                rx,
                pause_item: Some(pause),
            });
        }
        #[cfg(not(target_os = "windows"))]
        {
            let (_tx, rx) = std::sync::mpsc::channel();
            let _ = (rgba, width, height);
            Ok(Self {
                rx,
                pause_item: None,
            })
        }
    }

    pub fn set_auto_poll_paused(&self, paused: bool) {
        if let Some(item) = &self.pause_item {
            item.set_checked(paused);
        }
    }

    /// 通过系统 `Shell_NotifyIconGetRect` 确认图标已真实注册进 Windows 通知区域。
    pub fn rect_is_registered(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self._tray.rect().is_some()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }

    pub fn drain(&self) -> Vec<TrayCmd> {
        let mut out = Vec::new();
        while let Ok(c) = self.rx.try_recv() {
            out.push(c);
        }
        out
    }
}

/// 显示并置顶唤起窗口（同进程内调用，例如托盘菜单点击）。
pub fn show_main_window() {
    START_MINIMIZED_HOLD.store(false, std::sync::atomic::Ordering::SeqCst);
    // 同时走原生 Win32 ShowWindow + PostMessage 唤醒，兼容已隐藏且事件循环休眠的情况
    wake_any_window();
}

pub static WAKE_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// `--start-minimized` 启动后保持窗口隐藏；eframe/winit 首帧会通过 Win32 再次显示窗口，
/// 原生窗口过程在收到显式唤醒（WM_USER_WAKE / 托盘菜单显示）前拦截非授权的 WM_SHOWWINDOW。
pub static START_MINIMIZED_HOLD: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 点 X 是否最小化到托盘（默认 false = 点 X 真正退出进程）。
pub static CLOSE_TO_TRAY_NATIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "windows")]
static ORIGINAL_WNDPROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[cfg(target_os = "windows")]
static TARGET_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// 给主窗口安装原生 Windows WndProc 子类，直接拦截系统 WM_CLOSE 消息。
/// 这样点右上角 X 的行为不依赖 eframe/egui 的事件循环回调是否及时执行：
/// - 默认 `CLOSE_TO_TRAY_NATIVE = false`：立刻关闭窗口并以 ExitProcess(0) 结束进程，绝不留下后台幽灵进程；
/// - 若用户显式勾选「点 X 最小化到托盘」：隐藏窗口返回 0，不交给 winit 销毁。
/// 同时处理 `WM_USER_WAKE`，收到跨进程唤醒消息时立即恢复显示。
pub fn install_native_wnd_hook() {
    #[cfg(target_os = "windows")]
    unsafe {
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CallWindowProcW, EnumWindows, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_WNDPROC,
        };
        if ORIGINAL_WNDPROC.load(Ordering::SeqCst) != 0 {
            return;
        }
        // 找到属于本进程的主窗口 HWND
        struct Ctx {
            my_pid: u32,
            found: isize,
        }
        unsafe extern "system" fn cb(hwnd: windows_sys::Win32::Foundation::HWND, lp: isize) -> i32 {
            let ctx = &mut *(lp as *mut Ctx);
            let mut pid: u32 = 0;
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.my_pid {
                let mut cls = [0u16; 64];
                let n = windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(
                    hwnd,
                    cls.as_mut_ptr(),
                    64,
                );
                let c = String::from_utf16_lossy(&cls[..(n as usize).min(63)]);
                if c.contains("Window Class") {
                    ctx.found = hwnd as isize;
                    return 0;
                }
            }
            1
        }
        let mut ctx = Ctx {
            my_pid: std::process::id(),
            found: 0,
        };
        EnumWindows(Some(cb), &mut ctx as *mut Ctx as isize);
        if ctx.found == 0 {
            return;
        }
        let hwnd = ctx.found as windows_sys::Win32::Foundation::HWND;
        TARGET_HWND.store(ctx.found, Ordering::SeqCst);
        let prev = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        if prev != 0 {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, native_proc as *const () as isize);
            ORIGINAL_WNDPROC.store(prev, Ordering::SeqCst);
        }
        let _ = CallWindowProcW as *const ();
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn native_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
    };
    const WM_CLOSE: u32 = 0x0010;
    const WM_USER_WAKE: u32 = 0x0400 + 42;
    const WM_SHOWWINDOW: u32 = 0x0018;
    match msg {
        WM_CLOSE => {
            if CLOSE_TO_TRAY_NATIVE.load(Ordering::SeqCst) {
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            // 立即退出整个进程前清理隧道拉起的 ssh.exe 等子进程，避免 std::process::exit 绕过 Drop 留下孤儿进程
            crate::tunnel::kill_all_spawned();
            std::process::exit(0);
        }
        WM_USER_WAKE => {
            START_MINIMIZED_HOLD.store(false, Ordering::SeqCst);
            WAKE_REQUESTED.store(true, Ordering::SeqCst);
            ShowWindow(hwnd, SW_RESTORE);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            return 0;
        }
        WM_SHOWWINDOW if wparam == 1 => {
            if START_MINIMIZED_HOLD.load(Ordering::SeqCst) {
                // 未收到用户唤醒前阻止框架首帧自动显示窗口
                return 0;
            }
        }
        _ => {}
    }
    let prev = ORIGINAL_WNDPROC.load(Ordering::SeqCst);
    if prev != 0 {
        CallWindowProcW(
            std::mem::transmute::<isize, windows_sys::Win32::UI::WindowsAndMessaging::WNDPROC>(
                prev,
            ),
            hwnd,
            msg,
            wparam,
            lparam,
        )
    } else {
        windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// `--start-minimized` 下在首帧后强制把原生窗口隐藏（仅当仍处于启动隐藏状态时调用）。
pub fn hide_native_window_if_hidden_start() {
    #[cfg(target_os = "windows")]
    if START_MINIMIZED_HOLD.load(std::sync::atomic::Ordering::SeqCst) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextLengthW, ShowWindow, SW_HIDE,
        };
        unsafe extern "system" fn cb(hwnd: windows_sys::Win32::Foundation::HWND, lp: isize) -> i32 {
            let ctx = &mut *(lp as *mut (u32, isize));
            let mut pid: u32 = 0;
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.0 && GetWindowTextLengthW(hwnd) > 0 {
                ctx.1 = hwnd as isize;
                return 0;
            }
            1
        }
        let mut data: (u32, isize) = (std::process::id(), 0);
        unsafe {
            EnumWindows(Some(cb), &mut data as *mut _ as isize);
            if data.1 != 0 {
                ShowWindow(data.1 as windows_sys::Win32::Foundation::HWND, SW_HIDE);
            }
        }
    }
}

/// 跨进程唤醒：枚举所有进程标题含 `JavDB Desktop` 的主窗口（不仅当前 PID），投递 WM_SHOWWINDOW + 自定义唤醒消息。
/// 注意：之前的 `show_main_window()` 在第二实例里只查找当前进程 PID（即新进程自己），完全找不到旧进程，这是旧窗口无法被唤起的直接原因！
pub fn wake_existing_window() -> bool {
    wake_any_window()
}

fn wake_any_window() -> bool {
    START_MINIMIZED_HOLD.store(false, std::sync::atomic::Ordering::SeqCst);
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowTextLengthW, PostMessageW, SetForegroundWindow,
            SetWindowPos, ShowWindow, HWND_TOP, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE,
            SW_SHOW,
        };
        const WM_SHOWWINDOW: u32 = 0x0018;
        const WM_USER_WAKE: u32 = 0x0400 + 42;
        struct Ctx {
            items: Vec<isize>,
        }
        unsafe extern "system" fn cb(hwnd: HWND, lp: isize) -> i32 {
            let ctx = &mut *(lp as *mut Ctx);
            if unsafe { GetWindowTextLengthW(hwnd) } > 0 {
                let mut buf = [0u16; 256];
                let n = unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                        hwnd,
                        buf.as_mut_ptr(),
                        256,
                    )
                };
                let title = String::from_utf16_lossy(&buf[..(n as usize).min(255)]);
                let mut cls = [0u16; 64];
                let nc = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), 64) };
                let class_name = String::from_utf16_lossy(&cls[..(nc as usize).min(63)]);
                if title.contains("JavDB Desktop") && class_name.contains("Window Class") {
                    ctx.items.push(hwnd as isize);
                }
            }
            1
        }
        let mut ctx = Ctx { items: Vec::new() };
        unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as isize) };
        let n_found = ctx.items.len();
        for h in ctx.items {
            let hwnd = h as HWND;
            unsafe {
                let _ = PostMessageW(hwnd, WM_SHOWWINDOW, 1, 0);
                let _ = PostMessageW(hwnd, WM_USER_WAKE, 0, 0);
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return n_found > 0;
    }
    #[cfg(not(target_os = "windows"))]
    false
}

/// 隐藏窗口到托盘（不退出进程，订阅轮询与下载刷新继续在后台运行）。
pub fn hide_main_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
}
