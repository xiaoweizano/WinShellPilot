# WinShellPilot Windows 安装程序打包脚本（ui-setup 3.1）
# 用法（工作区根目录）：powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-installer.ps1
# 产出：dist\WinShellPilot-Setup.exe（单文件安装程序：中文向导安装 + 桌面快捷方式）
param(
    [string]$OutDir = "dist"
)

$ErrorActionPreference = "Stop"

# 1) 构建发布版应用本体
cargo build --release -p win-ps-ui
if ($LASTEXITCODE -ne 0) { throw "win-ps-ui 发布构建失败（退出码 $LASTEXITCODE）" }

# 2) 把发布版应用本体嵌入安装程序再构建（WSP_APP_EXE 指定嵌入的负载）
$env:WSP_APP_EXE = (Resolve-Path "target\release\win-ps-ui.exe").Path
cargo build --release -p win-ps-installer
if ($LASTEXITCODE -ne 0) { throw "win-ps-installer 发布构建失败（退出码 $LASTEXITCODE）" }

# 3) 拷贝为单文件安装程序
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Copy-Item "target\release\win-ps-installer.exe" (Join-Path $OutDir "WinShellPilot-Setup.exe") -Force
Write-Host "安装程序已生成：$OutDir\WinShellPilot-Setup.exe"
