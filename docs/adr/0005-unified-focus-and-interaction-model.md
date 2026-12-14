# 统一到 crate Ui 焦点与交互模型

主窗口、独立歌词窗口和歌词编辑窗口的键盘焦点、Tab/方向导航、焦点环、UIA 焦点/节点与手柄界面导航统一使用 crate `Ui` 的焦点模型；自定义 Widget 实现 `a11y()` 并参与同一焦点顺序。父项目保留全局热键、快捷键解析/捕获、全屏组合键屏蔽、播放快捷键与手柄全局组合等应用层策略；`AGENTS.md` 中现有的焦点顺序规则（按视觉中心排序、设置分类切换清空焦点、设置首尾可继续移动、目录行按实际可见数量限制、播放条进入调整模式后才用方向键调值）移植为 `Ui` 焦点顺序/Widget 行为或必要的 crate 扩展。

## Considered Options

- 保留父项目 `App::focus_targets`/`on_key`/`move_focus` 自研焦点系统——两套焦点系统易不一致，交互升级有限。
- 标准控件用 `Ui` 焦点、自绘部分继续旧焦点系统——需要跨系统同步，复杂度高。

## Consequences

迁移完成后删除 `src/ui.rs` 的 `Target`/`Interaction` 与 `accessibility.rs` 的自建 UIA 树；焦点环观感统一为 crate 样式，调整模式的实线强调框在 Widget 内保持。
