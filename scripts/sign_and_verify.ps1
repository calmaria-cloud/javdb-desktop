# 代码签名脚本（支持 PFX 证书签名，或自动创建本地自签名证书用于内部分发消除部分启发式告警）
# 用法：
#   用 PFX：   powershell -File scripts\sign_and_verify.ps1 -PfxPath .\codesign.pfx -PfxPassword "密码"
#   自签名测试：powershell -File scripts\sign_and_verify.ps1 -CreateSelfSigned -SignInstaller
param(
    [string]$PfxPath = "",
    [string]$PfxPassword = "",
    [switch]$CreateSelfSigned,
    [switch]$SignInstaller,
    [string]$Version = "1.0.0",
    [string]$ExePath = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$signtool = "C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\signtool.exe"
if (-not (Test-Path $signtool)) {
    $found = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -like "*\x64\*" } | Select-Object -First 1
    if ($found) { $signtool = $found.FullName } else { throw "找不到 signtool.exe（需要安装 Windows SDK）" }
}
Write-Host "signtool: $signtool"

if ($CreateSelfSigned) {
    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq "CN=JavDB Desktop Dev" } | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=JavDB Desktop Dev" -CertStoreLocation "Cert:\CurrentUser\My" -NotAfter (Get-Date).AddYears(3)
        Write-Host "已创建自签名代码证书：$($cert.Thumbprint)"
    } else {
        Write-Host "复用已存在的自签名证书：$($cert.Thumbprint)"
    }
    $PfxPath = Join-Path $root "javdb-dev-codesign.pfx"
    if ([string]::IsNullOrEmpty($PfxPassword)) { $PfxPassword = "javdb_dev_sign" }
    $sec = ConvertTo-SecureString $PfxPassword -AsPlainText -Force
    Export-PfxCertificate -Cert $cert -FilePath $PfxPath -Password $sec -Force | Out-Null
    Write-Host "已导出 PFX：$PfxPath（密码：$PfxPassword，请妥善保管，切勿公开生产 PFX）"
}

if ([string]::IsNullOrEmpty($PfxPath) -or -not (Test-Path $PfxPath)) {
    throw "未提供有效的 PfxPath，或添加 -CreateSelfSigned 参数创建自签名证书"
}

$targets = @(if ($ExePath) { $ExePath } else { Join-Path $root "dist\javdb-desktop.exe" })
if ($SignInstaller) {
    $targets += Join-Path $root "dist\javdb-desktop-v$Version-setup.exe"
}

foreach ($t in $targets) {
    if (-not (Test-Path $t)) { Write-Warning "跳过不存在的文件：$t"; continue }
    Write-Host "==> 签名 $t"
    $prevEAP = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $out = & $signtool sign /f $PfxPath /p $PfxPassword /fd sha256 /td sha256 /tr http://timestamp.digicert.com $t 2>&1
        $code = $LASTEXITCODE
        if ($code -ne 0) {
            Write-Warning "带时间戳签名失败，尝试不带时间戳签名…"
            $out = & $signtool sign /f $PfxPath /p $PfxPassword /fd sha256 $t 2>&1
            $code = $LASTEXITCODE
        }
        Write-Host ($out | Out-String)
        if ($code -ne 0) { throw "signtool 签名失败：$t" }
        $vout = & $signtool verify /pa $t 2>$null
        $vcode = $LASTEXITCODE
        if ($vcode -eq 0) { Write-Host "signtool verify /pa 通过" } else { Write-Host "（自签名证书未导入根信任时链验证提示不受信任属预期）" }
    } finally {
        $ErrorActionPreference = $prevEAP
    }
    $sig = Get-AuthenticodeSignature $t
    if ($null -eq $sig.SignerCertificate) {
        throw "签名块未写入：$t"
    }
    Write-Host ("签名者 Subject: {0}  Thumbprint: {1}  Status(未导入根信任时为 UnknownError 属正常): {2}" -f $sig.SignerCertificate.Subject, $sig.SignerCertificate.Thumbprint, $sig.Status)
}
