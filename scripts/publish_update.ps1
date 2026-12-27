# 一键把编译好的 Release 安装包 + zip + manifest 发布到更新服务器（https://192.227.215.168:8447/）
# 不修改 VPS 上任何已有网站配置，只新增独立 conf.d/javdb-update.conf（监听独立端口 8447，UFW 放行，证书使用 acme.sh 自动续期的 /root/cert/ip/）。

param(
    [string]$Version = "1.0.0",
    [string]$SshHost = "your-ssh-host",
    [string]$CertFullchain = "/root/cert/ip/fullchain.pem",
    [string]$CertPrivkey = "/root/cert/ip/privkey.pem"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# 1. 编译并本地打包（生成 zip / installer / manifest，把 url 指向公网）
$pubUrlBase = "https://192.227.215.168:8447"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\build_installer.ps1" -Version $Version -UpdateBaseUrl $pubUrlBase
if ($LASTEXITCODE -ne 0) { throw "build_installer.ps1 失败" }

$dist = Join-Path $root "dist"
$zip = Join-Path $dist "javdb-desktop-v$Version-win64.zip"
$setup = Join-Path $dist "javdb-desktop-v$Version-setup.exe"
$manifest = Join-Path $dist "manifest.json"

# 使用本机离线 Ed25519 私钥给 manifest 签名（防 VPS 被入侵后篡改安装包）
$pySigner = Join-Path $PSScriptRoot "update_signer.py"
python $pySigner --sign-file (Join-Path $root "dist\manifest.json")
if ($LASTEXITCODE -ne 0) { throw "Ed25519 签名失败（请确认本机存在 ~/.javdb_keys/update_ed25519_secret.hex）" }

# 2. VPS 准备目录与 nginx 配置（追加在已有 8445 或独立 server block；用独立 conf.d 文件，复用 8445 不冲突）
# 注意：nginx 同一个 listen 端口多个 server 需靠 server_name 区分；IP 直连 8445 会与 math-studio 的 default server 冲突吗？
# 如果 math-studio 未标 default_server，且我们放在 conf.d（在 sites-enabled 之前 include），IP Host header 默认选第一个。
# 更干净的方式：直接在 math-studio-http（80 端口，已默认放行且无鉴权）或新建独立 8447 端口（需 UFW 放行）。
# 这里采用最干净零冲突方案：新增独立端口 8447（纯静态只读 GET/HEAD）+ UFW allow 8447/tcp。

$nginxConf = @"
server {
    listen 8447 ssl;
    http2 on;
    server_name 192.227.215.168;

    ssl_certificate $CertFullchain;
    ssl_certificate_key $CertPrivkey;
    ssl_protocols TLSv1.2 TLSv1.3;
    server_tokens off;

    root /var/www/javdb-update;
    autoindex off;

    location / {
        limit_except GET HEAD { deny all; }
        add_header Cache-Control "no-cache, must-revalidate" always;
        add_header X-Content-Type-Options nosniff always;
        add_header Access-Control-Allow-Origin "*" always;
        try_files `$uri =404;
    }
}
"@

$tmpConf = Join-Path $env:TEMP "javdb-update-nginx.conf"
[System.IO.File]::WriteAllText($tmpConf, $nginxConf, [System.Text.UTF8Encoding]::new($false))

Write-Host "==> 上传到 $SshHost …"
& 'C:\Windows\System32\OpenSSH\ssh.exe' -o BatchMode=yes $SshHost "mkdir -p /var/www/javdb-update /etc/nginx/conf.d"
& 'C:\Windows\System32\OpenSSH\scp.exe' -o BatchMode=yes $zip $setup $manifest "$SshHost`:/var/www/javdb-update/"
& 'C:\Windows\System32\OpenSSH\scp.exe' -o BatchMode=yes $tmpConf "$SshHost`:/etc/nginx/conf.d/javdb-update.conf"
& 'C:\Windows\System32\OpenSSH\ssh.exe' -o BatchMode=yes $SshHost "nginx -t && systemctl reload nginx && (ufw allow 8447/tcp comment 'javdb-update https' || true) && ufw status | grep 8447"
if ($LASTEXITCODE -ne 0) { throw "VPS 配置 nginx 失败" }

# 3. 用本地 curl 实测 manifest 与 zip 可达（公网 TLS 证书校验）
Write-Host "==> 验证公网访问…"
$check = & curl.exe -sS --max-time 20 "https://192.227.215.168:8447/manifest.json"
Write-Host "Remote manifest:`n$check"

# 注意：发布脚本只负责远端发布与公网可达校验，绝不改写发布者本机的 %APPDATA%\JavDBDesktop\config.json。
# 客户端内置默认更新地址（或安装时/设置页手动配置的 update_manifest_url）已经指向线上更新源。
