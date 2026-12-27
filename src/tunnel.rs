use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

fn child_pid_registry() -> &'static Mutex<HashSet<u32>> {
    static REGISTRY: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

fn lock_registry() -> MutexGuard<'static, HashSet<u32>> {
    match child_pid_registry().try_lock() {
        Ok(g) => g,
        Err(_) => child_pid_registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    }
}

fn register_child_pid(pid: u32) {
    if pid != 0 {
        lock_registry().insert(pid);
    }
}

fn unregister_child_pid(pid: u32) {
    lock_registry().remove(&pid);
}

/// 注册表内当前记录的活跃子进程数量（供测试与诊断断言）。
pub fn registered_child_count() -> usize {
    lock_registry().len()
}

/// 测试辅助：把一个外部拉起的子进程 PID 登记进活跃注册表。
#[doc(hidden)]
pub fn register_external_child_pid_for_test(pid: u32) {
    register_child_pid(pid);
}

/// 立即终止注册表内全部仍存活的子进程并清空注册表。
/// 供 `WM_CLOSE` / `exit(0)` 之前调用：优先 Win32 `TerminateProcess`（毫秒级），失败再回退 `taskkill`，绝不 panic。
pub fn kill_all_spawned() {
    let pids: Vec<u32> = {
        let mut guard = lock_registry();
        guard.drain().collect()
    };
    for pid in pids {
        if pid == 0 || pid == std::process::id() {
            continue;
        }
        terminate_pid_fast(pid);
    }
}

