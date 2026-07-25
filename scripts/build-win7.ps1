param(
    [ValidateSet("x86", "x64", "all")]
    [string]$Architecture = "all"
)

$ErrorActionPreference = "Stop"

# Windows 7 专用 Rust 目标没有预编译标准库，因此必须使用 nightly 的
# build-std 功能。静态链接 CRT 可避免在旧系统上额外安装 VC 运行库。
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
$toolchain = "nightly-2026-07-23"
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
    }
}
finally {
    $env:RUSTFLAGS = $previousRustFlags
}
