<div align="center">
  <img src="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/assets/icon.png" alt="" width="64" height="64">
  <p><strong>在 Windows 上搜索影片、追踪新作，给自己的片库打分。</strong></p>
  <p>JavDB Desktop 1.0.0 · 首个正式版 · Windows x64</p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-setup.exe"><img src="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/installer.png" alt="下载 Windows x64 安装版 EXE" width="151" height="44"></a>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-win64.zip"><img src="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/portable.png" alt="下载 Windows x64 便携版 ZIP" width="135" height="44"></a>
  </p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-setup.exe">安装版 5.44 MiB</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-win64.zip">便携版 7.20 MiB</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/SHA256SUMS.txt">SHA-256 校验</a>
  </p>
</div>

<picture>
  <source media="(max-width: 540px) and (prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/compact-dark.webp">
  <source media="(max-width: 540px)" srcset="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/compact-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/home-dark.webp">
  <img alt="JavDB Desktop 首页，左侧切换榜单，顶部搜索，中间展示封面、评分与收藏状态" src="https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/home-light.webp" width="100%">
</picture>

<sub>v1.0.0 界面离线演示，封面、片名和评分均为虚构。窄屏显示桌面界面的局部。</sub>

## 选哪个版本

- **日常使用选安装版。** 安装到当前用户目录，自带开始菜单快捷方式和卸载程序，无需管理员权限。
- **想先试试选便携版。** 完整解压 ZIP，打开 `javdb-desktop.exe`。两个版本都在 `%APPDATA%\JavDBDesktop` 保存本机数据。

> **运行前请先核对下载文件。** 安装程序和主程序使用 `CN=JavDB Desktop Dev` 自签名证书，Windows 默认不信任该证书，可能出现 SmartScreen 提示。校验值一致只能确认文件与发布记录相符。来源存疑或校验不符时请停止运行。

<details>
<summary><strong>如何校验文件</strong> · PowerShell 命令与 SHA-256 完整值</summary>

在下载目录打开 PowerShell，按下载的文件选择一条命令。便携版请校验解压前的 ZIP。

```powershell
Get-FileHash .\javdb-desktop-v1.0.0-setup.exe -Algorithm SHA256
Get-FileHash .\javdb-desktop-v1.0.0-win64.zip -Algorithm SHA256
```

核对同名文件的全部 64 个字符，字母大小写不影响结果。

```text
bfbdf07a9957bcffb79b2c3f9ee8b3af1491cd7154ba3b5d497de06187926a58  javdb-desktop-v1.0.0-setup.exe
1cd726e6d22b828f932f5594ff5093f822e308eb50a42b0bd5b50fedb54af926  javdb-desktop-v1.0.0-win64.zip
9f52f7de2eb9131579f950752f4e483bf6d962d99cc97cd4cf562450ad3dd74d  manifest.json
```

[下载校验文件](https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/SHA256SUMS.txt) · [审阅 v1.0.0 源码](https://github.com/calmaria-cloud/javdb-desktop/tree/v1.0.0) · [从源码构建](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md#从源码构建)

</details>

## 首次打开，试试这三件事

1. **逛一逛首页。** 跳过登录即可浏览推荐和榜单。按 <kbd>Ctrl</kbd> + <kbd>F</kbd> 搜索，按 <kbd>Ctrl</kbd> + <kbd>K</kbd> 查找功能。搜索通常需要登录，请在自己的电脑上通过「设置 → 账号与凭证」导入本人 Cookie。
2. **给收藏打分。** 点击卡片上的心形保存影片，在详情里给出个人评分、写下备注。下次可以直接筛出自己给过四星以上的影片。
3. **订阅新作。** 在「订阅追更」添加演员、系列或关键词，集中查看更新。需要系统提醒时，打开「设置 → 订阅与推送」启用 Windows 通知。

<details>
<summary><strong>查看更多界面</strong> · 个人评分与订阅提醒</summary>

![影片详情、个人评分和同系列推荐](https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/detail.webp)

![订阅追更与新片提醒](https://raw.githubusercontent.com/calmaria-cloud/javdb-desktop/v1.0.0/docs/images/subscriptions.webp)

</details>

## 片库和备份

- 在「设置 → 下载与自动化」连接 qBittorrent 或 aria2，管理任务、海报和 NFO 文件。
- 在「设置 → 备份与帮助」把收藏、评分、订阅和本地资料纠错保存为加密快照，支持本地、WebDAV 和 SSH。登录凭据需另行配置，恢复前请先备份当前数据。

[使用指南](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md) · [常见问题](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md#常见问题) · [反馈问题](https://github.com/calmaria-cloud/javdb-desktop/issues/new/choose) · [返回项目首页](https://github.com/calmaria-cloud/javdb-desktop)

JavDB Desktop 是非官方客户端，与 JavDB 官方无隶属或合作关系。请遵守当地法律及相关服务条款。
