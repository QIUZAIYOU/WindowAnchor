# WindowAnchor

让常用的窗口回到熟悉的位置。WindowAnchor 是一个只做窗口归位的 Windows 桌面工具：你摆好一次窗口，它记下显示器、位置、外框大小和窗口状态；下次重新打开这个程序时，新出现的第一扇主窗口会按规则摆放一次。

界面用原生 Tauri 2 WebView 实现，后端是 Rust。它不会启动应用，也不会把窗口内容、标题或屏幕画面写进配置和日志。

## 安装

从 [GitHub Releases](https://github.com/QIUZAIYOU/WindowAnchor/releases) 获取最新的 `WindowAnchor_<版本>_x64-setup.exe`，双击安装。当前安装包面向 Windows 10/11 x64，按当前用户安装，不需要管理员权限。

- 默认位置：`%LOCALAPPDATA%\Programs\WindowAnchor\WindowAnchor.exe`。
- 安装器会创建开始菜单快捷方式和桌面快捷方式，并在“设置 → 应用 → 安装的应用”登记 WindowAnchor。
- 缺少 WebView2 时，安装包内嵌的引导程序会静默补装；已安装的系统直接使用现有 WebView2。
- 仓库里的 `dist/` 是本地最近一次构建的输出，发布后的下载地址以 Releases 为准。
- 安装版是 Windows 图形程序，启动后只有主窗口或托盘图标，不会附带终端窗口。

## 记录与使用

1. 先把目标程序窗口移到想要的屏幕，调整到合适的大小和位置。
2. 在“窗口规则”点“记录当前窗口”。WindowAnchor 会隐藏 3 秒，此时切到目标程序；倒计时结束会记录前台窗口并弹出确认。
   也可以点“选择运行中的程序”，在列表里搜索并直接挑选已经打开的浏览器、编辑器或其他程序，不用切换窗口。列表按程序路径去重并显示当前状态；已有规则的程序会打开原规则，不会重复创建。
3. 核对目标显示器、普通窗口或最大化、X/Y/W/H 后选“保存规则”或“立即应用”。前者只写入配置，等下次重新打开；后者会保存这份规则，并马上调整当前窗口一次。已有同一程序的规则时，会并排显示新旧记录，由你决定是否覆盖。从列表选择时，初始位置取自那个窗口当前所在的屏幕和大小，可直接修改；单纯保存不会移动它。

规则页可以直接改目标屏、状态和 X/Y/W/H，也可以恢复那次捕获的快照。输入框是相对目标屏工作区左上角的像素值，越界或不是整数时不会保存。

- **保存规则**：只更新配置，不移动已经打开的窗口；之后重新打开程序时按新规则自动归位。
- **立即应用**：没有未保存的更改时，按现有规则调整当前窗口一次；有未保存的更改时先保存，再按新值调整。保存失败就不会应用；应用失败时，已经保存的规则仍然保留。

启动位置预览和实际规则一致：普通窗口显示保存的外框；最大化显示为铺满目标显示器的工作区，标签写明“最大化”，不显示缩放手柄。最大化规则里的 X/Y/W/H 是以后手动还原窗口时使用的大小，仍然可以编辑。

立即应用只选目标程序当前的一扇窗口：优先它的前台窗口，否则取可见主窗口里最靠前的一扇。它不会为了应用而还原最小化窗口；程序没运行或只剩最小化窗口时会说明原因，不写运行记录。手动应用在监听暂停或规则停用时仍可使用，但不会改变它们的启停状态。窗口已经符合规则时只给提示，不写入，也不新增运行记录。

“显示设备”按 EDID 身份或稳定的 Windows 设备路径区分屏幕，展示真实比例拓扑。“运行记录”保存最近最多 500 条归位、适配、降级和失败事件，可按结果筛选，也可打开原始日志。

### 运行边界

- 只评估新打开的主窗口，类型为可见、无所有者的普通 Win32 / Electron 窗口。启动时已经打开的窗口、最小化后还原的窗口、切换最大化或普通状态的窗口，以及被移动、缩放的窗口都不触发规则。独占全屏、由系统宿主代持的界面不记录。
- 按程序路径区分一次打开会话。程序已经有一个存活的主窗口时，新开的第二扇窗口不处理；最后的主窗口关闭销毁后会话结束，下次重新打开的第一扇新主窗口才再次应用规则。最小化或隐藏到托盘的主窗口仍属于当前会话。
- 执行前先判断实时状态。普通窗口已经在目标屏的正确位置（容差 1 px），或最大化规则的目标窗口已经在目标屏最大化、已以全屏/无边框方式覆盖目标屏工作区，都属于已经合适：不调用任何显示、移动或缩放操作，只在诊断日志留下一行。
- 需要调整时只做一次：普通窗口一次定位；最大化直接一步设置目标外框并最大化，不会先缩成普通窗口再还原。之后只核对结果，应用坚持自己的位置或用户随后改变窗口都不会被反复扳回。
- 目标在线且布局没变时恢复记录的像素位置。分辨率、DPI 或排列改变时按新布局换算并收进工作区；目标屏离线时先临时摆到当前主屏，原规则不改写。
- 暂停只对本次运行有效，继续后只处理之后新打开的窗口。
- 上面说的是自动归位。“立即应用”是用户明确发起的一次性操作：目标窗口会先被登记为本次打开会话已见过的窗口，所以刚打开的窗口不会又被自动监听处理一遍；应用之后最小化、还原、移动或切回普通状态，仍不会触发自动规则。监听暂停时手动应用过的窗口，也会被恢复监听时的基线视为已有窗口。
- 有窗口打开、显示或关闭时由事件立即唤醒监听；另外约每 2 秒做一次轻量兜底核对，不再固定每 250 ms 轮询。
- 开机启动写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `WindowAnchor`，只启动当前用户的后台监听，随时能在设置里关闭。
- 默认“关闭窗口后留在托盘”。这时要点托盘菜单的“退出”才会停止监听；关闭该选项后，关闭设置窗口即退出程序。

## 卸载与数据

从“安装的应用”卸载 WindowAnchor，或运行安装目录里的 `uninstall.exe`。卸载器会先结束运行中的 WindowAnchor（包括托盘里的实例），再移除程序文件、开始菜单和桌面快捷方式、卸载登记以及本应用写入的 `HKCU\...\Run\WindowAnchor`。

**卸载默认保留用户数据**，界面也不提供删除数据的选项。规则、活动、备份和日志都在 `%LOCALAPPDATA%\WindowAnchor\`：

- `config.json`：规则、显示器身份、捕获快照和设置；升级旧版 v1 配置时在内存中补齐字段，首次保存才写入新版格式。
- `config.json.bak`：保存时的上一个版本；主配置损坏时会保留坏文件并从这个备份读取。
- `activity.jsonl`：运行记录，坏行会被忽略。
- `window-anchor.log`：诊断日志，超过 512 KB 轮转。记录程序路径、显示器名称、处理结果和错误，不记录窗口标题、文档内容或屏幕画面。

调试或测试可用 `WINDOWANCHOR_DATA_DIR` 指向另一个目录，避免读写真实配置。

## 在线更新与隐私

设置页可以手动“检查更新”，默认也允许自动检查。自动检查最多约每 24 小时一次，只在后台查询新版本，不会自动下载或安装。发现更新后先征求确认，下载与安装需要你再次点击；安装时由 Tauri Updater 校验发布签名，然后交给 NSIS 更新并重新打开 WindowAnchor。更新不会改动规则与活动。

这是唯一会联网的功能：平时规则、活动、日志都只在本机；检查和下载会连接 `api.github.com`，下载时还可能经 `github.com` 或 `objects.githubusercontent.com` 跳转。不会上传规则、窗口信息或日志。

仓库目前是私有的。有 `WINDOWANCHOR_UPDATE_TOKEN` 时，程序用 GitHub Releases API 找到最新版和 `latest.json`，再下载清单指向的 Windows 安装包。没有这个变量时，程序请求公开清单 `https://github.com/QIUZAIYOU/WindowAnchor/releases/latest/download/latest.json`；私有仓库对未认证请求返回 404，所以这种模式只有仓库公开后才能零配置工作。

令牌只用于运行时给更新请求加 `Authorization` 头，不写入配置、不发给渲染进程，也不进日志。

更新清单 `latest.json` 里的 Windows x86_64 包及其 `.sig` 由发版脚本生成。安装包没有 Authenticode 代码签名证书，Windows 可能显示未知发布者或 SmartScreen 提示；这是发布者信誉问题，与更新包的 minisign 校验是两件事。

## 从源码构建

需要 Windows x64、Rust 稳定工具链、`cargo-tauri` 2.x（与锁文件配套使用）和 Python + Pillow（只有重新生成图标时需要）。界面是 `ui/` 下的原生 HTML/CSS/ES modules，没有 Node 构建步骤。

```powershell
# 后端单测；真实 Win32 窗口测试会短暂创建窗口
cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
# 发布构建：同时生成 NSIS 安装包和更新签名
cargo tauri build
# 可选：只验证前端语法
node --check ui/app.js
```

产物默认在 `src-tauri/target/release/bundle/nsis/`。`.cargo/config.toml` 为 MSVC 开启静态 CRT。

## 发版

`scripts/release.ps1` 先核对 `src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.lock` 的版本一致，再跑语法检查和 Rust 单测，读取本机签名密钥完成构建，组装 `latest.json` 并复制到 `dist/`，最后推送标签并用 `gh` 创建或更新 GitHub Release。仓库可见性不会被脚本修改。

```powershell
# 先修改上述三个地方的版本，并在 docs/releases/v<版本>.md 写发布说明
cargo check --manifest-path src-tauri/Cargo.toml   # 让 Cargo.lock 记下新版本
git add -A; git commit -m "release: v<版本>"; git push origin main
.\scripts\release.ps1 -Version <版本>                # 测试、签名构建、标签、上传
.\scripts\release.ps1 -Version <版本> -BuildOnly     # 只本地构建，不打标签不上传
```

签名密钥只放在本机 `%USERPROFILE%\.config\window-anchor\`：`updater.key`、`updater.key.pub`、`updater.password`。对应公钥写在 `src-tauri/tauri.conf.json` 的 updater 配置里。私钥和密码不在仓库、不在构建产物里；脚本不会打印它们。`scripts/nsis/` 固定了 Tauri CLI 2.12.4 的简体中文 NSIS 模板，只改了当前用户安装目录、移除了卸载时删除数据的入口，并通过 hooks 让卸载先结束托盘进程、安装后始终有桌面快捷方式。

## 目录

- `src-tauri/src/`：Rust 后端。`model` 处理规则与按布局适配，`platform` 读取显示器身份并移动 Win32 窗口，`watcher` 处理新窗口，`commands` 暴露给界面，`store` 负责原子持久化，`updater` 处理签名更新。
- `ui/`：8 个界面状态的实现、图标 sprite、设计 tokens 和少量生产态样式补丁。
- `design/window-anchor/`：定稿的静态设计稿，供对照。
- `assets/` 与 `scripts/make-icon.py`：应用图标源文件与生成脚本。
- `src-tauri/tauri.conf.json`、`capabilities/default.json`、`icons/`：Tauri 应用配置与权限。

MIT © QIUZAIYOU
