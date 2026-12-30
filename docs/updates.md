# 客户端更新与发布核对

正式版以 [GitHub Releases](https://github.com/calmaria-cloud/javdb-desktop/releases/latest) 为准。客户端只有在确认清单签名有效且版本严格高于本机版本时才提供下载。用户再确认一次才会替换程序。

## 旧版兼容

首发 v1.0.0 沿用原更新服务器，公开的首版清单签名还覆盖该服务器的 ZIP 地址。保留这批文件和地址。历史版曾发放至 v1.1.1，下一次公开版本请选高于 v1.1.1 且未使用过的版本号。不要覆盖旧标签或要求用户降级。

本次源码修改将默认清单设为 GitHub 的 `releases/latest/download/manifest.json`。读取配置时会将旧默认地址替换一次，其他自定义地址保留。下次正常保存设置时记录迁移结果。构建时仍可通过 `JAVDB_DEFAULT_UPDATE_URL` 自定义本地试用版更新地址。

## 本地准备

在工程目录用 PowerShell 执行。需要 Rust MSVC、Windows SDK、NSIS 和安装了 cryptography 的 Python。打包流程只创建本地文件。旧的 `publish_update.ps1` 已停用。

```powershell
.\scripts\test_release_preflight.ps1
python -m unittest scripts.test_update_signer scripts.test_verify_update_release
.\scripts\cargo-msvc.ps1 test --locked --offline --all-targets
.\scripts\build_installer.ps1 -NoSign
```

未签名的本地试用包放在 `dist\local-v版本号-唯一编号`，仅供本机测试。每次构建均使用新目录。不能从旧的 `dist` 根目录挑选同名文件混用。

准备正式候选时先统一 Cargo.toml、Cargo.lock、安装器默认版本、下载链接和更新说明。确认目标版本高于所有已发放版本。以下命令只检查构建计划，不读取证书或签名私钥。

```powershell
.\scripts\finalize_signed_release.ps1 -CheckOnly
```

签名候选由 `finalize_signed_release.ps1` 在本机生成。用 `-CertificateThumbprint` 指定系统中已安装的代码签名证书，另需与客户端公钥匹配的原更新签名私钥。两者用途不同。不要将私钥、证书文件或密码放入仓库。脚本先签主程序，再制作 ZIP 和安装包，签署安装包及清单，最后生成校验文件。清单使用本次 GitHub 标签下的固定 ZIP 地址。签名后不再重打包。

## 发布时复用同一组文件

1. 验收 `dist\candidate-v版本号-唯一编号` 中的 ZIP、安装包、清单和两份校验文件。确认已保存回退所需的原文件。示例中的 `$folder` 表示这个候选目录。
2. 经确认后，将同一组文件作为 GitHub 正式发布附件。使用 `--online github` 核对已成为最新正式版的附件。预发布版不会出现在 latest 入口。
3. 兼容服务器仅同步已核对的文件。先在公开目录外备份并校验原文件，上传到临时目录后再次核对。先替换版本化的 ZIP、安装包和校验文件，最后原子替换 `manifest.json`。原文件已发生意外变化时停止操作。无需改动网站配置或防火墙。
4. 使用 `--online both` 从两个入口重新下载并校验。两边都应通过。若失败，暂停分发并核对差异，必要时恢复上一次已确认正确的文件。已安装新版的用户需要版本号更高的修复包。

```powershell
python scripts/verify_update_release.py "$folder"
python scripts/verify_update_release.py "$folder" --online github
python scripts/verify_update_release.py "$folder" --online both
.\scripts\cargo-msvc.ps1 test --locked --test update_live -- --ignored
.\scripts\cargo-msvc.ps1 test --locked --test supply_chain_live -- --ignored --exact tampered_manifest_rejected_by_embedded_pubkey
```

第一条只做本地检查。在线核对逐个比对 ZIP、安装包、更新清单和 `SHA256SUMS.txt`。上述 Rust 测试核对真实清单签名、版本比较和篡改拒绝逻辑。若存在更高版本，暂存测试会在独立临时目录下载并解压，不会应用更新。不要批量执行所有被忽略的测试，部分其他测试会操作外部服务。