#[cfg(target_os = "windows")]
fn terminate_pid_fast(pid: u32) {
    use std::ffi::c_void;

    const PROCESS_TERMINATE: u32 = 0x0001;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn TerminateProcess(hProcess: *mut c_void, uExitCode: u32) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    let mut terminated = false;
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            if TerminateProcess(handle, 1) != 0 {
                terminated = true;
            }
            let _ = CloseHandle(handle);
        }
    }

    if !terminated {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .arg("/PID")
            .arg(pid.to_string())
            .arg("/T")
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(not(target_os = "windows"))]
fn terminate_pid_fast(pid: u32) {
    let _ = Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelConfig {
    pub enabled: bool,
    pub ssh_host: String,
    pub ssh_port: u16,
    pub ssh_user: String,
    pub key_path: String,
    pub local_port: u16,
}

impl Default for TunnelConfig {
    fn default() -> Self {
        Self {
            // 高级选项：自有 VPS 的 SSH SOCKS5 隧道（默认关闭；普通用户无需配置，直连或填代理即可）
            enabled: false,
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_user: "root".to_string(),
            key_path: String::new(),
            local_port: 17891,
        }
    }
}

#[allow(dead_code)]
fn default_ssh_key_path() -> String {
    std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .map(|p| {
            p.join(".ssh")
                .join("id_ed25519")
                .to_string_lossy()
                .to_string()
        })
        .unwrap_or_default()
}

impl TunnelConfig {
    pub fn proxy_url(&self) -> String {
        // socks5h 表示域名解析也在远端 SSH 服务器完成，避免本地 DNS 干扰
        format!("socks5h://127.0.0.1:{}", self.local_port)
    }

    pub fn is_port_listening(&self) -> bool {
        is_port_open(self.local_port)
    }
}

pub fn is_port_open(port: u16) -> bool {
    let addr: SocketAddr = match format!("127.0.0.1:{port}").parse() {
        Ok(a) => a,
        Err(_) => return false,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

pub fn check_tcp_reachable(host: &str, port: u16) -> bool {
    if let Ok(addrs) = (host, port).to_socket_addrs() {
        for a in addrs {
            if TcpStream::connect_timeout(&a, Duration::from_millis(600)).is_ok() {
                return true;
            }
        }
    }
    false
}

fn find_ssh_binary() -> PathBuf {
    let system32 = r"C:\Windows\System32\OpenSSH\ssh.exe";
    if Path::new(system32).exists() {
        return PathBuf::from(system32);
    }
    PathBuf::from("ssh.exe")
}

use std::path::PathBuf;

pub struct SshTunnel {
    pub cfg: TunnelConfig,
    child: Option<Child>,
    pub last_error: Option<String>,
    pub last_start_attempt: Option<Instant>,
}

impl SshTunnel {
    pub fn new(cfg: TunnelConfig) -> Self {
        Self {
            cfg,
            child: None,
            last_error: None,
            last_start_attempt: None,
        }
    }

    pub fn set_config(&mut self, cfg: TunnelConfig) -> Result<(), String> {
        let restart_needed = self.cfg.ssh_host != cfg.ssh_host
            || self.cfg.ssh_port != cfg.ssh_port
            || self.cfg.ssh_user != cfg.ssh_user
            || self.cfg.key_path != cfg.key_path
            || self.cfg.local_port != cfg.local_port
            || self.cfg.enabled != cfg.enabled;
        self.cfg = cfg;
        if restart_needed {
            self.stop_owned();
        }
        Ok(())
    }

    pub fn stop_owned(&mut self) {
        if let Some(mut c) = self.child.take() {
            unregister_child_pid(c.id());
            if c.try_wait().ok().flatten().is_none() {
                let _ = c.kill();
            }
            let _ = c.wait();
        }
    }

    /// 确保本机 SOCKS5 隧道可用。若端口未监听则拉起隐藏的 ssh.exe 进程并等待就绪。
    pub fn ensure_running(&mut self) -> Result<String, String> {
        if !self.cfg.enabled {
            return Err("SSH 隧道未启用".to_string());
        }

        // 清理已退出的子进程句柄
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(_)) = c.try_wait() {
                unregister_child_pid(c.id());
                self.child = None;
            }
        }

        // 端口已经在监听且子进程存活（或外部已有隧道），直接复用
        if self.cfg.is_port_listening() {
            return Ok(self.cfg.proxy_url());
        }

        // 子进程还在但端口没起来：若刚启动不足 12 秒，等待它就绪；否则杀掉重拉
        if self.child.is_some() {
            let fresh = self
                .last_start_attempt
                .map(|t| t.elapsed() < Duration::from_secs(12))
                .unwrap_or(false);
            if fresh {
                if self.wait_for_port(Duration::from_secs(8)) {
                    return Ok(self.cfg.proxy_url());
                }
            }
            self.stop_owned();
        }

        // 避免短时间内疯狂重试
        if let Some(t) = self.last_start_attempt {
            if t.elapsed() < Duration::from_secs(2) {
                thread::sleep(Duration::from_millis(300));
            }
        }
        self.last_start_attempt = Some(Instant::now());

        if !Path::new(&self.cfg.key_path).exists() {
            let msg = format!("SSH 私钥不存在：{}", self.cfg.key_path);
            self.last_error = Some(msg.clone());
            return Err(msg);
        }

        let ssh_bin = find_ssh_binary();
        let mut cmd = Command::new(&ssh_bin);
        cmd.arg("-N")
            .arg("-D")
            .arg(format!("127.0.0.1:{}", self.cfg.local_port))
            .arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ExitOnForwardFailure=yes")
            .arg("-o")
            .arg("StrictHostKeyChecking=yes")
            .arg("-o")
            .arg("ServerAliveInterval=25")
            .arg("-o")
            .arg("ServerAliveCountMax=3")
            .arg("-o")
            .arg("ConnectTimeout=10")
            .arg("-i")
            .arg(&self.cfg.key_path)
            .arg("-p")
            .arg(self.cfg.ssh_port.to_string())
            .arg(format!("{}@{}", self.cfg.ssh_user, self.cfg.ssh_host))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        match cmd.spawn() {
            Ok(child) => {
                register_child_pid(child.id());
                self.child = Some(child);
            }
            Err(e) => {
                let msg = format!("启动 ssh.exe 失败：{e}");
                self.last_error = Some(msg.clone());
                return Err(msg);
            }
        }

        if self.wait_for_port(Duration::from_secs(15)) {
            self.last_error = None;
            Ok(self.cfg.proxy_url())
        } else {
            let exited = self
                .child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
            if exited {
                if let Some(c) = self.child.as_ref() {
                    unregister_child_pid(c.id());
                }
                self.child = None;
            }
            let msg = format!(
                "SSH 隧道连接超时或失败（127.0.0.1:{} 未就绪，子进程已退出={exited}）。请检查本机到 {}:{} 的 SSH 网络与密钥权限。",
                self.cfg.local_port, self.cfg.ssh_host, self.cfg.ssh_port
            );
            self.last_error = Some(msg.clone());
            Err(msg)
        }
    }

    fn wait_for_port(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.cfg.is_port_listening() {
                return true;
            }
            thread::sleep(Duration::from_millis(250));
        }
        false
    }

    #[allow(dead_code)]
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        format!("127.0.0.1:{}", self.cfg.local_port)
            .parse()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        self.stop_owned();
    }
}
