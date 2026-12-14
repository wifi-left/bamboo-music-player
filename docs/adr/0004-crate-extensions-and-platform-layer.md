# 扩展 crate 并统一平台层

为支撑接管与统一体验，向 `bamboo-native-ui` 增加通用能力：GDI 渲染的原始 HDC 绘制逃生口与原始窗口消息钩子（供旧绘制桥接和子窗口通知）、命名定时器与线程安全 `wake()`、窗口选项（无边框全屏切换、可调整大小的 owned 窗口、置顶/无激活/工具窗/任务栏显示/捕获保护、`ui_scale` 有效 DPI 缩放）以及 `PropertyGrid`/`Tabs`/列表控件能力扩展（设置行类型、多行/换行分类、封面/徽标/分组行等）。托盘、全局热键、菜单、文件/字体/消息对话框、tooltip、UIA 与 OLE 拖放全部改用 crate 平台层；颜色选择使用 `ColorWindow`（RGBA 支持 alpha 编辑），文件/字体/消息使用 crate 包装的原生对话框。单实例/IPC、快捷键解析与捕获策略、手柄策略、overlay 线程等应用逻辑留在父项目。crate 扩展先集中成一批带测试与文档的提交，再进入父项目 M1 桥接；crate 侧先本地提交，push 与否在交付时决定。

## Considered Options

- 只加最小 HDC 逃生口，其余用 `hwnd()` 直接改 Win32——与 crate 窗口状态管理不同步。
- 平台能力保留父项目实现——与 crate 窗口循环/注册冲突（热键、`RegisterDragDrop`、自定义唤醒消息）。
- 颜色继续用系统 `ChooseColorW`——无法统一主题与 RGBA/alpha 编辑。

## Consequences

父项目最终删除自建托盘、热键、菜单、UIA、OLE 拖放与原生 EDIT/LISTBOX 接线；crate 需补齐相关文档与回归测试，交付前确认 crate 提交是否推送到 `origin/main` 并同步父项目 gitlink。
