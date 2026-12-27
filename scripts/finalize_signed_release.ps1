# Final release pipeline: build -> sign exe & installer -> repack zip from signed exe -> manifest sha256 -> upload to VPS -> verify live
# 加 -SkipUpload 可只生成并签名本地正式产物（用于发布前隔离实机验收），验收通过后再去掉 -SkipUpload 正式推送。
param([switch]$SkipUpload, [string]$Version = "1.0.0")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# 1. Build release + installer + initial zip
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\build_installer.ps1" -Version $Version
if ($LASTEXITCODE -ne 0) { throw "build failed" }

# 2. Sign exe and installer
$signArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "$PSScriptRoot\sign_and_verify.ps1", "-CreateSelfSigned", "-SignInstaller", "-Version", $Version)
$verExeCand = Join-Path $root "dist\javdb-desktop-v$Version.exe"
if (Test-Path $verExeCand) { $signArgs += @("-ExePath", $verExeCand) }
powershell.exe @signArgs
if ($LASTEXITCODE -ne 0) { throw "sign failed" }

# 3. Repack zip from signed exe (so zip contains signed binary)
$versionedExe = Join-Path $root "dist\javdb-desktop-v$Version.exe"
$exe = if (Test-Path $versionedExe) { $versionedExe } else { Join-Path $root "dist\javdb-desktop.exe" }
$mainExe = Join-Path $root "dist\javdb-desktop.exe"
$isMainLocked = $true
try {
    $fs = [System.IO.File]::Open($mainExe, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    $fs.Close()
    $isMainLocked = $false
} catch { }
if (-not $isMainLocked -and (Test-Path $versionedExe)) {
    Copy-Item $versionedExe $mainExe -Force
    $exe = $mainExe
}
$zip = Join-Path $root "dist\javdb-desktop-v$Version-win64.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
$stage = Join-Path $env:TEMP "javdb_signed_stage_$Version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item $exe (Join-Path $stage "javdb-desktop.exe")
Copy-Item (Join-Path $root "README.md") (Join-Path $stage "README.md")
Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE") -ErrorAction SilentlyContinue
Copy-Item (Join-Path $root "CHANGELOG.md") (Join-Path $stage "CHANGELOG.md") -ErrorAction SilentlyContinue
Copy-Item (Join-Path $root "THIRD_PARTY_NOTICES.txt") (Join-Path $stage "THIRD_PARTY_NOTICES.txt") -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal

# 4. Manifest with correct URL and sha256 of signed zip
$sha = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
$m = [ordered]@{
    version = $Version
    url     = "https://192.227.215.168:8447/javdb-desktop-v$Version-win64.zip"
    sha256  = $sha
    notes   = "JavDB Desktop v$Version 正式版：浏览搜索、磁力工具箱、下载与订阅、本地资料库、加密备份、WebDAV 同步与安全加固"
}
$manifestPath = Join-Path $root "dist\manifest.json"
[System.IO.File]::WriteAllText($manifestPath, ($m | ConvertTo-Json), [System.Text.UTF8Encoding]::new($false))

# 使用本机离线 Ed25519 私钥给 manifest 签名（防 VPS 被入侵后篡改安装包）
$pySigner = Join-Path $PSScriptRoot "update_signer.py"
python $pySigner --sign-file (Join-Path $root "dist\manifest.json")
if ($LASTEXITCODE -ne 0) { throw "Ed25519 签名失败（请确认本机存在 ~/.javdb_keys/update_ed25519_secret.hex）" }

# 4.5 SHA256SUMS 校验文件
$setup = Join-Path $root "dist\javdb-desktop-v$Version-setup.exe"
$setupSha = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$sumsText = "$setupSha  javdb-desktop-v$Version-setup.exe`r`n$sha  javdb-desktop-v$Version-win64.zip`r`n"
$sumsPath = Join-Path $root "dist\SHA256SUMS.txt"
[System.IO.File]::WriteAllText($sumsPath, $sumsText, [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $root "dist\SHA256SUMS-v$Version.txt"), $sumsText, [System.Text.UTF8Encoding]::new($false))

# 5. Upload to VPS
if (-not $SkipUpload) {
    $prevEAP = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & 'C:\Windows\System32\OpenSSH\scp.exe' -o BatchMode=yes $zip $setup $manifestPath $sumsPath "your-ssh-host:/var/www/javdb-update/" 2>&1
    $scpCode = $LASTEXITCODE
    $ErrorActionPreference = $prevEAP
    if ($scpCode -ne 0) { throw "scp upload failed ($scpCode)" }

    # 6. Verify remote manifest sha256 matches local zip sha256
    $remoteManifest = & curl.exe -sS --max-time 20 "https://192.227.215.168:8447/manifest.json"
    Write-Host "Remote manifest: $remoteManifest"
    $rm = $remoteManifest | ConvertFrom-Json
    if ($rm.sha256 -ne $sha) { throw "Remote manifest sha256 mismatch!" }
} else {
    Write-Host "SkipUpload 模式：已生成全部签名产物与 manifest，未上传到 VPS。"
}

# Remove local PFX artifact
$pf = Join-Path $root "javdb-dev-codesign.pfx"
if (Test-Path $pf) { Remove-Item $pf -Force }
Write-Host "SIGNED RELEASE PUBLISHED OK. exe SHA256 = $((Get-FileHash $exe -Algorithm SHA256).Hash), zip SHA256 = $sha"
