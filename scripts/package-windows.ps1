param(
    [string]$OutDir = "",
    [switch]$SkipBuild,
    [switch]$Launch
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $repoRoot "dist\rust-snip"
}

Push-Location $repoRoot
try {
    if (-not $SkipBuild) {
        Write-Host "[1/4] Running cargo test..." -ForegroundColor Cyan
        cargo test
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE" }

        Write-Host "[2/4] Building release binary..." -ForegroundColor Cyan
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit code $LASTEXITCODE" }
    }

    $exeSrc = Join-Path $repoRoot "target\release\rust-snip.exe"
    $docSrc = Join-Path $repoRoot "docs\使用说明.txt"
    if (-not (Test-Path $exeSrc)) { throw "Release binary not found: $exeSrc" }

    Write-Host "[3/4] Syncing clean portable bundle to: $OutDir" -ForegroundColor Cyan
    $running = Get-Process -Name "rust-snip" -ErrorAction SilentlyContinue
    if ($running) {
        Write-Host "Stopping running rust-snip.exe (PID: $($running.Id -join ', '))..." -ForegroundColor Yellow
        Stop-Process -Name "rust-snip" -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }

    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
    Copy-Item -Path $exeSrc -Destination (Join-Path $OutDir "rust-snip.exe") -Force
    if (Test-Path $docSrc) {
        Copy-Item -Path $docSrc -Destination (Join-Path $OutDir "使用说明.txt") -Force
    }

    $outExe = Get-Item (Join-Path $OutDir "rust-snip.exe")
    Write-Host ("[4/4] Done: {0} ({1:N2} KB)" -f $outExe.FullName, ($outExe.Length / 1KB)) -ForegroundColor Green

    if ($Launch) {
        $p = Start-Process -FilePath $outExe.FullName -PassThru
        Write-Host "Launched rust-snip.exe (PID: $($p.Id))" -ForegroundColor Green
    }
}
finally {
    Pop-Location
}
