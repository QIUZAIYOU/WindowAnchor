# WindowAnchor CPUI 迁移记录

主程序已从 Tauri 2 WebView 迁移为 CPUI 0.4.3 原生界面（CPU 渲染，不依赖 WebView2）；安装器也从 Tauri 重写为 CPUI 单可执行文件。完整通用迁移方法见 `D:\Github\docs\cpui-migration-guide.md`，本文件只记录本项目的结构、约定与本次迁移要点。

## 当前结构

- `crates/window-anchor/`：主程序（`WindowAnchor`）。核心模块 `model/platform/watcher/adskip/arrangement/autostart/store/activity/program/commands/state/capture/updater`；CPUI 界面在 `app.rs`、`dialogs.rs`、`page_rules.rs`、`page_displays.rs`、`page_activity.rs`、`page_settings.rs`、`overlay.rs`、`theme.rs`、`ui_helpers.rs`。
- `crates/window-anchor-sign/`：minisign 发布签名工具，兼容明文最小签名 key 与 base64 包装 key 文件。
- `installer-ui/`：CPUI 安装器（`window-anchor-setup`），内嵌 `assets/payload.exe`（构建产物，不提交）；支持图形安装/升级/修复、`--silent`、`--uninstall`、回滚。
- `design/`：旧静态设计稿，仅作对照；`src-tauri/`、`ui/`、`scripts/nsis/`、旧 JS 几何测试已删除。

## 构建与验证

- `cargo test -p window_anchor -- --test-threads=1`（105 项）
- `cargo build --release -p window_anchor`
- 复制 `target/release/WindowAnchor.exe` 到 `installer-ui/assets/payload.exe` 后执行 `cargo build --release --manifest-path installer-ui/Cargo.toml`
- `scripts/release.ps1 -Version <版本> -BuildOnly`：校验版本、跑测试、构建主程序与安装器、签名并生成本地 `latest.json`，不上传
- CUA（computer use）验证：主程序可用 `WINDOWANCHOR_TEST_UI=1` + `WINDOWANCHOR_DATA_DIR=<隔离目录>` 启动非提权测试实例；用 `pressKey`（Ctrl+1..4 切页、Esc）、accessibility `invoke`/`performAction` 操作原生控件，用 `Transform.Resize` 测最小窗口。

## 迁移经验（摘要）

- 能用 CPUI 原生控件（Button / Switch / Select / Segmented）就用原生：键盘可达、UIA 可测；自绘 Container 按钮只暴露 Text，CUA 无法触发。
- 预览画布要分两遍画：先画窗口本体（大窗口先画、高亮最后画），再画标签；标签用 `measure` 做角落候选避让，被遮挡就省略而不是截半个字。
- 画布 `p.text` 不会自动裁切；显示器名称放到独立 band 或半透明 chip，并用包围盒参与避让。
- CPUI 没有 margin collapse：卡片内表单列与底部操作栏分割线之间要显式 `pb(16)`，底栏 `py(16)`；只在最后一个 callout 上 `pb(2)` 会导致分割线贴住元素。
- 窄窗口下 5 个等宽输入会挤爆：X/Y/W/H 一行 + 底边距单独一行；数据卡片标题与操作按钮拆两行，避免标题被压成竖排。
- 自更新签名 key 文件是 base64 包装的 minisign 文本，签名工具要兼容解码；静默安装测试避免 `Start-Process -Wait`（会等待拉起的应用）。
- 不要用抢占系统鼠标的自动化脚本；用 CUA accessibility/键盘验证，必要时把控件改成原生控件。
