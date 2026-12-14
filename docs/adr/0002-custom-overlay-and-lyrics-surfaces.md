# 保留覆盖层与歌词子窗体的自定义 Win32 实现

桌面歌词与迷你播放器继续作为独立线程的 `WS_EX_LAYERED` 顶层窗口（D2D/DirectWrite + `UpdateLayeredWindowIndirect`）；正在播放页与独立歌词窗口中的可滚动歌词继续作为同一 UI 线程中的 `WS_CHILD` 子 HWND（GDI 双缓冲，自管滚动、悬停、KTV 与点击跳转）。crate 不为它们新增分层顶层窗口或歌词控件能力。理由是分层每像素透明、D2D 卡拉 OK 裁剪与已调优的交互和 crate 的窗口表面模型差异大，迁移风险远高于收益。

## Considered Options

- 给 crate 增加 layered 顶层窗后把覆盖层也迁入——范围最大、渲染与交互回归风险高。
- 把可滚动歌词重写为 crate 自定义 Widget——KTV 填充、横向跟随与子窗口协议都要重做。

## Consequences

这两类表面长期保留两条 UI 实现栈，通过共享状态、唤醒钩子与 overlay 协议与主窗口协作；主窗口/独立歌词窗口仍以原生子 HWND 方式嵌歌词子窗体（`WS_CLIPCHILDREN` + 手动失效）。
