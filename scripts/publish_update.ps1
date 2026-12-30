# 旧版自动部署入口已停用。保留脚本，避免旧命令触发构建、上传或修改服务器。
[CmdletBinding()]
param(
    [string]$Version,
    [string]$SshHost,
    [string]$CertFullchain,
    [string]$CertPrivkey
)

throw "自动部署已停用。请用 scripts\finalize_signed_release.ps1 生成本地候选文件，核验后再单独安排发布。"
