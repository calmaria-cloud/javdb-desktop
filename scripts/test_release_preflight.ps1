# 无网络、无写入的发布预检测试。仅执行 -CheckOnly 和内存中的版本判断。
$ErrorActionPreference = "Stop"

function Assert-ReleaseRejected([scriptblock]$Action, [string]$Message) {
    try { & $Action | Out-Null }
    catch {
        if ($_.Exception.Message.Contains($Message)) { return }
        throw
    }
    throw "预期拒绝操作。$Message"
}

foreach ($name in @("build_installer.ps1", "finalize_signed_release.ps1", "publish_update.ps1")) {
    $tokens = $null
    $errors = $null
    $tree = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $name), [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw $errors[0] }
    $commands = $tree.FindAll({ param($node) $node -is [System.Management.Automation.Language.CommandAst] }, $true)
    if ($name -eq "publish_update.ps1" -and $commands.Count -ne 0) { throw "旧部署入口不应执行任何命令。" }
    foreach ($command in $commands) {
        if ($command.GetCommandName() -match '^(?:ssh|scp|curl|gh)(?:\.exe)?$|^(?:Remove-Item|Invoke-WebRequest|Invoke-RestMethod)$') {
            throw "打包脚本不应部署或清理已有文件。$name"
        }
    }
}

$local = . (Join-Path $PSScriptRoot "build_installer.ps1") -CheckOnly
if (-not $local.Version -or $local.Candidate) { throw "默认必须是本地试用包。" }
Assert-ReleaseRejected { & "$PSScriptRoot\build_installer.ps1" -CheckOnly -Version "invalid" } "版本不一致"
Assert-ReleaseRejected { & "$PSScriptRoot\finalize_signed_release.ps1" -SkipUpload -CheckOnly -Version "invalid" } "版本不一致"
Assert-ReleaseRejected { & "$PSScriptRoot\publish_update.ps1" } "自动部署已停用"

$old = @('[package]', 'version = "1.1.1"')
$new = @('[dependencies.example]', 'version = "8.0.0"', '[package]', 'version = "1.1.2" # next')
Assert-ReleaseRejected { Get-DesktopReleasePlan $old -Candidate } "必须高于 1.1.1"
Assert-ReleaseRejected { Get-DesktopReleasePlan $new -Candidate -Unsigned } "不能跳过签名"
Assert-ReleaseRejected { Get-DesktopReleasePlan $new -BaseUrl "https://example.org/" } "更新地址必须为"
Assert-ReleaseRejected { Get-DesktopReleasePlan @('[package]', 'version = "1.1.2-beta"') } "三段式正式版本号"
$url = "https://github.com/calmaria-cloud/javdb-desktop/releases/download/v1.1.2/"
$next = Get-DesktopReleasePlan $new -Candidate
if (-not $next.Candidate -or $next.Version -ne "1.1.2" -or $next.CandidateUrl -cne ($url + "javdb-desktop-v1.1.2-win64.zip")) {
    throw "正式候选必须使用对应 GitHub 版本的便携包。"
}
if (-not (Get-DesktopReleasePlan $new -BaseUrl $url).Candidate) { throw "旧版参数不得绕过正式候选检查。" }
Write-Host "发布预检测试通过。当前 Cargo 版本为 $($local.Version)，未构建或上传。"
