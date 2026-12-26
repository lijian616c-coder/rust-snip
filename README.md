# RustSnip

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024_Edition-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows-0078D6.svg)](https://github.com/lijian616c-coder/rust-snip)
[![CI](https://github.com/lijian616c-coder/rust-snip/actions/workflows/ci.yml/badge.svg)](https://github.com/lijian616c-coder/rust-snip/actions/workflows/ci.yml)

**极速、纯净、零依赖的纯 Rust Windows 原生截图工具** —— 仅基于原生 Win32 GDI/Shell API（`windows-sys`）与最小化 PNG/JPEG 编码器构建，Release 单文件体积仅 **~520 KB**，常驻系统托盘、无黑框、零广告、零遥测。

> Ultra-lightweight pure-Rust native Windows screenshot tool (~520 KB single executable). Features dual global hotkeys for instant **copy-on-release** and **silent PNG auto-save**, native multi-monitor 4K Per-Monitor DPI v2 support, flicker-free double-buffered GDI rendering, and a 5× pixel magnifier color picker.

---

## 核心特性

### 双全局快捷键 · 框选松手即完成
- **截图并复制（蓝框，默认 `Alt + A`）**：按快捷键直接进入蓝色框选遮罩，拖拽松开鼠标左键**瞬间写入剪贴板**并关闭遮罩；同时写入通用 `CF_DIB`（24 位兼容位图）与 `PNG` 剪贴板格式，完美粘贴至微信、浏览器、Word、画图、VS Code 等所有应用。
- **截图并保存（绿框，默认 `Alt + S`）**：按快捷键进入翠绿色框选遮罩，拖拽松开鼠标左键**瞬间静默保存 PNG** 到默认截图目录（`%USERPROFILE%\Pictures\Screenshots`），自动创建目录并在同秒连拍时智能编号防覆盖。
- **智能防冲突与独立切换**：两组快捷键在托盘右键菜单可各自独立切换（复制：`Alt+A` / `Ctrl+Shift+A` / `F1`；保存：`Alt+S` / `Ctrl+Shift+S` / `F2`），启动时若默认键位被占用会自动回退到可用键位。

### 自由框选微调 & 精准视觉体验
- **自由框选模式**：右键托盘选择「自由框选（微调工具栏 / 另存为 JPG）」，提供悬浮操作工具栏、8 方向缩放手柄、选区整体拖拽移动、方向键 1px 微调（`Shift + 方向键` 缩放 1px）及原生「另存为 PNG/JPG」对话框。
- **双缓冲零闪烁渲染**：预计算原图与暗化遮罩 DIBSection + 离屏后备缓冲，单次 `BitBlt` 上屏，高刷屏依然丝滑无闪烁。
- **4K 高 DPI & 多显示器原生支持**：启动即启用 `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`，准确覆盖完整虚拟桌面（含负坐标副屏），工具栏、字体、尺寸角标与放大镜均随系统 DPI 自动等比缩放。
- **5× 像素放大镜与取色器**：实时展示指针中心 25×25 放大网格、桌面物理坐标与 `#RRGGBB` 色值，开始框选前按 `C` 即可一键复制色值到剪贴板。

### 极简托盘与纯净绿色便携
- **单文件即开即用**：内置程序化渲染的 32×32 ARGB 矢量托盘图标，无需携带 `.ico` 或额外 DLL，不写注册表。
- **贴心日常工具**：托盘右键一键打开默认截图目录、支持延时 3 秒截图（复制/保存）、单实例互斥防多开，并监听 `TaskbarCreated` 在 Explorer 重启后自动恢复托盘图标。
- **命令行辅助**：支持 `--check-screen`（查看虚拟桌面物理分辨率）和 `--capture-out <path>`（命令行全屏截屏输出 PNG/JPG）。

---

## 快捷键一览

| 操作 | 快捷键 / 鼠标 |
| :--- | :--- |
| 截图并复制到剪贴板（松手即复制） | `Alt + A`（可切换 `Ctrl + Shift + A` / `F1`）或单击托盘图标 |
| 截图并自动保存 PNG（松手即保存） | `Alt + S`（可切换 `Ctrl + Shift + S` / `F2`） |
| 一键全屏复制 / 保存 | 进入对应截图模式后按 `Ctrl + A` |
| 复制鼠标处 `#HEX` 色值 | 开始框选前按 `C` |
| 清除选区 / 取消截图 | 按 `Esc` 或右键点击 |
| 自由框选模式（右键托盘进入） | 拖手柄缩放 / `↑↓←→` 移动 1px / `Enter` 复制 / `Ctrl + S` 另存为 PNG/JPG |

---

## 项目结构

```text
rust-snip/
├── src/
│   ├── main.rs        # 入口、DPI V2 初始化、单实例锁与 CLI 模式
│   ├── tray.rs        # 系统托盘宿主、双全局快捷键与右键菜单
│   ├── overlay.rs     # 全虚拟桌面双缓冲框选遮罩、放大镜、工具栏与保存对话框
│   ├── capture.rs     # 多屏 GDI 捕获、裁剪、CF_DIB 与 PNG/JPG 编码
│   ├── clipboard.rs   # Windows 剪贴板（CF_DIB + PNG + Unicode 文本）
│   ├── icon.rs        # 程序化 32×32 ARGB 托盘图标生成器
│   └── win_util.rs    # UTF-16 转换、默认目录与防重名路径生成
├── scripts/
│   └── package-windows.ps1  # 编译测试并同步输出绿色便携版
├── docs/
│   └── 使用说明.txt          # 绿色版随附中文使用说明
└── .github/workflows/ci.yml # Windows CI 自动测试与构建
```

---

## 本地构建与打包

需要 Windows 环境与 Rust 工具链（`stable-x86_64-pc-windows-gnu` 或 `stable-x86_64-pc-windows-msvc` 均可零配置编译）：

```powershell
# 运行单元测试
cargo test

# 编译 Release 单文件（无控制台黑框）
cargo build --release

# 打包绿色便携版到指定目录（默认 .\dist\rust-snip）
.\scripts\package-windows.ps1 -OutDir ".\dist\rust-snip" -Launch
```

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
