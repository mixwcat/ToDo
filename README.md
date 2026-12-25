# 一件 Todo · Yijian Todo

简体中文 · [English](README.en.md)

一个竖排的桌面任务工具：诗句、层级任务，以及能帮忙调整清单的 AI 伙伴。提供中文和英文界面。

Windows 使用 **Rust + Win32 + Direct2D / DirectWrite + WinHTTP** 原生实现，极致轻量化、无需额外运行时；Ubuntu 使用 **C# / .NET 8 / Avalonia 11** 实现。没有浏览器或 WebView，也没有常驻轮询服务。

[下载安装包](https://github.com/mixwcat/ToDo/releases/latest) · [版本记录](https://github.com/mixwcat/ToDo/releases) · [反馈问题](https://github.com/mixwcat/ToDo/issues)

## 下载与安装

当前版本：**v0.1.5**。以下产物均为 x86-64，Windows 推荐直接下载 Rust 原生便携包，Ubuntu 普通用户推荐选择完整版 `.deb`。

v0.1.5 将 Windows 端全面迁移至 **Rust（Win32 + Direct2D / DirectWrite）** 并移除旧 WPF 目录，双端同步新增**同级任务视觉标志**（柔和卡片底色、边框色与右侧圆角竖条标识）、**双击改名**与**诗句刷新 `↻` 按钮**，同时修复了 Ubuntu 端 X11 快捷键 `XKeyEvent` 偏移、跨会话单实例锁及小便签显示问题。详见[版本记录](CHANGELOG.md)。

| 系统 | 下载文件 | 运行要求 |
|---|---|---|
| Windows 11 x64（Rust 原生） | [便携包 · 6.0 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-windows-x64-rust.zip) | 解压即用，无需 .NET 运行时 |
| Ubuntu 22.04 / 24.04 / 26.04 amd64 | [deb · 31.4 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-ubuntu-amd64.deb) | 自带 .NET 运行时，推荐 |
| Ubuntu 22.04 / 24.04 / 26.04 amd64（精简版） | [deb · 9.5 MB](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/YijianTodo-0.1.5-ubuntu-amd64-lite.deb) | 需要系统 `dotnet-runtime-8.0` |

v0.1.5 提供全部三个发布包的 [SHA256SUMS.txt](https://github.com/mixwcat/ToDo/releases/download/v0.1.5/SHA256SUMS.txt)。Windows 用 `Get-FileHash 文件名 -Algorithm SHA256` 对照；Ubuntu 用 `sha256sum 文件名` 对照。

更新或卸载前先从托盘菜单退出应用；两端更新或卸载均保留用户任务、偏好和已记住的 Key。

## 项目结构

```text
ToDo/
├── README.md
├── README.en.md             # English documentation
├── CHANGELOG.md             # 版本记录
├── YijianTodo.sln           # .NET 解决方案（shared + ubuntu）
├── build-release.ps1        # 一键构建 Windows(Rust) + Ubuntu 安装包与校验文件
├── rust/                    # Windows / Rust (Win32 + Direct2D/DirectWrite + WinHTTP)
│   ├── build.ps1            # 构建 Release、复制 Assets 并清理 target 缓存
│   ├── Cargo.toml
│   ├── Cargo.lock
│   └── src/
├── ubuntu/                  # Ubuntu / Avalonia 11
│   ├── build.sh             # 在 Ubuntu 构建便携包
│   ├── build.ps1            # 在 Windows 跨平台发布 Linux 包
│   ├── build-deb.py         # 交叉打包 Debian .deb
│   ├── install.sh           # 发布包中的用户级安装入口
│   └── src/Yijian.Ubuntu/
├── shared/
│   ├── Yijian.Core/         # Ubuntu 核心库与共用 en-US 翻译资源
│   └── Assets/              # 图标、五言七言诗库和字节索引
└── .github/workflows/       # Windows(Rust) 与 Ubuntu 构建工作流
```

`.gitignore` 已排除构建缓存、本地运行产物、状态文件和密钥文件。

## 功能

- 添加、修改、复制、直接删除任务，创建多层子任务；支持**双击任务标题直接编辑**；“我的任务”数量右侧的撤销按钮可按操作倒序连续撤销重命名和删除，删除撤销会恢复子任务。
- **同级任务标志**：主任务（第 0 级）保持纯净底色与鼠尾草绿竖条标识，1–4 级子任务分别使用冷青、暖沙、淡紫、珊瑚红的柔和底色、边框色与右侧圆角竖条标志（超过 4 级在子任务色板间循环），浅色与深色主题实时适配。
- 点击任务文字或右侧三角展开、收起子任务；拖动左侧手柄放到卡片中央设为子任务，放到上、下边缘作为同级任务插入，也可跨层级移动。
- 完成主任务同时完成全部子任务；取消完成子任务会重新打开祖先。完成项排在未完成项之后，同级完成项按最近完成优先排列。
- “我的任务”右侧切换显示已完成任务。支持紧凑布局、深色主题、窗口拖动与托盘。
- **小便签**：按快捷键（默认 `F2`，支持失焦全局快捷键及 `--open-note` 启动参数）或点击顶部 `✍` 按钮可打开多个独立便签窗口；支持多行文字、`Ctrl+V` 粘贴图片及 `Ctrl+S` 另存为 `.md`（自动导出同级图片文件）。便签内容与图片仅保留在内存中不自动写入磁盘。
- 设置中选择简体中文或 English，保存后立即生效。
- 每次启动从本地诗库随机读取一联五言或七言诗；点击诗句右侧 `↻` 按钮可随时手动换一句。通过小索引按需读取单条，不把整个诗库载入内存。
- **AI 伙伴**：填写兼容 Chat Completions 的 URL、模型名称和 Key（支持 tool calling），可陪聊、拆解或调整任务，并支持本轮修改一键撤销。

## Windows（Rust 原生版）

下载 `YijianTodo-0.1.5-windows-x64-rust.zip` 解压后运行 `一件Todo.exe`，确保旁边的 `Assets` 目录与 exe 放在一起。无需管理员权限，无需安装 .NET。

从源码构建需要 Rust 工具链（MSVC）：

```powershell
.\rust\build.ps1
```

脚本会编译 Release 版本、输出 `rust/一件Todo.exe` 与 `rust/Assets/` 并自动清理 `rust/target/` 缓存。

## Ubuntu

从 [GitHub Releases](https://github.com/mixwcat/ToDo/releases/latest) 下载 `YijianTodo-0.1.5-ubuntu-amd64.deb`：

```bash
sudo apt install ./YijianTodo-0.1.5-ubuntu-amd64.deb
```

精简版 `YijianTodo-0.1.5-ubuntu-amd64-lite.deb` 共用系统 `dotnet-runtime-8.0`。安装后从应用菜单启动，或执行 `yijian-todo`。卸载：`sudo apt remove yijian-todo`（保留用户任务与密钥环）。

从源码打包：

```powershell
# Windows 上直接交叉生成 .deb
python ubuntu/build-deb.py --version 0.1.5
python ubuntu/build-deb.py --version 0.1.5 --lite

# 或生成便携压缩包
.\ubuntu\build.ps1
```

```bash
# Ubuntu 上构建便携包
bash ubuntu/build.sh
```

## 数据与 AI Key

| 平台 | 任务与偏好 | 可选记住的 Key |
|---|---|---|
| Windows (Rust) | `%LOCALAPPDATA%\YijianTodo\state.json` | 同目录 `key.dpapi`，Windows DPAPI 加密 |
| Ubuntu | `$XDG_DATA_HOME/yijian-todo/state.json`，默认 `~/.local/share/yijian-todo/state.json` | 系统 Secret Service 密钥环，经 `secret-tool` 访问 |

保存使用临时文件和上次备份；损坏时保留原文件并尝试从备份恢复。支持 `--data-dir /absolute/path` 指定独立数据目录。

## 验证状态

- **Windows (Rust)**：`cargo test` 8 项核心与工具测试通过，Release 构建无警告，可执行文件 `2.2 MB`；隔离目录冒烟实测 Working Set 约 `32.3 MB`、Private Memory 约 `11.4 MB`、线程数 `10`。
- **Ubuntu (Avalonia)**：`dotnet build` Release 无警告通过；已在 WSL2（Ubuntu）中验证同级色标、双击改名、诗句刷新、`Alt+A` 快捷键、单实例 `--open-note` 路由与小便签渲染。
