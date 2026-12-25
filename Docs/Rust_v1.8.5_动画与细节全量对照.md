# Serial Tool v1.8.5 WPF → v1.9.0 Rust 交互动画与视觉细节全量对照

本文档对照 `src/SerialTool.App/` 真实源码，逐项盘点 v1.8.5 的全部交互动画、缓动曲线、时长参数及视觉细节，确保 Rust（`egui 0.38`）实现与 v1.8.5 保持 1:1 一致（同时严格遵守 `LowPower` 省电模式 0ms 瞬切与稳态零空闲重绘）。

## 一、全部交互动画对照表

| 模块 / 交互 | v1.8.5 WPF 源码位置 | 目标属性与数值 | 时长 & 缓动 | Rust 实现对齐要点 |
|---|---|---|---|---|
| **顶栏 5 视图切换**（调试/终端/图表/模板/工具） | `MainWindow.xaml.cs:1240-1340` | 双层同时滑入/滑出：`travel=clamp(W*0.22,120,260)`，`outTravel=travel*0.65`；旧页 `X:0→-dir*outTravel` + `O:1→0`；新页 `X:dir*travel→0` + `O:0→1` | 旧 `230ms X / 190ms O`；新 `250ms X / 200ms O`（`CubicOut`） | `DualCrossSlide` 驱动方向滑入/淡入，严格裁切至宿主区域 |
| **左侧边栏折叠/展开**（`276 ↔ 54`，图 #1） | `MainWindow.xaml.cs:2346-2520` | 宽度 `276↔54`；收起时锁宽卡片左移 `curW-276` 并在 `140ms` 淡出、标题 `X:0→-14`/`180ms` + `O:1→0`/`140ms`、54px 图标窄轨延迟 `95ms` 后 `165ms` 从 `-10→0` 滑入淡入；展开时窄轨 `90ms/120ms` 快退、卡片延迟 `40ms` 后 `200ms` 淡入滑入；折叠按钮同步平滑居中；点击窄轨图标展开并 `220ms` 平滑滚动到对应卡片 | 宽 `260ms`；错峰双层同步交叠（无硬切跳变），全部 `CubicOut` | `SidebarCollapseAnim` 完整复刻错峰双层同步渲染 + 按钮位置插值 + 窄轨点击定位滚动 |
| **连接卡片表单切换**（串口/TCP/SSH，图 #2） | `MainWindow.xaml.cs:1572-1668` | `ConnFormHost`（`MinHeight=202`, `ClipToBounds`）双层同时滑入/滑出 + 高度平滑变形：`travel=clamp(W*0.36,58,110)`，`outTravel=travel*0.72`；旧表单 `X:0→-dir*outTravel` + `O:1→0`；新表单 `X:dir*travel→0` + `O:0→1`；高度 `startH→targetH` | 旧 `200ms X / 165ms O`；新 `220ms X / 185ms O`；高度 `220ms`（`CubicOut`） | `DualCrossSlide` 双层渲染旧/新表单（旧层非交互置底、新层交互置顶）+ `220ms` 高度插值 |
| **SSH 认证方式切换**（密码/私钥，图 #2） | `MainWindow.xaml.cs:1686-1760` | 双层同时滑入/滑出：`travel=clamp(W*0.34,48,96)`，`outTravel=travel*0.72` | 旧 `195ms X / 160ms O`；新 `220ms X / 180ms O`（`CubicOut`） | 同上 `DualCrossSlide` 裁切双层渲染 |
| **刷新串口图标旋转** | `MainWindow.xaml.cs:2994-2999` | `RotateTransform.Angle: 0° → 360°` | `420ms CubicOut` | 点击刷新触发矢量旋转动画 |
| **发送区行尾下拉框滑出/滑入**（文本↔HEX） | `MainWindow.xaml.cs:1767-1886` | `Width: 0↔targetW`，`TranslateX: -W↔0`，`Opacity: 0↔1` | 宽/位移 `220ms CubicOut`；淡入 `190ms CubicOut`，淡出 `160ms QuadIn` | 精确对齐 `190ms CubicOut` / `160ms QuadIn` 与裁切位移 |
| **信号线卡片滑出/滑入**（串口↔TCP/SSH） | `MainWindow.xaml.cs:1892-2026` | `Height: H↔0`、`Margin: 7↔0`、`TranslateX: 0↔-slideW`、`ScaleX: 1.0↔0.92`、`Opacity` | 尺寸/位移/缩放 `240ms CubicOut`；淡入 `220ms CubicOut`、淡出 `200ms QuadIn` | 已对齐高度/间距/左滑/缩放/淡入淡出 |
| **帧解析 / 会话日志折叠展开**（图 #7） | `MainWindow.xaml.cs:2032-2186` | `Height: 0↔targetH`、`TranslateY: -12↔0`、`Opacity: 0↔1` | 展开 `220ms / O 180ms CubicOut`；收起 `200ms CubicOut / O 160ms QuadIn` | 配合固定 6px 滚动条槽与无跳变自然高度测量，彻底消除展开/收起边框弹动 |
| **左侧 5 卡片拖拽排序** | `MainWindow.xaml.cs:2580-2960` | 整条标题栏 `Grab`/`Grabbing`；居中 `:::` 手柄悬停 `0.52→0.95` + `Fill` 底色；5px 抬起悬浮预览（`Opacity=0.90`, `Scale 1.0→1.015` `120ms`）；虚线落位槽 `200ms`；越中线邻卡实时位移 `200ms`；松手归位 `150ms`；上下 28px 自动滚动 | `120ms / 200ms / 150ms CubicOut` | 已在 `c87caf5` 完整同步 |
| **右侧发送工具抽屉开合 & 标签切换**（图 #4） | `MainWindow.xaml.cs:3900-4095` & `495-502` | 抽屉开合：`Width 0↔targetW` + `TranslateX 28↔0`（`260ms CubicOut`）+ `Opacity 0.25→1.0`（`220ms CubicOut`）/ `1.0→0.20`（`220ms QuadIn`）；`多帧发送 ↔ 自动应答` 分段滑块 `220ms CubicOut` + 内容区双层方向切换 | 抽屉 `260ms/220ms`；标签滑块 `220ms`；内容双层切换 `210ms/180ms` | 消除展开稳态切换宽跳动，补齐双层内容切换动画，并修正 `SegmentedControl` 悬停/描边样式 |
| **SegmentedControl 分段滑块** | `SegmentedControl.cs:113-116, 448, 588-625` | 白色滑块 `X` & `Width` 联动滑动，严格 `ClipToBounds`；悬停未选中项使用 `HoverBrush`（浅蓝微透明而非深灰 `Fill`）；滑块投影 `#18000000` + 极细描边 `#12000000` | `220ms CubicOut` | 修正 `hover_col` 为 `idx::HOVER`，修正滑块边框为超细腻 `#12000000` |
| **ToggleSwitch 开关** | `ToggleSwitchBehavior.cs:19-27` | 标准 `38×22`（滑块 `180/160ms`，轨 `160/150ms`）；紧凑 `30×17`（滑块 `160/150ms`，轨 `150/140ms`）；禁用态不可点击不拉伸 | `CubicOut` | 已 1:1 对齐 |
| **ComboBox / BaudCombo 下拉箭头旋转与弹层**（图 #3） | `DesignSystem.xaml:904-975`, `InlineBaudComboBox.xaml.cs:21-26` | 弹层宽度 `MinWidth = ActualWidth` 并按选项内容自适应紧凑收口（禁止撑满窗口）；箭头 `RotateTransform` `0° ↔ 180°` 平滑旋转 | `150ms CubicOut` 旋转；弹层淡入 `130-150ms` | 彻底修复 `styled_combo` & `inline_baud_combo` 宽度溢出，并实现矢量平滑旋转箭头 |
| **图表视图子页切换**（时序图/字段曲线） | `ChartViewPanel.xaml.cs:638-667` | 双层同时滑入/滑出：`travel=clamp(W*0.22,120,260)`，`outTravel=travel*0.65` | 旧 `230ms X / 190ms O`；新 `250ms X / 200ms O`（`CubicOut`） | 升级为 `DualCrossSlide` 双层平滑切换 |
| **工具箱子页切换 & 复制 Toast** | `HardwareNet/ProtocolUart/TimeAsciiToolPanel.xaml.cs`, `ToolsViewPanel.xaml.cs:353-378` | 子页双层滑入/滑出（旧 `180ms/150ms`、新 `210ms/180ms`）；Toast `150/160ms` 淡入上滑 → `1600ms` 静止 → `220ms` 淡出下滑 | `CubicOut` | 工具箱 7 工具与 3 个含子页工具全面对齐 |
| **浮层弹窗进场**（调色盘/更新/支持） | `UpdateFlyout.xaml.cs:78-86`, `SupportFlyout.xaml.cs:171-181` | `Opacity: 0→1`（`140ms`）+ `TranslateY: -6→0`（`160ms`） | `CubicOut` | 已对齐且保持互斥控制器 100% 确定性 |

