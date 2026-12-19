# Измерение веса release EXE и общего расхода ОЗУ (вместе с WebView2 Manager / msedgewebview2.exe)
$ErrorActionPreference = "Stop"

$exePath = Join-Path $PSScriptRoot "..\target\release\expa.exe"
$wasmPath = Join-Path $PSScriptRoot "..\ui\ui_wasm_bg.wasm"

if (-not (Test-Path $exePath)) {
    Write-Host "Файл $exePath не найден. Сначала выполните:"
    Write-Host "  rustup target add wasm32-unknown-unknown"
    Write-Host "  cargo build -p ui-wasm --target wasm32-unknown-unknown --release"
    Write-Host "  wasm-bindgen target\wasm32-unknown-unknown\release\ui_wasm.wasm --out-dir ui --target web --no-typescript"
    Write-Host "  cargo build --release"
    exit 1
}

$exeMb = [math]::Round((Get-Item $exePath).Length / 1MB, 2)
Write-Host "expa.exe:        $exeMb MB"

if (Test-Path $wasmPath) {
    $wasmKb = [math]::Round((Get-Item $wasmPath).Length / 1KB, 1)
    Write-Host "ui_wasm_bg.wasm: $wasmKb KB"
} else {
    Write-Host "ui_wasm_bg.wasm: не собран"
}

$appProcs = Get-Process -Name "expa" -ErrorAction SilentlyContinue
if (-not $appProcs) {
    Write-Host "Процесс expa не запущен. Запустите его для замера ОЗУ."
    exit 0
}

$appIds = $appProcs.Id
$appMb = [math]::Round(($appProcs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB, 1)

# Собираем дочерние процессы msedgewebview2.exe (WebView2 Manager)
$wvProcs = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
    Where-Object { $appIds -contains $_.ParentProcessId }

$wvAllMb = 0.0
if ($wvProcs) {
    $wvRootIds = @($wvProcs.ProcessId)
    $allWv = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { ($wvRootIds -contains $_.ProcessId) -or ($wvRootIds -contains $_.ParentProcessId) }
    $wvIds = @($allWv.ProcessId | Select-Object -Unique)
    $wvSet = Get-Process -Id $wvIds -ErrorAction SilentlyContinue
    $wvAllMb = [math]::Round(($wvSet | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB, 1)
}

$totalMb = [math]::Round($appMb + $wvAllMb, 1)
Write-Host "ОЗУ expa.exe:              $appMb MB"
Write-Host "ОЗУ WebView2 Manager:      $wvAllMb MB"
Write-Host "СУММАРНОЕ ОЗУ (рабочий набор): $totalMb MB"
