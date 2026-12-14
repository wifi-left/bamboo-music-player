# M9：父项目接入 `bamboo-native-ui` 交接

> 面向：在父项目（`F:\codes\rust\mp3player`）里继续 M9 的 agent。
> 日期：2026-12-13。子模块侧最后提交：`b497f4f`（已 push 到 origin/main）。
> native-ui 侧里程碑：M0–M8 + P5（Linux 对等）全部完成，无未完成代码项。

## 0. 一句话结论

M9 的**默认范围**是把父项目里重复的几何/主题/颜色/绘制原语收敛到 crate，
并删掉 `src/paint.rs` 里的重复原语；**不是**把父项目的窗口/消息循环改写成
crate 的 `WindowBuilder`/`Host`/`Ui`。窗口接管是阶段 C，需单独决定。

---

## 1. 现状与前置检查（动代码前必须做）

### 1.1 native-ui 是 git submodule

- 路径：`native-ui/`；remote：`https://github.com/wifi-left/bamboo-rust-native-ui.git`
  （`.gitmodules`）。
- 父项目当前 pin：`30891d3`；子模块工作树：`b497f4f`（已 push 到
  origin/main）。`git submodule status` 开头的 `+` 表示工作树提交与父项目
  gitlink 不一致。
- **gitlink 策略**：父项目提交时 `git add native-ui` 会把 gitlink 更新到子模块
  HEAD。native-ui 自己的 `AGENTS.md` 规定**不 push**；父项目 `AGENTS.md` 授权
  直接 push `main`。两者冲突，**子模块是否 push 到 GitHub 需要用户决定**。
  只做本地集成可以先不同步子模块 pin；只要注意 `git status` 里的 `+`。
- 检查命令：
  ```powershell
  git submodule status
  git -C native-ui log --oneline -5
  git -C native-ui status --short
  ```

### 1.2 先记录基线（M9 验收要用）

```powershell
cargo build
cargo test
cargo run -- --self-test
cargo run -- --bench 3
```

记录 `--bench 3` 的 `ticks / frames / avg_paint / private`。父项目
`HANDOFF.md` 里 189/186/607us/28.0MB 是 2026-11-11 的旧数据，**重新测**。

注意：`--bench`/`--self-test` 不创建桌面歌词/迷你窗口（见
`docs/NATIVE_UI_EXPERIENCE.md` §2.22）；overlay 的验证要普通启动 + 手动。

### 1.3 只加依赖，先不写代码

父项目根 `Cargo.toml`：

```toml
[dependencies]
bamboo-native-ui = { path = "native-ui/crates/native-ui" }
```

- 父项目是单 package（没有 `[workspace]`）；crate 自己是一个 workspace
  （`resolver = "3"`、edition 2024），作为外部 path 依赖不冲突。
- crate 默认 feature 只有 `gdi`。Windows 构建**必须保留 `gdi`**。
- 不要启用 `wayland`（Linux 专用）；本集成不需要它。
- `windows` 0.62.2 与父项目同版本，feature 会合并（父项目是超集）。
- 加入依赖后立刻验证：`cargo build` 仍然 0 warning；
  `cargo tree -p bamboo-native-ui` 里没有 `wgpu`/`ash`。

---

## 2. 阶段 A：类型收敛（机械、低风险）

### A1 `layout::Rect` → `bamboo_native_ui::geometry::Rect`

crate 的 `Rect` 与父项目 `src/layout.rs` 的 `Rect` **字段完全相同**
（`left/top/right/bottom`），`new / width / height / contains(x,y) /
intersects / inset(dx,dy)` 也一致。`bamboo_native_ui::Rect` 是再导出。

建议把 `src/layout.rs` 的本地 `Rect` 定义删掉，改为：

```rust
pub use bamboo_native_ui::geometry::{Point, Rect, Size};
```

**唯一 API 差异**：`Rect::inflate` 从单参变成 `(dx, dy)`。

父项目当前有 **292 处 `.inflate(x)`**，需要改成 `.inflate(x, x)`。可用
`\.inflate\(([^,()]+)\)` 做机械替换，然后人工复核带嵌套括号的参数
（例如 `foo(a, b)`、方法链）。这是本次迁移最大的机械改动。

crate 的 `Rect` 还多了 `from_xywh / center / size / is_empty / intersect /
union / contains_point`，父项目可直接使用。

### A2 `theme::Palette` → `bamboo_native_ui::theme::Palette`

