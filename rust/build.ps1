$ErrorActionPreference = 'Stop'
$rustRoot = [IO.Path]::GetFullPath($PSScriptRoot)
$repoRoot = [IO.Path]::GetFullPath((Join-Path $rustRoot '..'))
$assetsSrc = Join-Path $repoRoot 'shared/Assets'
$cargoExe = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe'
if (-not (Test-Path -LiteralPath $cargoExe)) {
    $cmd = Get-Command cargo.exe -ErrorAction SilentlyContinue
    if ($cmd) { $cargoExe = $cmd.Source }
    else { throw 'cargo.exe not found.' }
}

Push-Location $rustRoot
try {
    $outExe = Join-Path $rustRoot '一件Todo.exe'
    $running = Get-Process | Where-Object { $_.Path -eq $outExe }
    if ($running) { throw 'Quit Yijian Todo from the tray menu before building.' }
    if (Test-Path -LiteralPath $outExe) {
        try { $lock = [IO.File]::Open($outExe, 'Open', 'ReadWrite', 'None'); $lock.Dispose() }
        catch { throw 'Quit Yijian Todo from the tray menu before building.' }
    }

    & $cargoExe build --release
    if ($LASTEXITCODE -ne 0) { throw 'Cargo release build failed.' }

    $builtExe = Join-Path $rustRoot 'target/release/一件Todo.exe'
    Copy-Item -LiteralPath $builtExe -Destination $outExe -Force

    $outAssets = Join-Path $rustRoot 'Assets'
    if (Test-Path -LiteralPath $outAssets) {
        Remove-Item -LiteralPath $outAssets -Recurse -Force
    }
    Copy-Item -LiteralPath $assetsSrc -Destination $outAssets -Recurse -Force

    $targetDir = Join-Path $rustRoot 'target'
    if (Test-Path -LiteralPath $targetDir) {
        Remove-Item -LiteralPath $targetDir -Recurse -Force
    }
    Write-Host "Ready: $outExe"
} finally {
    Pop-Location
}
