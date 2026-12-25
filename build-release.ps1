param(
    [ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version = '0.1.5',
    [switch]$MetadataOnly
)
$ErrorActionPreference = 'Stop'
$todoReleases = Join-Path $PSScriptRoot 'releases'
New-Item -ItemType Directory -Path $todoReleases -Force | Out-Null

if (-not $MetadataOnly) {
    & (Join-Path $PSScriptRoot 'rust/build.ps1')
    $winZip = Join-Path $todoReleases "YijianTodo-$Version-windows-x64-rust.zip"
    if (Test-Path -LiteralPath $winZip) { Remove-Item -LiteralPath $winZip -Force }
    Compress-Archive -Path (Join-Path $PSScriptRoot 'rust/一件Todo.exe'), (Join-Path $PSScriptRoot 'rust/Assets') -DestinationPath $winZip -Force

    python (Join-Path $PSScriptRoot 'ubuntu/build-deb.py') --version $Version
    if ($LASTEXITCODE -ne 0) { throw 'Ubuntu package build failed' }
    python (Join-Path $PSScriptRoot 'ubuntu/build-deb.py') --version $Version --lite
    if ($LASTEXITCODE -ne 0) { throw 'Ubuntu Lite package build failed' }
}

$todoFiles = @(
    "YijianTodo-$Version-windows-x64-rust.zip",
    "YijianTodo-$Version-ubuntu-amd64.deb",
    "YijianTodo-$Version-ubuntu-amd64-lite.deb"
)
$todoHashes = foreach ($todoName in $todoFiles) {
    $todoPath = Join-Path $todoReleases $todoName
    if (-not (Test-Path -LiteralPath $todoPath)) { throw "Missing package: $todoName" }
    (Get-FileHash -LiteralPath $todoPath -Algorithm SHA256).Hash.ToLowerInvariant() + '  ' + $todoName
}
[IO.File]::WriteAllLines((Join-Path $todoReleases 'SHA256SUMS.txt'), $todoHashes, [Text.UTF8Encoding]::new($false))
$todoSizes = foreach ($todoName in $todoFiles) {
    ((Get-Item -LiteralPath (Join-Path $todoReleases $todoName)).Length / 1000000).ToString('0.0', [Globalization.CultureInfo]::InvariantCulture)
}
$todoNotes = @'
# Yijian Todo __VERSION__

Windows 11（Rust / Win32 + Direct2D + DirectWrite）与 Ubuntu 22.04/24.04/26.04（.NET 8 / Avalonia 11），支持中英文、层级任务、同级色标、拖拽设为子任务、双击改名、诗句刷新、深色主题、托盘、小便签、独立 AI 配置及任务操作工具。

| 系统 | 文件 | 下载大小 | 运行要求 |
|---|---|---|---|
| Windows x64 (Rust 原生) | `YijianTodo-__VERSION__-windows-x64-rust.zip` | __WIN_RUST__ MB | 解压即用，无需 .NET 运行时 |
| Ubuntu amd64 | `YijianTodo-__VERSION__-ubuntu-amd64.deb` | __UBUNTU_FULL__ MB | 自带 .NET 运行时，推荐 |
| Ubuntu amd64 精简版 | `YijianTodo-__VERSION__-ubuntu-amd64-lite.deb` | __UBUNTU_LITE__ MB | 需要系统 dotnet-runtime-8.0 |

### 主要更新
- **Windows 版全面迁移至 Rust（Win32 + Direct2D/DirectWrite + WinHTTP）**：移除原 WPF（`windows/`）实现，可执行文件约 2.2 MB，无需安装 .NET 运行时，空闲内存显著降低（约 32 MB Working Set / 11 MB Private Memory），支持与原有 `%LOCALAPPDATA%\YijianTodo\state.json` 及 `key.dpapi` 完全兼容。
- **双端同级任务视觉标志**：为第 0 级主任务及 1–4 级子任务增加柔和卡片底色、边框色与最右侧圆角同色竖条标志（浅色/深色主题均适配）。
- **双端交互同步**：支持双击任务直接修改名称，以及诗句右侧 `↻` 按钮手动换一句诗。
- **Ubuntu 端关键修复**：
  - 修复 `GlobalHotkey.cs` 中 64 位 Linux `XKeyEvent` 结构体字段偏移错误（`state: 84→80`、`keycode: 88→84`），解决 `Alt+A` / `F2` 等快捷键被 X11 拦截后无响应的问题。
  - 修复 `SingleInstance.cs` 在 Linux 下跨会话单实例互斥失效问题（改用独占文件锁 `.instance.lock`）。
  - 修复 `NoteWindow.cs` 顶部绿色徽章着色、无图片时隐藏底部提示，以及在 `Opened` 后按工作区约束窗口位置。

校验：Linux 可使用 `sha256sum -c SHA256SUMS.txt`，Windows 可用 `Get-FileHash 文件名 -Algorithm SHA256` 对照。
'@
$todoNotes = $todoNotes.Replace('__VERSION__', $Version).Replace('__WIN_RUST__', $todoSizes[0]).Replace('__UBUNTU_FULL__', $todoSizes[1]).Replace('__UBUNTU_LITE__', $todoSizes[2])
[IO.File]::WriteAllText((Join-Path $todoReleases 'RELEASE-NOTES.md'), $todoNotes + "`n", [Text.UTF8Encoding]::new($false))
Write-Host "Ready: $todoReleases"