crate 的 `Palette` 字段与父项目 `src/theme.rs` **一一同名**（`background /
sidebar / player / cover / nav_active / accent / text / muted / divider /
row_selected / scroll_track / scroll_thumb / accent_text / search_bg /
button_bg / button_hover / button_pressed / button_active /
button_active_hover / explicit_border / nav_hover / row_hover / nav_pressed /
row_pressed / scroll_thumb_hover / card / panel / button_disabled /
text_disabled / play_button / play_hover`），只是类型是
`bamboo_native_ui::Color`，不是 `COLORREF`。

- `Color::to_colorref() -> u32`，返回 `0x00BBGGRR`。
- 父项目的 `COLORREF` 是 windows-rs 的 newtype，所以转换是
  `COLORREF(color.to_colorref())`。

**推荐（低风险，先做）**：保留父项目 `Palette` 的 `COLORREF` 形状，但**删除
颜色派生**，在 `App::palette()` 里用 crate 生成后投影：

```rust
let base = bamboo_native_ui::Palette::new(&crate_theme, dark);
Palette {
    dark: base.dark,
    background: COLORREF(base.background.to_colorref()),
    // ... 其余 31 个字段一一对应
}
```

这样 269 处 `pal.xxx` 读取不用动，颜色规则只剩 crate 一份。
**可选后续清理**：直接把 `Palette` 换成 crate 类型，在 GDI 调用处加
`fn cref(c: Color) -> COLORREF { COLORREF(c.to_colorref()) }`（约 269 处）。

`ThemeSettings`：父项目 `core::config::ThemeSettings` 继续作为持久化模型；
crate 的 `ThemeSettings` 是子集：

```rust
bamboo_native_ui::ThemeSettings {
    accent: config.accent,
    font_family: config.font_family.clone(),
    font_size: config.font_size,
    list_density: match config.list_density { /* Compact/Comfortable/Spacious */ },
}
```

父项目专有字段（`mode/background/background_image/blur_radius/...`）留在
config 侧，不要搬进 crate。

### A3 `ui::Interaction` —— 本阶段不要动

crate 里**没有** `Interaction` 这个类型；悬停/按下/焦点由 `Ui` 内部维护。
父项目的 `Target`/`Input`/`Interaction` 是应用特有的（7 处引用），在阶段 C
采用 `Ui` 之前**保留**。native-ui TODO 里“替换 `ui::Interaction`”是最终目标，
不是机械替换项。

---

## 3. 阶段 B：绘制原语（中风险）

crate 的 `Painter` 是**原语集合**（画到 `Canvas`），不是父项目那种绑定
`App`/`HWND` 的页面绘制器。公开原语：

```text
fill / frame / round_rect / round_rect_corners / round_rect_stroke / circle / text
body / small / title / brand / glyph / glyph_large / glyph_huge / ui_style
set_theme / set_palette / palette / settings
```

**复用方式（不需要接管窗口）**：

```rust
use bamboo_native_ui::painter::Painter;
use bamboo_native_ui::backend::windows::gdi::{GdiCanvas, GdiResources};

let mut resources = GdiResources::new();
let painter = Painter::new();
// 在父项目自己的后台 DIB/DC 上：
let mut canvas = GdiCanvas::new(hdc, &mut resources, scale, dpi);
painter.fill(&mut canvas, rect, color);
```

然后把父项目 `src/paint.rs` 里的**低层** `fill_rect / round_rect / circle /
文本` 改为调用 crate 的 `Painter`；保留页面级函数
（`draw_sidebar`/`draw_list`/...）。M9 的“delete duplicated paint primitives”
指这些低层原语，不是整个 `Painter`。

注意事项（父项目 `AGENTS.md` / `NATIVE_UI_EXPERIENCE.md` 已强调）：

- **不要**把 crate 的 GDI canvas 与 `ID2D1DCRenderTarget` 混在同一窗口表面；
  歌词/overlay 的 D2D 路径保持独立窗口。
- 歌词仍用 `IDWriteTextLayout` 的画法；crate 的 GDI `text` 只用于扁平 UI。
- crate 的 `Painter` 有自己的字体/画刷缓存（`GdiResources`），生命周期跟随
  窗口；不要每帧重建。
- 父项目的原生 `EDIT`/`LISTBOX` 仍由父项目维护；crate 不接管原生控件。

---

## 4. 阶段 C（单独决定，不属于默认 M9）：窗口/Ui 接管

crate 的 `WindowBuilder::new(host).run()` 自己拥有窗口、消息循环、脏区、
控件树；`Host` 的 `paint/event/resize/started/loaded/timer/...` 驱动它，
`PaintCtx` 提供 `Canvas`+`Painter`。

父项目有多窗口/特殊表面：主窗口、独立歌词窗口、桌面歌词/迷你播放器
（`WS_EX_LAYERED`）、可滚动歌词子窗体、原生 EDIT、播放设置子窗体。这些
不在 crate 的模型里。**全部接管等于重写**，风险远大于 M9。

