<div align="center">
  <img src="assets/icon.png" alt="" width="64" height="64">
  <h1>JavDB Desktop</h1>
  <p><strong>Search for titles, follow new releases, and organize your local media library.</strong></p>
  <p>Unofficial Windows x64 client · Rust + egui · Chinese interface · <a href="README.md">简体中文</a></p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/tag/v1.0.0"><img alt="Latest release" src="https://img.shields.io/github/v/release/calmaria-cloud/javdb-desktop?style=flat&amp;label=Release&amp;color=995306&amp;labelColor=252B3A"></a>
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-3F5276?style=flat&amp;labelColor=252B3A"></a>
  </p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-setup.exe"><strong>Download installer</strong> (EXE, 5.44 MiB)</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/javdb-desktop-v1.0.0-win64.zip"><strong>Portable build</strong> (ZIP, 7.20 MiB)</a>
  </p>
  <p>
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/SHA256SUMS.txt">SHA-256 checksums</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/releases/tag/v1.0.0">Release notes</a> ·
    <a href="https://github.com/calmaria-cloud/javdb-desktop/issues/new/choose">Report an issue</a>
  </p>
</div>

<picture>
  <source media="(max-width: 540px) and (prefers-color-scheme: dark)" srcset="docs/images/compact-dark.webp">
  <source media="(max-width: 540px)" srcset="docs/images/compact-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.webp">
  <img alt="JavDB Desktop home screen with search, rankings, ratings, and favorites" src="docs/images/home-light.webp" width="100%">
</picture>

<sub>Rendered offline using the v1.0.0 interface with fictional titles, artwork, and ratings. Narrow screens show a cropped view of the desktop app.</sub>

## Get started

1. **Verify your download.** Run one of the following commands in PowerShell from your download directory. Compare all 64 characters of the hash against the matching filename in [SHA256SUMS.txt](https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.0.0/SHA256SUMS.txt).
2. **Open the app.** The installer runs for the current Windows user. For the portable build, extract the full ZIP and run `javdb-desktop.exe`. Both builds save user data under `%APPDATA%\JavDBDesktop`.
3. **Explore the home page and charts as a guest.** Search usually requires an account. On a trusted computer, use Settings → Account and credentials (设置 → 账号与凭证) to import your own session cookie. Keep cookies and other credentials private.

```powershell
Get-FileHash .\javdb-desktop-v1.0.0-setup.exe -Algorithm SHA256
Get-FileHash .\javdb-desktop-v1.0.0-win64.zip -Algorithm SHA256
```

> The installer and application use a self-signed certificate, `CN=JavDB Desktop Dev`. Windows does not trust it by default and SmartScreen may display a warning. A matching checksum verifies the file against the published digest. It cannot establish the publisher’s identity. Stop if the source is uncertain or the checksum differs.

## What you can do

| Task | How it works |
| --- | --- |
| Find a title | Press `Ctrl + F` to search by title, code, or actor. Use `Ctrl + K` to open the command palette. |
| Rate your favorites | Click the heart on a card. Give it a personal rating from one to five stars, then filter your collection by that rating. Your notes and corrections stay local unless you back them up. |
| Follow new releases | Add an actor, series, studio, tag, or keyword under 订阅追更. Enable Windows notifications in 设置 → 订阅与推送. |
| Manage your library | Search local records, edit metadata, and connect to qBittorrent or aria2 in 设置 → 下载与自动化. |
| Move to another computer | In 设置 → 备份与帮助, create an encrypted snapshot with a separate password of at least eight characters. Save it locally, to WebDAV, or over SSH. |

Snapshots include favorites, personal ratings, subscriptions, history, and local corrections. Keep your media files separately and sign in again on the new machine. Restoring a snapshot overwrites corresponding local records, so save a copy of the current data first.

<details>
<summary><strong>See personal ratings and subscription alerts</strong></summary>

![Title details, personal star rating, and related items](docs/images/detail.webp)

![Subscription alerts and actions for each new title](docs/images/subscriptions.webp)

</details>

## Build from source

On Windows x64, install the stable Rust MSVC toolchain, Visual Studio Build Tools with Desktop development with C++, and the Windows SDK. In an x64 developer shell, run the following.

```powershell
git clone --branch v1.0.0 --depth 1 https://github.com/calmaria-cloud/javdb-desktop.git
cd javdb-desktop
cargo build --release --locked
```

The default output is `target\release\javdb-desktop.exe`. This command builds the application without the release signature or installer.

## Feedback and license

[Open an issue](https://github.com/calmaria-cloud/javdb-desktop/issues/new/choose) with the version and steps to reproduce. Remove account details, cookies, tokens, file paths, and personal history before sharing screenshots or logs.

JavDB Desktop is an independent third-party project with no affiliation to JavDB. Follow applicable laws and service terms. See the [MIT license](LICENSE) and [third-party notices](THIRD_PARTY_NOTICES.txt).
