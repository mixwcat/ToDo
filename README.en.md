# Yijian Todo · 一件 Todo

[简体中文](README.md) · English

A vertical desktop task manager with classical Chinese poetry, nested tasks, and an AI companion to help refine your plans. Available for Windows and Ubuntu, with Chinese and English interfaces.

Windows uses **Rust + Win32 + Direct2D / DirectWrite + WinHTTP** for a tiny footprint with no extra runtime; Ubuntu uses **C# / .NET 8 / Avalonia 11**. There is no embedded browser or WebView, and no background polling service.

[Download](https://github.com/mixwcat/ToDo/releases/latest) · [Releases](https://github.com/mixwcat/ToDo/releases) · [Report an issue](https://github.com/mixwcat/ToDo/issues)

## Download and install

Current version: **v0.1.5**. All downloads target x86-64.

v0.1.5 migrates the Windows app to **Rust (Win32 + Direct2D / DirectWrite)** and removes the legacy WPF project (`windows/`). Both platforms now feature **same-level task visual indicators** (subtle card tints, matching borders, and right-side colored bars), **double-click-to-edit**, and a **poem refresh button (`↻`)**, along with critical Ubuntu fixes for X11 global hotkeys, cross-session single-instance locking, and sticky notes. See the [changelog](CHANGELOG.md).

| Platform | Download | Requirements |
|---|---|---|
| Windows 11 x64 (Rust native) | [Portable zip · 6.0 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-windows-x64-rust.zip) | Extract and run; no .NET runtime required |
| Ubuntu 22.04 / 24.04 / 26.04 amd64 | [deb · 31.4 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-ubuntu-amd64.deb) | Includes .NET runtime (recommended) |
| Ubuntu 22.04 / 24.04 / 26.04 amd64 (Lite) | [deb · 9.5 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-ubuntu-amd64-lite.deb) | Requires system `dotnet-runtime-8.0` |

v0.1.5 ships [SHA256SUMS.txt](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/SHA256SUMS.txt) covering all three release packages.

Quit the application from the tray menu before updating or uninstalling. User tasks, preferences, and remembered API keys are preserved.

## Source layout

```text
ToDo/
├── README.md                 # Chinese documentation
├── README.en.md              # English documentation
├── CHANGELOG.md              # Release changelog
├── YijianTodo.sln            # .NET solution (shared + ubuntu)
├── build-release.ps1         # Builds Windows(Rust) + Ubuntu packages and checksums
├── rust/                     # Windows / Rust (Win32 + Direct2D/DirectWrite + WinHTTP)
│   ├── build.ps1             # Builds Release, copies Assets, removes target/
│   ├── Cargo.toml
│   ├── Cargo.lock
│   └── src/
├── ubuntu/                   # Ubuntu / Avalonia 11
│   ├── build.sh              # Portable build on Ubuntu
│   ├── build.ps1             # Cross-publish Linux archive on Windows
│   ├── build-deb.py          # Cross-build Debian .deb
│   ├── install.sh            # User-level menu installer inside portable archive
│   └── src/Yijian.Ubuntu/
├── shared/
│   ├── Yijian.Core/          # Shared .NET core & en-US translation catalog
│   └── Assets/               # Icons, poetry corpus, and byte index
└── .github/workflows/        # CI builds for Windows (Rust) and Ubuntu
```

## Features

- **Nested tasks & undo:** add, edit (**double-click title**), copy, and delete tasks across multiple levels; repeated session undo reverses renames and deletions (including descendants).
- **Same-level visual indicators:** top-level tasks stay crisp white/dark-slate with a sage bar, while subtask levels 1–4 use cool teal, warm sand, soft lavender, and muted terracotta card tints, borders, and right-side rounded vertical bars (deeper subtasks cycle across levels 1–4), updating live with light/dark theme switches.
- **Drag-to-reorganize:** drag the left handle onto the middle of a card to make it a subtask, or onto the top/bottom edge to insert it as a sibling.
- **Sticky notes:** press the configured shortcut (defaults to `F2`, supports global hotkey and `--open-note`) or click `✍` to open independent sticky note windows with multi-line text, `Ctrl+V` image pasting, and `Ctrl+S` Markdown export (images exported alongside). Notes stay in memory only.
- **Poetry on startup:** random couplet via byte index, plus a `↻` button beside the poem to refresh on demand.
- **Chinese & English UI:** instant switching in Settings.
- **AI companion:** Chat Completions-compatible endpoint with function/tool calling, request cancellation, and per-turn undo.

## Build from source

### Windows (Rust)

Requires the Rust MSVC toolchain:

```powershell
.\rust\build.ps1
```

Produces `rust/一件Todo.exe` alongside `rust/Assets/` and cleans `rust/target/`.

### Ubuntu

```powershell
# Cross-build .deb on Windows
python ubuntu/build-deb.py --version 0.1.5
python ubuntu/build-deb.py --version 0.1.5 --lite

# Or cross-build portable archive
.\ubuntu\build.ps1
```

```bash
# Build portable archive on Ubuntu
bash ubuntu/build.sh
```

## Data locations

| Platform | Tasks and preferences | Optional remembered key |
|---|---|---|
| Windows (Rust) | `%LOCALAPPDATA%\YijianTodo\state.json` | `key.dpapi` (DPAPI encrypted) |
| Ubuntu | `$XDG_DATA_HOME/yijian-todo/state.json` (default `~/.local/share/yijian-todo/state.json`) | System keyring via `secret-tool` |

Supports `--data-dir /absolute/path` for isolated data directories.
