//! 单实例运行锁：防止双击启动多个客户端同时触发 JavDB 风控。
//! - Windows 命名互斥体（`CreateMutexW`）保证同一时刻只有一个实例；
//! - 第二个实例检测到已运行后，通过 Windows 消息/窗口枚举把已有窗口唤起到前台并退出。

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    static MUTEX_HANDLE: OnceLock<isize> = OnceLock::new();

    /// 返回 true 表示本进程拿到锁（是第一个实例）；false 表示已有实例在运行。
    pub fn try_acquire() -> bool {
        if MUTEX_HANDLE.get().is_some() {
            return true;
        }
        // 单元测试进程使用独立互斥体名，避免与用户桌面正在运行的真实客户端冲突
        let base = if cfg!(test) {
            format!(
                "Local\\JavDBDesktop_SingleInstance_TEST_{}\0",
                std::process::id()
            )
        } else {
            "Local\\JavDBDesktop_SingleInstance_v1\0".to_string()
        };
        let name: Vec<u16> = base.encode_utf16().collect();
        unsafe {
            let h: HANDLE = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if h.is_null() {
                // 极端失败情况不阻塞用户，放行
                return true;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                windows_sys::Win32::Foundation::CloseHandle(h);
                return false;
            }
            let _ = MUTEX_HANDLE.set(h as isize);
            true
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub fn try_acquire() -> bool {
        true
    }
}

pub use imp::try_acquire;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_acquire_is_idempotent_in_same_process() {
        assert!(try_acquire());
        assert!(try_acquire());
    }
}
