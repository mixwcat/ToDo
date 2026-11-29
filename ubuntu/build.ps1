param(
    [ValidateSet('linux-x64','linux-arm64')][string]$Runtime = 'linux-x64',
    [switch]$FrameworkDependent
)
$ErrorActionPreference = 'Stop'
$todoUbuntuRoot = [IO.Path]::GetFullPath($PSScriptRoot)
$todoStage = Join-Path ([IO.Path]::GetTempPath()) ('Yijian-linux-publish-' + [Guid]::NewGuid().ToString('N'))
$todoPackage = "yijian-todo-$Runtime"

function ToWsl($p) {
    $drive = $p[0].ToString().ToLower()
    $rest  = $p.Substring(2).Replace('\','/')
    return "/mnt/$drive$rest"
}

try {
    dotnet publish (Join-Path $todoUbuntuRoot 'src/Yijian.Ubuntu') -c Release -r $Runtime --self-contained (-not $FrameworkDependent).ToString().ToLowerInvariant() -p:PublishSingleFile=true -p:PublishTrimmed=false -p:DebugType=None -p:DebugSymbols=false -o $todoStage --nologo
    if ($LASTEXITCODE -ne 0) { throw 'Linux publish failed' }
    Copy-Item -LiteralPath (Join-Path $todoUbuntuRoot 'install.sh') -Destination $todoStage
    $todoDist = Join-Path $todoUbuntuRoot 'dist'
    New-Item -ItemType Directory -Path $todoDist -Force | Out-Null
    $todoArchive = Join-Path $todoDist "$todoPackage.tar.gz"
    $todoLeaf      = Split-Path $todoStage -Leaf
    $todoTmpDir    = Split-Path $todoStage -Parent
    $todoStageWsl  = ToWsl $todoStage
    $todoTmpWsl    = ToWsl $todoTmpDir
    $todoArchiveWsl = ToWsl $todoArchive
    wsl -e bash -c "chmod +x '$todoStageWsl/YijianTodo' '$todoStageWsl/install.sh' 2>/dev/null; cd '$todoTmpWsl' && tar -czf '$todoArchiveWsl' --transform 's|^$todoLeaf|$todoPackage|' '$todoLeaf'"
    if ($LASTEXITCODE -ne 0) { throw 'tar (WSL) failed' }
    Write-Host "Ready: $todoArchive"
} finally {
    $todoTempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    if ($todoStage.StartsWith($todoTempRoot,[StringComparison]::OrdinalIgnoreCase) -and (Split-Path $todoStage -Leaf).StartsWith('Yijian-linux-publish-')) {
        if (Test-Path -LiteralPath $todoStage) { Remove-Item -LiteralPath $todoStage -Recurse -Force }
    }
}