建议：只有明确要做时才启动，且从**一个**页面或一个独立小窗口开始；
overlay/歌词子窗体永久保留为自定义 Win32 窗口。若不做，阶段 A/B 已经满足
M9 的“删重复类型/原语”目标，`Interaction` 与父项目 `Painter` 外壳保留。

---

## 5. 验收门槛（每一步都要过）

- `cargo build` 0 warning。
- `cargo test` 全绿（以当前输出为准；`HANDOFF.md` 里的 227 是旧数据）。
- `cargo run -- --self-test`：全页面、设置标签通过。
- `cargo run -- --bench 3`：与步骤 1.2 的基线对比，`avg_paint` 不回归，
  `private` 不显著上升。
- 手动：普通启动、切页面、hover/滚动、歌词/overlay 开关（bench 不覆盖）；
  局部重绘用**桌面截屏**验证（`NATIVE_UI_EXPERIENCE.md` §2.4），不能只看
  `PrintWindow`。
- `cargo tree` 无 `wgpu`/`ash`；`cargo tree -p bamboo-native-ui` 只有
  GDI/Windows 依赖。
- 提交：父项目 `AGENTS.md` 授权直接 push `main`，但先跑完上面的门槛。
  若更新了子模块 gitlink，先确认该子模块提交在 remote 可用（或明确只本地）。

---

## 6. 坑清单（按优先级）

1. **`Rect::inflate` 单参 → 双参**：292 处，机械替换后复核复杂参数。
2. **`Palette` 的 `Color` vs `COLORREF`**：`COLORREF(color.to_colorref())`；
   先做投影视图可避免改 269 处读取。
3. **`ui::Interaction` 没有对应类型**：本阶段保留，阶段 C 再说。
4. **默认 feature**：Windows 必须 `gdi`；不要开 `wayland`。
5. **`ThemeSettings` 是子集**：父项目 config 继续持有背景/模糊等专有字段。
6. **D2D/GDI 不混画**：crate 的 GDI canvas 只画 GDI 表面。
7. **子模块 pin**：父项目 `30891d3` vs 工作树 `54e1e85`；`git submodule status`
   的 `+`。M9 提交是否 push 子模块需用户决定。
8. **首次构建变慢**：crate 在父项目 `target/` 里编译（子模块自己的 `target/`
   不参与），首次会多编译 layout-core/quick-xml 等。
9. **`--bench`/`--self-test` 不创建 overlay**：桌面歌词/迷你播放器要手动验证。

---

## 7. 参考资料

- `native-ui/crates/native-ui/src/lib.rs`：公开导出（`Rect`/`Color`/`Palette`/
  `Painter`/`Ui`/`WindowBuilder`/`Host` 的准确路径）。
- `native-ui/docs/en/guides/platform-support.md`、`overview/architecture.md`、
  `feature-flags.md`、`custom-backend.md`；zh 镜像在同名 `docs/zh/`。
- `native-ui/docs/HANDOFF.md`（子模块内本地未跟踪，最新状态）、
  `native-ui/TODO.md` 的 M9 小节。
- `docs/WIN32_UI_PLAN.md`、`docs/NATIVE_UI_EXPERIENCE.md`：父项目约束与踩坑。
- crate 关键 API 速查：
  - `bamboo_native_ui::geometry::{Rect, Point, Size, Insets}`（`Rect` 字段
    `left/top/right/bottom`，`inflate(dx,dy)`）
  - `bamboo_native_ui::theme::{Palette, ThemeSettings, ListDensity,
    ACCENT_PRESETS, ACCENT_NAMES}`
  - `bamboo_native_ui::Color` / `Rgba`（`to_colorref`/`from_colorref`）
  - `bamboo_native_ui::painter::Painter`
  - `bamboo_native_ui::backend::{Canvas, Renderer}`
  - `bamboo_native_ui::backend::windows::gdi::{GdiCanvas, GdiResources}`
  - 阶段 C 才需要：`WindowBuilder`、`Host`、`Ui`、`PaintCtx`、`Widget`。

---

## 8. crate 侧现状（用于对照验证）

- Windows：677 lib tests + 各套件，0 warning，`--self-test`/启动冒烟通过。
- Linux X11：649 lib tests；Wayland（`--features wayland`）：647 lib tests，
  `scripts/wayland-smoke.sh` 通过；无头 sway 验证了 fractional scale 与
  xdg-foreign 对话框父窗口。
- 默认 feature 只有 `gdi`；crate 无 `wgpu`/`ash`。
- 子模块 HEAD：`b497f4f`（docs pass after `54e1e85`），已 push 到
  origin/main；上一个代码提交：`54e1e85`（xdg-foreign 对话框父窗口）。
