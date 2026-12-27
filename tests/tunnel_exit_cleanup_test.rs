use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use javdb_desktop::tunnel::{
    kill_all_spawned, register_external_child_pid_for_test, registered_child_count, SshTunnel,
    TunnelConfig,
};

struct ChildGuard(Vec<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        for c in self.0.iter_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(target_os = "windows")]
fn wait_pid_exited(pid: u32, timeout_ms: u32) -> bool {
    use std::ffi::c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn WaitForSingleObject(hHandle: *mut c_void, dwMilliseconds: u32) -> u32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            // 句柄打不开通常意味着进程对象已不存在
            return true;
        }
        let r = WaitForSingleObject(h, timeout_ms);
        let _ = CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

#[test]
fn tunnel_disabled_message_and_kill_all_spawned_cleanup() {
    // 私有名词清理校验：未启用隧道时报错文案为通用 SSH 文案
    let mut t = SshTunnel::new(TunnelConfig::default());
    let err = t.ensure_running().expect_err("disabled tunnel must fail");
    assert_eq!(err, "SSH 隧道未启用");
    assert_eq!(registered_child_count(), 0);

    // 清理测试前可能残留的测试状态（不动非测试 PID：当前测试进程独占本测试二进制注册表）
    kill_all_spawned();
    assert_eq!(registered_child_count(), 0);

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Start-Sleep -Seconds 60",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut children = Vec::new();
    for _ in 0..2 {
        let c = cmd.spawn().expect("spawn sleeping test child process");
        children.push(c);
    }

    let mut guard = ChildGuard(children);
    let pids: Vec<u32> = guard.0.iter().map(|c| c.id()).collect();
    for &pid in &pids {
        register_external_child_pid_for_test(pid);
    }
    assert_eq!(registered_child_count(), pids.len());
    assert!(
        !wait_pid_exited(pids[0], 0),
        "test child should be alive before kill"
    );

    let start = Instant::now();
    kill_all_spawned();
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(1000),
        "kill_all_spawned took too long: {elapsed:?}"
    );
    assert_eq!(registered_child_count(), 0);

    #[cfg(target_os = "windows")]
    for &pid in &pids {
        assert!(
            wait_pid_exited(pid, 2000),
            "child PID {pid} did not exit within 2000ms"
        );
    }

    // 幂等性：第二次调用立即返回且不报错
    let start2 = Instant::now();
    kill_all_spawned();
    assert!(start2.elapsed() < Duration::from_millis(100));
    assert_eq!(registered_child_count(), 0);

    for c in guard.0.iter_mut() {
        let _ = c.wait();
    }
}
