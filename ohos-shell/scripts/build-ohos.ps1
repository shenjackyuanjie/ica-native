[CmdletBinding()]
param(
    [ValidateSet("debug", "release")]
    [string]$Mode = "release",
    [switch]$Install,
    [switch]$AutoSign,
    [switch]$SkipNative,
    [switch]$CleanAfterBuild,
    [string]$DevEcoCli = "D:\apps\bun\bin\devecocli.exe"
)

$ErrorActionPreference = "Stop"

$shellRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\")).Path
$projectRoot = Join-Path $shellRoot "ohos"
$distRoot = Join-Path $shellRoot "dist-$Mode"
$nativeLibrary = Join-Path $distRoot "arm64-v8a\libica_native_ohos_shell.so"
$projectLibrary = Join-Path $projectRoot "entry\libs\arm64-v8a\libica_native_ohos_shell.so"
$signedHap = Join-Path $projectRoot "entry\build\default\outputs\default\entry-default-signed.hap"

function Invoke-Checked {
    param(
        [string]$Command,
        [string[]]$Arguments
    )
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "命令执行失败（退出码 $LASTEXITCODE）：$Command $($Arguments -join ' ')"
    }
}

function Configure-OhosToolchain {
    # DevEco 的目标 clang 是无扩展名的 Unix 包装脚本，Windows 不能直接执行；
    # 使用同目录的 clang.exe，并显式补上 OpenHarmony sysroot，保证从干净 target 也能编译。
    if ($env:OS -ne "Windows_NT" -or $env:CC) {
        return
    }
    $sdkCandidates = @(
        $env:OHOS_SDK_HOME,
        "D:\apps\ohos_sdk\26.0.0"
    ) | Where-Object { $_ }
    foreach ($sdk in $sdkCandidates) {
        $clang = Join-Path $sdk "native\llvm\bin\clang.exe"
        $clangxx = Join-Path $sdk "native\llvm\bin\clang++.exe"
        $sysroot = Join-Path $sdk "native\sysroot"
        if (-not (Test-Path -LiteralPath $clang) -or -not (Test-Path -LiteralPath $sysroot)) {
            continue
        }
        $env:RUSTC_WRAPPER = ""
        $env:CC = $clang
        $env:CXX = $clangxx
        $env:CC_aarch64_unknown_linux_ohos = $clang
        $env:CXX_aarch64_unknown_linux_ohos = $clangxx
        $flags = "--target=aarch64-unknown-linux-ohos --sysroot=$sysroot"
        $env:CFLAGS_aarch64_unknown_linux_ohos = $flags
        $env:CXXFLAGS_aarch64_unknown_linux_ohos = $flags
        $env:CMAKE_GENERATOR = "Ninja"
        $env:CMAKE_C_COMPILER = $clang
        $env:CMAKE_CXX_COMPILER = $clangxx
        $env:CMAKE_ASM_COMPILER = $clang
        Write-Host "已配置 OpenHarmony 工具链：$sdk"
        return
    }
}

if (-not (Test-Path -LiteralPath $DevEcoCli)) {
    throw "找不到 DevEco CLI：$DevEcoCli"
}

Configure-OhosToolchain

Push-Location $shellRoot
try {
    if (-not $SkipNative) {
        $ohrsArgs = @(
            "build",
            "-p", "ica-native-ohos-shell",
            "-a", "arm64",
            "--dist", $distRoot
        )
        if ($Mode -eq "release") {
            $ohrsArgs += "--release"
        }
        Invoke-Checked "ohrs" $ohrsArgs
    }

    if (-not (Test-Path -LiteralPath $nativeLibrary)) {
        throw "没有找到 ARM64 原生库：$nativeLibrary"
    }
    New-Item -ItemType Directory -Force -Path (Split-Path $projectLibrary) | Out-Null
    Copy-Item -LiteralPath $nativeLibrary -Destination $projectLibrary -Force

    Push-Location $projectRoot
    try {
        if ($AutoSign) {
            Invoke-Checked $DevEcoCli @("signature", "generate", "--product", "default")
        }

        Invoke-Checked $DevEcoCli @("build", "--modules", "entry", "--build-mode", $Mode)
    }
    finally {
        Pop-Location
    }

    if (-not (Test-Path -LiteralPath $signedHap)) {
        throw "没有找到已签名 HAP：$signedHap。请确认构建日志中的 SignHap 已成功。"
    }
    $hapInfo = Get-Item -LiteralPath $signedHap
    Write-Host "已生成 $Mode HAP：$($hapInfo.FullName)（$($hapInfo.Length) bytes）"

    if ($Install) {
        Invoke-Checked "hdc" @("list", "targets")
        Invoke-Checked "hdc" @("install", "-r", $signedHap)
        Write-Host "已安装到当前 hdc 设备。启动命令：aa start -a EntryAbility -b top.shenjack.ica_native.ohos -R"
    }
}
finally {
    Pop-Location
    if ($CleanAfterBuild) {
        $generated = @($distRoot, (Join-Path $projectRoot "entry\build"), (Join-Path $projectRoot "oh_modules"))
        foreach ($path in $generated) {
            if (Test-Path -LiteralPath $path) {
                Remove-Item -LiteralPath $path -Recurse -Force
            }
        }
        if (Test-Path -LiteralPath $projectLibrary) {
            Remove-Item -LiteralPath $projectLibrary -Force
        }
        Write-Host "已清理本次构建产物；签名配置未自动恢复，请勿提交 build-profile.json5。"
    }
}
