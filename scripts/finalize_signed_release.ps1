# 只生成本地候选文件。保留旧的 -SkipUpload 参数，所有调用均不上传。
[CmdletBinding()]
param(
    [switch]$SkipUpload,
    [string]$Version,
    [string]$CertificateThumbprint,
    [switch]$CheckOnly
)

$ErrorActionPreference = "Stop"
& (Join-Path $PSScriptRoot "build_installer.ps1") -ReleaseCandidate -Version $Version -CertificateThumbprint $CertificateThumbprint -CheckOnly:$CheckOnly
