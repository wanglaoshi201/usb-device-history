param(
    [string]$OutputDirectory = (Join-Path $PSScriptRoot "..\release")
)

$ErrorActionPreference = "Stop"

# 发布目录固定在项目下；脚本只覆盖同名构建产物，不触碰用户数据。
$projectRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot ".."))
$output = [System.IO.Path]::GetFullPath($OutputDirectory)
$projectPrefix = $projectRoot.TrimEnd("\") + "\"
if (-not $output.StartsWith($projectPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Output directory must be inside the project: $output"
}

& (Join-Path $PSScriptRoot "build-win7.ps1") -Architecture all
if ($LASTEXITCODE -ne 0) {
    throw "Windows 7 builds failed"
}

New-Item -ItemType Directory -Path $output -Force | Out-Null
$x86Source = Join-Path $projectRoot "target\i686-win7-windows-msvc\release\usb-device-history.exe"
$x64Source = Join-Path $projectRoot "target\x86_64-win7-windows-msvc\release\usb-device-history.exe"
$x86Target = Join-Path $output "本机历史记录查看器-win7-x86.exe"
$x64Target = Join-Path $output "本机历史记录查看器-win7-x64.exe"

Copy-Item -LiteralPath $x86Source -Destination $x86Target -Force
Copy-Item -LiteralPath $x64Source -Destination $x64Target -Force
Copy-Item -LiteralPath (Join-Path $projectRoot "README.md") -Destination $output -Force
Copy-Item -LiteralPath (Join-Path $projectRoot "LICENSE") -Destination $output -Force

$hashes = Get-FileHash -LiteralPath $x86Target, $x64Target -Algorithm SHA256
$hashLines = $hashes | ForEach-Object {
    "{0}  {1}" -f $_.Hash.ToLowerInvariant(), (Split-Path $_.Path -Leaf)
}
Set-Content -LiteralPath (Join-Path $output "SHA256SUMS.txt") -Value $hashLines -Encoding UTF8

# 每个提交使用独立包名，避免覆盖仍被占用的旧发布包。
$shortSha = (& git -C $projectRoot rev-parse --short=8 HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or -not $shortSha) {
    throw "Unable to resolve the release commit SHA"
}
$archive = Join-Path $output "本机历史记录查看器-v1.0.0-Win7至Win11-便携版-$shortSha.zip"
Compress-Archive -LiteralPath $x86Target, $x64Target, `
    (Join-Path $output "README.md"), `
    (Join-Path $output "LICENSE"), `
    (Join-Path $output "SHA256SUMS.txt") `
    -DestinationPath $archive -Force

Write-Host "Portable package created: $archive"