## 二、本次重点修复的 4 类视觉/布局缺陷

1. **顶部标题栏外框与内部颜色不一致（图 #6）**：
   - **根因**：`iOS 浅色` 中 `BarBg = #E0F9F9FB`（88% 不透明度）。WPF 中其叠加在窗口 `MainBg (#F2F2F7)` 之上呈 `#F8F8FA` 洁白磨砂感；Rust 中 `eframe::App::clear_color` 未覆写，默认清屏色为近黑 `rgb(12,12,12)`，导致 `#E0F9F9FB` 与黑色混合呈暗灰 `#DEDEE0`，且底部分割线出现暗黑硬边。
   - **修复**：新增 `Palette52::composited_bar_bg(view_bg_idx)` 预合成 `BAR_BG` 与视图底色；覆写 `eframe::App::clear_color` 返回当前视图底色；顶栏 1px 分割线绘制在顶栏矩形内部 `bottom - 0.5` 并预合成 `SEPARATOR`。
2. **下拉框弹层过宽（图 #3）**：
   - **根因**：`styled_combo` 与 `inline_baud_combo` 在 `egui::Area` 内仅调用 `set_min_width`，导致 `ui.available_width()` 取到整窗剩余宽度（>500px）。
   - **修复**：按触发器宽度与最长选项文本宽度精确计算紧凑弹层宽度，设置 `set_width` + `set_max_width` 并对视口右边界钳制。
3. **过滤框及单行输入框文字偏上未垂直居中（图 #5）**：
   - **根因**：`egui::TextEdit::singleline` 在自定义高度胶囊/容器内默认顶部对齐。
   - **修复**：全局审计并统一为所有单行 `TextEdit`（含 `RxFilterPill`、`Ctrl+F` 查找条、终端查找条、所有 5 视图与浮层输入框）配置 `.vertical_align(Align::Center)` 与对称高度。
4. **启用「帧解析」「会话日志」时窗口/侧边栏边框弹动（图 #7）**：
   - **根因**：`egui::style::ScrollStyle::thin()` 虽设 `floating: true`，但 `floating_allocated_width: 6.0`，滚动条显现瞬间会从内容区扣除 ~10px 宽度，触发全部卡片右边框横向弹跳；叠加折叠区首次展开默认高度误差导致末端跳变。
   - **修复**：全局滚动条改为零占位浮层窄条（`floating_allocated_width = 0.0`, `bar_width = 5.0`），左侧卡片栈右侧恒定保留 `6px` 滚动槽（1:1 复刻 WPF `MainWindow.xaml` `<ColumnDefinition Width="6"/>`），且折叠动画同步实时测量高度，彻底实现 0.00px 横向弹动。
