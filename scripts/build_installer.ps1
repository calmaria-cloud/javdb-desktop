# 本地试用包默认不签名。正式候选由 finalize_signed_release.ps1 调用此脚本一次生成。
[CmdletBinding()]
param(
    [string]$Version,
    [string]$UpdateBaseUrl,
    [switch]$NoSign,
    [switch]$ReleaseCandidate,
    [string]$CertificateThumbprint,
    [switch]$CheckOnly
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

function Get-DesktopReleasePlan {
    param([string[]]$CargoLines, [string]$RequestedVersion, [string]$BaseUrl, [switch]$Candidate, [switch]$Unsigned)

    # 只读取 [package] 的版本，不能把依赖项版本或命令行版本写进更新清单。
    $inPackage = $false
    $cargoVersion = ""
    foreach ($line in $CargoLines) {
        if ($line -match '^\s*\[') { $inPackage = $line -match '^\s*\[package\]\s*(?:#.*)?$' }
        if ($inPackage -and $line -match '^\s*version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"\s*(?:#.*)?$') {
            $cargoVersion = $Matches[1]
            break
        }
    }
    if (-not $cargoVersion -or ([version]$cargoVersion).ToString() -cne $cargoVersion) {
        throw "无法确认 Cargo.toml 的三段式正式版本号。"
    }
    if ($RequestedVersion -and $RequestedVersion -cne $cargoVersion) {
        throw "版本不一致。Cargo.toml 为 $cargoVersion，打包参数为 $RequestedVersion。"
    }
    $expectedBase = "https://github.com/calmaria-cloud/javdb-desktop/releases/download/v$cargoVersion"
    if ($BaseUrl) {
        # 兼容旧参数，但不能为旧服务器或其他版本签署正式更新。
        if ($BaseUrl.TrimEnd('/') -cne $expectedBase) { throw "更新地址必须为 $expectedBase/" }
        $Candidate = $true
    }
    if ($Candidate -and $Unsigned) { throw "正式候选不能跳过签名。" }
    if ($Candidate -and [version]$cargoVersion -le [version]"1.1.1") {
        throw "历史更新源已发放 v1.1.1。正式候选版本号必须高于 1.1.1。"
    }
    return [pscustomobject]@{
        Version = $cargoVersion
        Candidate = [bool]$Candidate
        CandidateUrl = "$expectedBase/javdb-desktop-v$cargoVersion-win64.zip"
    }
}

$cargoLines = Get-Content -LiteralPath (Join-Path $root "Cargo.toml") -Encoding UTF8
$plan = Get-DesktopReleasePlan $cargoLines $Version $UpdateBaseUrl -Candidate:$ReleaseCandidate -Unsigned:$NoSign
$Version = $plan.Version
$ReleaseCandidate = $plan.Candidate
$zipName = "javdb-desktop-v$Version-win64.zip"
$setupName = "javdb-desktop-v$Version-setup.exe"
if ($ReleaseCandidate) {
    if ($env:JAVDB_DEFAULT_UPDATE_URL -and $env:JAVDB_DEFAULT_UPDATE_URL -cne "https://github.com/calmaria-cloud/javdb-desktop/releases/latest/download/manifest.json") {
        throw "正式候选不能覆盖 GitHub 默认更新源。"
    }
} elseif ($CertificateThumbprint) {
    throw "仅正式候选需要签名证书。"
}

# 无副作用的检查入口，不编译、不读证书和私钥、不写入文件。
if ($CheckOnly) { return $plan }

function Set-PackageSignature([string]$Path, $Certificate) {
    $signature = Set-AuthenticodeSignature -LiteralPath $Path -Certificate $Certificate -HashAlgorithm SHA256
    if ($signature.SignerCertificate.Thumbprint -ne $Certificate.Thumbprint -or $signature.Status -in @("HashMismatch", "NotSigned")) {
        throw "签名校验失败。$Path"
    }
    if ($signature.Status -ne "Valid") { Write-Warning "Windows 未确认签名信任链。$Path ($($signature.Status))" }
}

$makensis = "C:\Program Files (x86)\NSIS\makensis.exe"
if (-not (Test-Path -LiteralPath $makensis)) { $makensis = "C:\Program Files\NSIS\makensis.exe" }
$hasNsis = Test-Path -LiteralPath $makensis -PathType Leaf
if ($ReleaseCandidate) {
    if (-not $hasNsis) { throw "生成正式候选需要 NSIS。" }
    # 在系统证书存储中签名，不创建、更换或导出签名证书。
    $certs = @(Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object {
        if ($CertificateThumbprint) { $_.Thumbprint -eq $CertificateThumbprint }
        else { $_.Subject -eq "CN=JavDB Desktop Dev" }
    })
    if ($certs.Count -ne 1) { throw "找不到唯一的代码签名证书。请用 -CertificateThumbprint 指定已安装的证书。" }
    $cert = $certs[0]
}

# 复用项目的 MSVC 入口。签名只改动本次新建目录中的副本，保留 Cargo 输出。
$target = "x86_64-pc-windows-msvc"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\cargo-msvc.ps1" build --release --locked --bin javdb-desktop --target $target
if ($LASTEXITCODE -ne 0) { throw "Cargo 编译失败。" }
$builtExe = Join-Path $env:LOCALAPPDATA "javdb-target\$target\release\javdb-desktop.exe"
if ((Get-Item -LiteralPath $builtExe).VersionInfo.ProductVersion -cne $Version) { throw "编译产物版本与 Cargo.toml 不一致。" }

$kind = if ($ReleaseCandidate) { "candidate" } else { "local" }
$id = [guid]::NewGuid().ToString("N")
$stage = Join-Path $root "dist\payload-v$Version-$id"
$dist = Join-Path $root "dist\$kind-v$Version-$id"
New-Item -ItemType Directory -Path $stage, $dist | Out-Null
$exe = Join-Path $stage "javdb-desktop.exe"
Copy-Item -LiteralPath $builtExe -Destination $exe
if ($ReleaseCandidate) { Set-PackageSignature $exe $cert }
foreach ($file in @("README.md", "LICENSE", "CHANGELOG.md", "THIRD_PARTY_NOTICES.txt")) {
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $stage
}
$zipPath = Join-Path $dist $zipName
Compress-Archive -LiteralPath (Get-ChildItem -LiteralPath $stage -File).FullName -DestinationPath $zipPath -CompressionLevel Optimal

if ($hasNsis) {
    $setupPath = Join-Path $dist $setupName
    & $makensis /V2 /DVERSION=$Version /DINSTALL_EXE="$exe" /DINSTALL_README="$stage\README.md" /DINSTALL_LICENSE="$stage\LICENSE" /DINSTALL_THIRD_PARTY="$stage\THIRD_PARTY_NOTICES.txt" /DOUT_EXE="$setupPath" "$root\installer.nsi"
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $setupPath -PathType Leaf)) { throw "NSIS 打包失败。" }
    if ($ReleaseCandidate) { Set-PackageSignature $setupPath $cert }
} else {
    Write-Warning "未安装 NSIS，仅生成本地便携包。"
}

$hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
$manifestPath = Join-Path $dist "manifest.json"
if ($ReleaseCandidate) {
    python "$PSScriptRoot\update_signer.py" --version $Version --url $plan.CandidateUrl --sha256 $hash --notes "JavDB Desktop v$Version" --out $manifestPath
    if ($LASTEXITCODE -ne 0) { throw "更新清单签名失败，本次文件不能发布。" }
} else {
    [ordered]@{ version = $Version; url = ""; sha256 = $hash; notes = "本地试用，未签名" } |
        ConvertTo-Json | Set-Content -LiteralPath $manifestPath -Encoding UTF8
    Write-Warning "本地试用包与清单未签名，不能发布。"
}

$sumLines = @("$hash  $zipName")
if ($hasNsis) { $sumLines += "$((Get-FileHash -LiteralPath $setupPath -Algorithm SHA256).Hash.ToLowerInvariant())  $setupName" }
$sumLines += "$((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant())  manifest.json"
$sumText = ($sumLines -join [Environment]::NewLine) + [Environment]::NewLine
foreach ($file in @("SHA256SUMS.txt", "SHA256SUMS-v$Version.txt")) {
    [System.IO.File]::WriteAllText((Join-Path $dist $file), $sumText, [System.Text.UTF8Encoding]::new($false))
}
if ($ReleaseCandidate) {
    python "$PSScriptRoot\verify_update_release.py" $dist
    if ($LASTEXITCODE -ne 0) { throw "签名或文件核对失败，本次文件不能发布。" }
}
Write-Host "本地打包完成，未上传。文件位于 $dist"
