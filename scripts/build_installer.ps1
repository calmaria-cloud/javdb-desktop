# 构建 Release + 发行压缩包 + NSIS 安装包 + 本地更新清单（manifest.json）
param(
    [string]$Version = "1.0.0",
    [string]$UpdateBaseUrl = "",   # 若填写，例如 https://example.com/javdb/，则生成可线上使用的 manifest.json（含 sha256）
    [switch]$NoSign                # 传 -NoSign 可跳过内部 exe 代码签名（默认签名，确保安装包内部 exe 与 zip 内 exe 均带签名）
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$vcvars = "E:\VSBT\VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $found = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find "VC\Auxiliary\Build\vcvars64.bat" | Select-Object -First 1
        if ($found) { $vcvars = $found }
    }
}
if (-not (Test-Path $vcvars)) { throw "找不到 vcvars64.bat（请安装 Visual Studio C++ 工具链或通过 vswhere 可发现）" }
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA "javdb-target"
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"

Write-Host "==> 编译 release（$Version）…" -ForegroundColor Cyan
$cargoCommand = ('"' + $vcvars + '" >nul 2>&1 && set "PATH=' + $cargoBin + ';%PATH%" && set "CARGO_TARGET_DIR=' + $env:CARGO_TARGET_DIR + '" && cargo build --release')
cmd.exe /d /s /c $cargoCommand
if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败" }

$releaseExe = Join-Path $env:CARGO_TARGET_DIR "release\javdb-desktop.exe"
if (-not $NoSign) {
    Write-Host "==> 先给内部 release exe 签名（确保 zip 与 NSIS 内嵌 exe 均带签名）…" -ForegroundColor Cyan
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\sign_and_verify.ps1" -CreateSelfSigned -ExePath $releaseExe -Version $Version
    if ($LASTEXITCODE -ne 0) { throw "内部 release exe 签名失败" }
}
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$mainDistExe = Join-Path $dist "javdb-desktop.exe"
$locked = $false
if (Test-Path -LiteralPath $mainDistExe) {
    try {
        $fs = [System.IO.File]::Open($mainDistExe, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $fs.Close()
    } catch {
        $locked = $true
    }
}
if ($locked) {
    Write-Warning "dist\javdb-desktop.exe 正被运行中的实例占用（不强行结束用户进程），本次改用版本号文件名打包"
    $releaseExe = Join-Path $dist "javdb-desktop-v$Version.exe"
    Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\javdb-desktop.exe") $releaseExe -Force
} else {
    Copy-Item $releaseExe $mainDistExe -Force
}
Copy-Item (Join-Path $root "README.md") (Join-Path $dist "README.md") -Force

# 1) zip 便携包
$zipName = "javdb-desktop-v$Version-win64.zip"
$zipPath = Join-Path $dist $zipName
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
$stage = Join-Path $env:TEMP "javdb_pkg_$Version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item $releaseExe (Join-Path $stage "javdb-desktop.exe")
Copy-Item (Join-Path $root "README.md") (Join-Path $stage "README.md")
if (Test-Path (Join-Path $root "LICENSE")) { Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE") }
if (Test-Path (Join-Path $root "CHANGELOG.md")) { Copy-Item (Join-Path $root "CHANGELOG.md") (Join-Path $stage "CHANGELOG.md") }
if (Test-Path (Join-Path $root "THIRD_PARTY_NOTICES.txt")) { Copy-Item (Join-Path $root "THIRD_PARTY_NOTICES.txt") (Join-Path $stage "THIRD_PARTY_NOTICES.txt") }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath -CompressionLevel Optimal
Write-Host "已生成便携包：$zipPath"

# 2) NSIS 安装包
$makensis = "C:\Program Files (x86)\NSIS\makensis.exe"
if (-not (Test-Path $makensis)) { $makensis = "C:\Program Files\NSIS\makensis.exe" }
if (Test-Path $makensis) {
    $setupName = "javdb-desktop-v$Version-setup.exe"
    $setupPath = Join-Path $dist $setupName
    & $makensis /V2 /DVERSION=$Version /DINSTALL_EXE="$releaseExe" /DINSTALL_README="$root\README.md" /DINSTALL_LICENSE="$root\LICENSE" /DINSTALL_THIRD_PARTY="$root\THIRD_PARTY_NOTICES.txt" /DOUT_EXE="$setupPath" "$root\installer.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS 打包失败" }
    if (-not $NoSign) {
        Write-Host "==> 给安装程序本体签名（与内置 exe 使用同一证书）…" -ForegroundColor Cyan
        $pfx = Join-Path $root "javdb-dev-codesign.pfx"
        if (-not (Test-Path $pfx)) { throw "找不到内部代码签名 PFX：$pfx" }
        powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\sign_and_verify.ps1" `
            -PfxPath $pfx -PfxPassword "javdb_dev_sign" -SignInstaller -Version $Version -ExePath $releaseExe
        if ($LASTEXITCODE -ne 0) { throw "安装程序签名失败" }
    }
    Write-Host "已生成安装包：$setupPath"
} else {
    Write-Warning "未安装 NSIS（winget install NSIS.NSIS），跳过安装包构建"
}

# 3) manifest.json（供客户端「检查更新」使用）
$hash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
$baseUrl = if ($UpdateBaseUrl) { $UpdateBaseUrl.TrimEnd([char]0x2f) } else { "" }
$url = if ($baseUrl) { $baseUrl + "/" + $zipName } else { "" }
$manifest = [ordered]@{
    version = $Version
    url     = $url
    sha256  = $hash
    notes   = "JavDB Desktop v$Version"
}
$manifestPath = Join-Path $dist "manifest.json"
$manifest | ConvertTo-Json | Set-Content $manifestPath -Encoding UTF8
$signer = Join-Path $PSScriptRoot "update_signer.py"
if ($url) {
    Write-Host "==> 使用现有发布私钥签署 manifest（包含 sig 与 sig_v2）…" -ForegroundColor Cyan
    python $signer --sign-file $manifestPath
    if ($LASTEXITCODE -ne 0) { throw "manifest 签名失败。请恢复与客户端内置公钥匹配的发布私钥" }
} else {
    Write-Warning "未提供 UpdateBaseUrl，manifest 未签名且不能用于正式更新发布"
}
Write-Host "manifest.json 已生成（sha256=$hash）。"

# 4) SHA-256 校验文件（同时保留通用文件名和版本化文件名）
$sumLines = @()
$sumLines += "$((Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower())  $zipName"
if (Test-Path $setupPath) {
    $sumLines += "$((Get-FileHash $setupPath -Algorithm SHA256).Hash.ToLower())  $setupName"
}
$sumLines += "$((Get-FileHash $manifestPath -Algorithm SHA256).Hash.ToLower())  manifest.json"
$sumText = ($sumLines -join [Environment]::NewLine) + [Environment]::NewLine
[System.IO.File]::WriteAllText((Join-Path $dist "SHA256SUMS.txt"), $sumText, [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $dist "SHA256SUMS-v$Version.txt"), $sumText, [System.Text.UTF8Encoding]::new($false))
Write-Host "SHA256SUMS.txt 与 SHA256SUMS-v$Version.txt 已生成。"

