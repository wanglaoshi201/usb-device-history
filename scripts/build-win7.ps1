param(
    [ValidateSet("x86", "x64", "all")]
    [string]$Architecture = "all"
)

$ErrorActionPreference = "Stop"

function Resolve-Dumpbin {
    $command = Get-Command dumpbin.exe -ErrorAction SilentlyContinue
    if ($command) {
        return $command.Source
    }

    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path -LiteralPath $vswhere) {
        $candidate = & $vswhere -latest -products * `
            -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
            -find "VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe" |
            Select-Object -First 1
        if ($LASTEXITCODE -eq 0 -and $candidate -and
            (Test-Path -LiteralPath $candidate)) {
            return $candidate
        }
    }

    throw "dumpbin.exe not found; install the Visual C++ x86/x64 build tools"
}

function Assert-Win7CompatibleBinary {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Dumpbin
    )

    $forbiddenPath = Join-Path $PSScriptRoot "win7-forbidden-imports.txt"
    $forbidden = foreach ($rawLine in Get-Content -LiteralPath $forbiddenPath) {
        $line = $rawLine.Trim()
        if (-not $line -or $line.StartsWith("#")) {
            continue
        }
        $parts = $line.Split("|", 2)
        if ($parts.Count -ne 2 -or
            ($parts[0] -ne "all" -and $parts[0] -ne "win7") -or
            -not $parts[1]) {
            throw "Invalid Win7 forbidden import entry: $rawLine"
        }
        $parts[1]
    }
    $importOutput = & $Dumpbin /nologo /imports $Path 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "Unable to inspect PE imports for $Path`n$($importOutput -join "`n")"
    }
    $importText = $importOutput -join [Environment]::NewLine
    foreach ($name in $forbidden) {
        if ($importText.IndexOf(
                $name,
                [System.StringComparison]::OrdinalIgnoreCase
            ) -ge 0) {
            throw "Win7 forbidden static import '$name' found in $Path"
        }
    }
    Write-Host "Win7 static import check passed: $Path"
}

# Windows 7 专用 Rust 目标没有预编译标准库，因此必须使用 nightly 的
# build-std 功能。静态链接 CRT 可避免在旧系统上额外安装 VC 运行库。
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
$toolchain = "nightly-2026-07-23"
$dumpbin = Resolve-Dumpbin
$targets = switch ($Architecture) {
    "x86" { @("i686-win7-windows-msvc") }
    "x64" { @("x86_64-win7-windows-msvc") }
    default { @("i686-win7-windows-msvc", "x86_64-win7-windows-msvc") }
}

if (-not (Test-Path -LiteralPath $cargo)) {
    throw "Cargo not found: $cargo"
}

$previousRustFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    foreach ($target in $targets) {
        & $cargo "+$toolchain" build --release --locked `
            -Z build-std=std,panic_abort --target $target
        if ($LASTEXITCODE -ne 0) {
            throw "Windows 7 build failed for $target"
        }
        $binary = Join-Path $PSScriptRoot "..\target\$target\release\usb-device-history.exe"
        Assert-Win7CompatibleBinary `
            -Path ([System.IO.Path]::GetFullPath($binary)) `
            -Dumpbin $dumpbin
    }
}
finally {
    $env:RUSTFLAGS = $previousRustFlags
}
