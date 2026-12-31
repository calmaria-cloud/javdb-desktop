<div align="center">
  <img src="assets/icon.png" alt="" width="64" height="64">
  <h1>JavDB Desktop</h1>
  <p><strong>搜影片、追新作、整理本地片库，一个 Windows 窗口就够了。</strong></p>
  <p>非官方 JavDB 桌面客户端 · Windows x64 · Rust + egui · <a href="README.en.md">English</a></p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/calmaria-cloud/javdb-desktop?style=flat&amp;label=Release&amp;color=995306&amp;labelColor=252B3A"></a>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases"><img alt="全部发布附件下载次数" src="https://img.shields.io/github/downloads/calmaria-cloud/javdb-desktop/total?style=flat&amp;label=Downloads&amp;color=186B71&amp;labelColor=252B3A"></a>
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-3F5276?style=flat&amp;labelColor=252B3A"></a>
  </p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/javdb-desktop-v1.1.2-setup.exe"><img src="docs/images/installer.png" alt="下载 Windows x64 安装版 EXE" width="151" height="44"></a>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/javdb-desktop-v1.1.2-win64.zip"><img src="docs/images/portable.png" alt="下载 Windows x64 便携版 ZIP" width="135" height="44"></a>
  </p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/tag/v1.1.2">发行说明</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/SHA256SUMS.txt">校验文件</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md">使用指南</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/issues">问题反馈</a>
  </p>
</div>

<picture>
  <source media="(max-width: 540px) and (prefers-color-scheme: dark)" srcset="docs/images/compact-dark.webp">
  <source media="(max-width: 540px)" srcset="docs/images/compact-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.webp">
  <img alt="JavDB Desktop 首页，左侧切换榜单，顶部搜索，中间展示封面、评分与收藏状态" src="docs/images/home-light.webp" width="100%">
</picture>

<sub>使用 v1.0.0 真实界面离线渲染。演示封面、片名和评分均为虚构，窄屏展示桌面界面的局部。</sub>

## 第一次使用

1. **选一个版本。** 日常使用推荐 [安装版 EXE](https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/javdb-desktop-v1.1.2-setup.exe)，带开始菜单和卸载程序。想先试用可选 [便携版 ZIP](https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/javdb-desktop-v1.1.2-win64.zip)，完整解压后运行 `javdb-desktop.exe`。
2. **先逛首页。** 首次启动可以跳过登录，直接看推荐和排行榜。搜索通常需要登录，请在自己的电脑上打开「设置 → 账号与凭证」导入本人的 Cookie。
3. **收下第一部影片。** 点击封面右上角的心形加入本地收藏。在详情页给出个人评分，以后就能在收藏里筛出自己打过高分的影片。

> **运行前请核对文件。** v1.1.2 的安装程序和主程序使用自签名证书，Windows 默认不信任该证书，可能出现 SmartScreen 提示。请先[核对 SHA-256](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md#下载与校验)。来源存疑或校验不符时请停止运行。

## 从搜索到片库

| 想做什么 | 在哪里操作 |
| --- | --- |
| 找一部影片 | 按 <kbd>Ctrl</kbd> + <kbd>F</kbd> 搜索片名、番号或演员，或粘贴影片链接直达详情。 |
| 追踪新作 | 在「订阅追更」添加演员、系列或关键词，集中查看新片提醒，也可以开启 Windows 通知。 |
| 整理片库 | 用本地全文检索找回记录，修正标题和标签，写下私人备注。修改不会提交给站点。 |
| 管理下载 | 连接 qBittorrent 或 aria2，查看任务进度，按需生成 NFO 和海报。 |
| 换电脑 | 把收藏、评分和订阅导出为加密快照，保存在本地、WebDAV 或 SSH 服务器上。登录凭据需重新配置。 |

<details>
<summary><strong>查看影片详情和订阅提醒</strong> · 深海蓝调</summary>

详情页将个人评分和站点评分分开显示。订阅有更新时，点击「打开详情」就能查看新作。

![影片详情、个人评分与同系列推荐](docs/images/detail.webp)

![按关键词订阅，在新片提醒中打开详情或标为已读](docs/images/subscriptions.webp)

</details>

<details>
<summary><strong>查看命令面板和主题设置</strong> · 曜石琥珀与云母浅色</summary>

按 <kbd>Ctrl</kbd> + <kbd>K</kbd> 搜索功能或跳转页面。可在「设置 → 外观与系统」切换三套主题，或选择跟随系统。

![键盘操作的命令面板](docs/images/palette.webp)

![云母浅色下的主题和字号设置](docs/images/themes.webp)

</details>

<details>
<summary><strong>查看加密备份设置</strong> · 本地、WebDAV 与 SSH</summary>

在「设置 → 备份与帮助」设置独立的备份密码。换机前先确认快照已上传，恢复前请另存当前数据。

![加密备份、SSH 与 WebDAV 设置](docs/images/backup.webp)

</details>

## 使用与反馈

[安装和常见问题](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md) · [备份与恢复](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md#备份与恢复) · [从源码构建](https://github.com/calmaria-cloud/javdb-desktop/blob/main/docs/guide.md#从源码构建) · [更新记录](CHANGELOG.md)

遇到问题可以[提交 Issue](https://github.com/calmaria-cloud/javdb-desktop/issues/new/choose)，请附上版本、复现步骤和预期结果，隐去账号、Cookie 和个人记录。觉得好用，欢迎点一下仓库右上角的 **Star**。

JavDB Desktop 是独立开发的第三方客户端，与 JavDB 官方无隶属或合作关系。请遵守当地法律及相关服务条款。项目采用 [MIT 许可](LICENSE)，感谢 [javdb-cli](https://github.com/FlanChanXwO/javdb-cli) 和 [JHS](https://github.com/Teamper/JHS)，详见[第三方声明](THIRD_PARTY_NOTICES.txt)。
