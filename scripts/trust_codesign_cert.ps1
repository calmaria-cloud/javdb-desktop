# 将本机自签名代码签名证书（CN=JavDB Desktop Dev）导入「当前用户受信任的根证书颁发机构」与「受信任发布者」
# 用途：消除 signtool 链不受信任 / UnknownError 状态；SmartScreen 首次蓝色拦截是否免除仍取决于微软声誉机制，但本机证书校验会变为 Valid。
# 可随时用 -Remove 参数撤销导入。
param([switch]$Remove)

$ErrorActionPreference = "Stop"
$thumbFile = Join-Path $env:TEMP "javdb_dev_cert_thumb.txt"
if ($Remove) {
    $certs = Get-ChildItem Cert:\CurrentUser\Root, Cert:\CurrentUser\TrustedPublisher -ErrorAction SilentlyContinue |
        Where-Object { $_.Subject -eq "CN=JavDB Desktop Dev" }
    foreach ($c in $certs) {
        Remove-Item -Path $c.PSPath -Force
        Write-Host "已移除受信任证书：$($c.Thumbprint)"
    }
    exit 0
}

$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq "CN=JavDB Desktop Dev" } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=JavDB Desktop Dev" -CertStoreLocation "Cert:\CurrentUser\My" -NotAfter (Get-Date).AddYears(3)
    Write-Host "已新建代码签名证书：$($cert.Thumbprint)"
}

$tmpCER = Join-Path $env:TEMP "javdb_dev_codesign.cer"
Export-Certificate -Cert $cert -FilePath $tmpCER -Force | Out-Null

Write-Host "注意：导入根证书时 Windows 会弹出系统的「安全警告」确认框，请点击「是」才会生效（这是 Windows 的安全保护，无法静默跳过）。"
foreach ($store in @("Cert:\CurrentUser\TrustedPublisher", "Cert:\CurrentUser\Root")) {
    $exists = Get-ChildItem $store | Where-Object { $_.Thumbprint -eq $cert.Thumbprint }
    if (-not $exists) {
        try {
            Import-Certificate -FilePath $tmpCER -CertStoreLocation $store -ErrorAction Stop | Out-Null
            Write-Host "已导入到 $store"
        } catch {
            Write-Warning "导入 $store 被取消或超时（未点系统确认框「是」）：$($_.Exception.Message)"
        }
    } else {
        Write-Host "已存在于 $store，无需重复导入"
    }
}
Remove-Item $tmpCER -Force -ErrorAction SilentlyContinue

$exe = Join-Path (Split-Path -Parent $PSScriptRoot) "dist\javdb-desktop.exe"
if (Test-Path $exe) {
    $s = Get-AuthenticodeSignature $exe
    Write-Host ("当前 exe 签名状态：{0}（Signer={1}）" -f $s.Status, $s.SignerCertificate.Subject)
}
