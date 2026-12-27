param([Parameter(ValueFromRemainingArguments = $true)][string[]]$CargoArgs)
if (-not $CargoArgs -or $CargoArgs.Count -eq 0) { $CargoArgs = @("build", "--release") }

$projectRoot = Split-Path -Parent $PSScriptRoot
Set-Location $projectRoot

$vcvars = "E:\VSBT\VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vsPath) { $vcvars = Join-Path $vsPath "VC\Auxiliary\Build\vcvars64.bat" }
    }
}

$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA "javdb-target"
$env:CARGO_BUILD_JOBS = [Environment]::ProcessorCount.ToString()
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$argLine = ($CargoArgs | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }) -join " "
$cmd = "`"$vcvars`" >nul 2>&1 && set `"PATH=$cargoBin;%PATH%`" && cargo $argLine"
& cmd.exe /d /s /c $cmd
exit $LASTEXITCODE
