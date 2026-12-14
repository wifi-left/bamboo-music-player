# Bamboo Music Player — 待办交接

> 本文件只保留**未完成**事项。已完成的历史记录（M0–§32，2026-11-22 前）
> 见本文件的 git 历史；上一版完整记录可用 `git show HEAD:HANDOFF.md` 查看。
> 当前代码状态以仓库为准。最后清理：2026-12-13。

## 1. 进行的任务：阶段 C — 迁移到 `bamboo-native-ui`

规格与票据见 `.scratch/native-ui-phase-c/`（本地 issue tracker，已在
`.gitignore` 中忽略）：`spec.md` 与 `issues/01`–`14`。决策见 `GLOSSARY.md`
与 `docs/adr/0001`–`0005`。

- 子模块：`native-ui/`（remote `bamboo-rust-native-ui`）。工作树在 `6e0f4cc`
  （含 6 个本地未 push 提交：`bbfd74a` + M9 宿主扩展/平台层/tooltip 提交 +
  `6e0f4cc`）；父项目 gitlink 已本地更新到该提交，但 native-ui 提交**暂不 push**，
  交付时由用户决定。
- 已完成：票据 01（基线记录与 `bamboo-native-ui` path 依赖接入，默认 `gdi`
  feature）、票据 02（主窗口混合宿主接管：`WindowBuilder`/`Host`/`EventLoop`
  接管主窗口与消息循环，旧窗口过程经 `message_hook` 托管，旧绘制经
  `raw_gdi_dc` + `Painter::paint_into` 直接画进 crate 后缓冲）与票据 06
  （几何使用 crate `Rect`，292 处 `inflate` 改双参；调色板由 crate
  `Palette` 派生后投影为 `COLORREF`，删除重复颜色运算）与票据 03
  （同一 UI 线程 `EventLoop` 托管多窗口；独立歌词窗口与歌词编辑窗口改由
  `WindowBuilder`/`Host` 创建并保留旧逻辑桥接；播放设置浮层与歌词子窗体
  仍是主窗口的原生子窗体）、票据 04（对话框请求排队、`Host::dialog_finished`
  续体回放；文件/文件夹/字体/消息对话框与 ColorWindow 改用 crate 平台层，
  设置页/歌词/编辑器入口迁移；菜单弹出仍为旧 `TrackPopupMenu`，归票据 05
  迁移）、票据 05（全局热键、托盘、原生/右键菜单与 tooltip 均改由 crate
  平台层：`Host::hotkey`/`tray_event`/`menu_command`/`menu_event` 与延迟回放，
  菜单经 crate `Menu` 模型打开；crate 新增 `WindowHandle::set_application_tooltip`
  供旧页面注册 tooltip 目标，dwell/自动隐藏由 host 处理；移除了
  muda/tray-icon/rfd 依赖）与票据 08（新宿主下覆盖层/歌词子窗体接线验证：
  便携模式开启桌面歌词与迷你播放器可正常启动、D2D 软件目标发布，歌词子窗体
  行为保持；空闲实测约 0.02% 系统 CPU、私有内存约 8MB；`--self-test`/
  `--bench 3` 通过）。
  - 基线（2026-12-14，加依赖前）：`cargo build` 0 warning；`cargo test`
    273 passed / 0 failed / 6 ignored；`--self-test` painted=true, frames=3；
    `--bench 3` ticks=124 frames=124 avg_paint=616us private=18.1MB ws=40.9MB。
  - 加依赖后：build/test/self-test 通过；`--bench 3` avg_paint≈788–817us
    （同一环境重跑仍有波动，private 18.1MB 不变），`cargo tree` 无
    `wgpu`/`ash`。
  - 票据 02 后：build 0 warning、273 tests、self-test 通过；`--bench 3`
    avg_paint≈443–499us，private≈8.0MB（旧绘制缓冲合并到 crate 后缓冲）。
  - 票据 07 后：主窗口侧栏/页头标题区/播放条控件改由 crate `Ui` 承载
    （`src/shell.rs`：导航项、播放条图标按钮、音量/进度 `Slider`、封面/曲名、
    时间、toast、侧栏滚动条）；页面控制仍走旧绘制，但以不可见代理 Widget
    镜像进同一 `Ui` 焦点顺序/焦点环/UIA；旧 `Target` 外壳分支、`paint.rs`
    的外壳绘制与旧主窗口 UIA 树已删除；OLE 文件拖放改由 crate `Host` 回调
    接管并删除 `src/drop_target.rs`；crate 增加 `Slider::set_step` 与
    `Ui::clear_focus`。`cargo build` 0 warning；根 `cargo test` 275 passed /
    0 failed / 6 ignored；`cargo test -p bamboo-native-ui --lib` 656 passed；
    `--self-test` painted=true, frames=1；`--bench 3` ticks=123 frames=120
    avg_paint=395us private=7.8MB ws=32.0MB；桌面截屏验证了侧栏切页与播放/暂停
    点击后的界面重绘。

## 2. 待实机验证（功能已实现，未人工确认）

- 中文 / 日文 IME（原生 `EDIT` 未改动）。
- 混合 DPI 多显示器。
- 睡眠唤醒 / 音频设备切换 / 长时间播放。
- Explorer 真实 OLE 拖放（票据 07 已改为 crate `Host::drag_*`/`files_dropped`
  平台层，未手工从资源管理器拖入）。
- 键盘 Tab/方向焦点环与手柄界面导航（票据 07 已接到 crate `Ui`，当前测试机
  前台是游戏窗口，未完成人工按键/手柄实操）。
- 主窗口 UIA 树（已改用 crate `Host::a11y_nodes` 提供，未用读屏或 UIA 检查
  工具确认节点/焦点事件）。

这四项来自 §27.7 / §28.11 的验证表，之后没有新记录；代码侧没有已知阻塞。

## 3. 已知限制 / 可选优化（不阻塞当前工作）

- 模糊封面首次生成仍发生在 UI 绘制线程（一次，毫秒级），未后台服务化；
  只有未来支持超大 8K 客户区时才需要重新评估。
- `WDA_EXCLUDEFROMCAPTURE` 只对真实屏幕捕获生效；`PrintWindow` 类工具按设计
  仍能读到窗口内容，不能用来验收捕获保护。

## 4. 验证入口（每次改动后）

```powershell
cargo build                      # 0 warning
cargo test
cargo run -- --self-test         # 全页面 / 设置标签
cargo run -- --bench 3           # 与基线对比 avg_paint / private
```

- 局部重绘/焦点/overlay 的验收用**桌面截屏**，不要只看 `PrintWindow`
  （见 `docs/NATIVE_UI_EXPERIENCE.md` §2.4）。
- `--bench` / `--self-test` 不创建桌面歌词/迷你窗口；overlay 需普通启动手动验证
  （§2.22）。

## 5. 其他规划

- 未列入上面的长期规划见 [`docs/WIN32_UI_PLAN.md`](docs/WIN32_UI_PLAN.md)；
  踩坑与约定见 [`docs/NATIVE_UI_EXPERIENCE.md`](docs/NATIVE_UI_EXPERIENCE.md)
  和 [`AGENTS.md`](AGENTS.md)。
