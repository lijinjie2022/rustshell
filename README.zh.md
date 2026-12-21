<p align="center"><img src="assets/logo.svg" alt="RustShell" width="120"></p>

<h1 align="center">RustShell</h1>

<p align="center"><b>用 Rust 重写的、macOS 风格的 Windows 外壳。</b><br>
顶栏菜单条、Dock 取代任务栏、原生文件管理器与原生设置应用——全部 Win32 + GDI 手绘，无任何 Web 运行时。</p>

---

## 界面截图

**整屏效果** —— 顶栏、Dock 与桌面图标一起看（图标是演示用的占位集合，不是真实机器的桌面）：

![整屏：顶栏、Dock 与桌面图标](assets/screenshots/desktop.jpg)

**真实机器** —— 同一套顶栏与 Dock 跑在真实桌面上，右侧是开发者实际会用的五个分组框（编译器与 IDE、办公文档、通讯社交等），左侧一列常用文档：

![真实桌面：顶栏、Dock 与五个分组框](assets/screenshots/desktop-real.jpg)

**顶栏菜单条** —— 任意程序的主菜单并入顶栏：

![顶栏，带并入的菜单](assets/screenshots/topbar.png)

**Dock** —— 固定应用、运行中应用与回收站同在一个胶囊里；悬停的图标会跃出并显示名称：

![Dock，悬停放大并显示名称](assets/screenshots/dock.png)

**设置** —— 原生 Win32 页面，不是 UWP 套壳：

| 个性化 | 任务栏 |
|---|---|
| ![个性化](assets/screenshots/settings-personalization.png) | ![任务栏](assets/screenshots/settings-taskbar.png) |

**关于** —— 版本、开发者、仓库、上游与许可证：

![关于](assets/screenshots/settings-about.png)

## 这是什么

RustShell 是 **[WinRust](https://github.com/Lemxy/WinRust) 的个人分支**，把 Windows 外壳改造成接近 macOS 的观感与操作方式，但仍然是纯粹的 Windows 原生程序：顶栏是一组用 GDI / GDI+ 绘制的 `WS_POPUP` 窗口，Dock 是带图标分组的圆角面板，文件管理器和设置应用都是自绘 chrome 的 Win32 窗口。

它不是给资源管理器套皮肤：顶栏取代任务栏，`rust-explorer` 可以取代文件管理器，设置应用把控制面板的页面换成了自己的原生页。

> **状态：** 公开的开发中分支，带版本发布。上游项目仍在活跃开发，本分支只是松散跟随。

## 这个分支改了什么

| 模块 | 改动 |
|---|---|
| **顶栏菜单接管** | 任意程序的主菜单都能并入顶栏——Win32 程序用 `GetMenu`，WinForms 菜单条用 MSAA（`IAccessible`），自绘菜单条走无障碍树。**不按应用名区分**，键鼠事件回投给宿主窗口。 |
| **顶栏窗口逻辑** | 跨显示器解析前台窗口；被遗弃的最大化窗口 1.8 秒内自动重新接管，记事本最大化不再丢菜单行、也不再阻塞 Dock 自动隐藏。 |
| **Dock** | 分组排列：快捷方式 \| 运行中 \| 回收站，中间竖杆分隔；26 px 图标、50 px 胶囊、悬停放大。 |
| **主题** | 16 套调色板（graphite / terminal / ruby / aurora / mist / win98 / win7 / GNOME / Ubuntu / KDE / macOS 浅深色 …）。自定义配色必须显式写 `colors.txt` 才生效——不会再污染原厂浅色主题。 |
| **rust-explorer** | 三行式顶栏：标签行 / 导航行 / 操作行。搜索框、`＋ 新建`、剪切/复制/粘贴/重命名/删除、`排序`、`查看` 下拉全部可用，驱动器卡片带 16 px 占用条。 |
| **rust-settings** | 新增原生「任务栏」页：自动隐藏、任务栏大小（小/标准/大）、图标大小（50–100%）、任务栏位置（顶部/左侧/右侧/底部），写入 `%ProgramData%\RustShell\*.txt` 并广播重绘。 |
| **控制面板** | 「任务栏和导航」（CLSID `0DF44EAA…`）改为打开原生设置页，不再是“这是 UWP 页面”的警告框；`6DFD7C5C…` 改为提示选项的新位置。 |
| **自动更新** | 指向**本仓库**，并使用**本分支自己的** ed25519 密钥签名。上游版本无法再覆盖本构建；本构建的版本也只有手动装过一次的人才能自动升级。 |

## 构建

需要：Windows 10/11 x64、Rust stable（edition 2024）、含 C++ 工作负载的 Visual Studio Build Tools。

```powershell
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"

cargo build --release -p topbar -p rust-explorer -p rust-settings
# 或者按安装顺序全部构建：
.\scripts\build-all.ps1
```

启动器（`plugin-launcher`）会把所有插件内嵌，因此一个版本就是一个 exe——见 `scripts/release.ps1`。

## 安装

从 [Releases](https://github.com/lijinjie2022/rustshell/releases) 下载 `RustShell.exe`，**以管理员身份运行**（它会替换外壳组件）。它是单个自带全部组件的 exe：支持“试用 15 分钟不安装”，也可以在 **自定义** 里逐项勾选组件。

每个发布同时带一个 `RustShell-v<版本>-win64.zip`：同一个 exe，加上它本来会自己解包出来的 `payload\` 目录、许可文件和文档。解压到任意位置直接运行 `RustShell.exe` 即可——exe 旁边有 `payload\` 时会优先用它，所以解压出来的目录本身就是一份完整安装。

## 更新

发布包带签名：`update-key.pub` 是本分支的公钥，私钥在 `%USERPROFILE%\.rustshell\update-signing.key`。只有携带对应公钥的构建才接受该发布，因此：

- 已安装的上游 WinRust **不会**自动升级成 RustShell，需要手动装一次；
- 0.9 系列（exe 还叫 `WinRust.exe`、清单格式也旧）同样不会自动升上来：手动跑一次 0.10，它会就地完成改名（见 `CHANGES.md`）；
- 已安装的 RustShell **不会**接受上游的发布包。

## 许可证

MIT 与 Apache-2.0 双许可，任选其一，与上游一致。归属声明见 [NOTICE.md](NOTICE.md)，相对上游的完整修改清单见 [CHANGES.md](CHANGES.md)（Apache-2.0 §4(b) 要求）。

**与微软、苹果均无关联。** “macOS”“Windows” 是各自权利人的商标；本项目不附带任何苹果的美术资源、壁纸或图标。
