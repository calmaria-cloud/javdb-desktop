//! 验证 Windows 系统通知区域真实接受本客户端的托盘图标与右键菜单。

#[test]
#[ignore]
fn tray_icon_registered_in_windows_shell() {
    let tray = javdb_desktop::tray_win::TrayHandle::create(
        vec![245, 166, 35, 255].repeat(64 * 64),
        64,
        64,
        true,
    )
    .expect("创建托盘图标失败");
    let ok = tray.rect_is_registered();
    println!("Shell_NotifyIconGetRect registered = {ok}");
    assert!(
        ok,
        "Shell_NotifyIconGetRect 返回 None：图标未注册到通知区域"
    );
    drop(tray);
}
