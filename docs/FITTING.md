# 参考拆解与多阶段拟合

这套流程先分析参考图，再用 Studio 的图层、发射源和曲线搭一个可编辑工程。可以只借用覆盖范围和节奏，例如让新的绿色毒雾沿用一个 249 帧动画的扩散范围。二维参考缺少深度、遮挡面、密度和真实灯位，返回值均为可检验的视觉估计。

## 先看结果，再决定如何修改工程

把素材放在 MCP 工作区。`path`、`palette` 都用工作区相对路径。支持 PNG、数字顺序 PNG 文件夹、GIF、APNG、TS SHP 配 PAL，以及 `reference_profile` 工具保存的完整 JSON。`reference_export` 导出的表格、拆解报告和工程 JSON 不属于这种输入。

从当前工程开始时，先用 `project_get` 读取工程和 `revision`，再用 `parameter_list` 查可调参数。推荐先调用只读工具 `reference_decompose` 看哪些信号有证据，再调用 `effect_match` 并设 `dry_run=true`。确认后去掉 `dry_run`，传入刚才的 `if_revision`。工具会在一次可撤销操作中修改工程。新工程另存到 `project_save` 指定的工作区路径。

以下示例是命令行批处理步骤。把内容保存为工作区的 `fit.json`，执行 `OreoFX-MCP.exe --batch fit.json --root .`。脚本在独立会话中生成新工程，输出文件名需尚未使用。

```json
[
  {"name":"reference_decompose","arguments":{"path":"爆炸序列","fps":30}},
  {"name":"effect_match","arguments":{"path":"爆炸序列","fps":30,"mode":"generate","family":"explosion","size":768,"seed":212,"fit_iterations":2,"samples":10,"width":192,"preview":true},"out":"拟合抽帧.png"},
  {"name":"project_save","arguments":{"path":"参考爆炸.json"}},
  {"name":"preview_animation","arguments":{"format":"apng","width":256,"count":40},"out":"拟合预览.apng"}
]
```

`out` 在这里是批处理步骤的图像输出项。MCP 直接调用时用 `preview=true` 接收 PNG，图像按 `fit.sample_frames` 从左到右、从上到下排列。最后建议用 `reference_compare` 的 `pair`、`overlay` 或 `difference` 检查起爆、峰值和尾帧，再用 `analyze_quality` 和 `export_validate` 检查完整分辨率、边缘和透明度。

### 只对齐范围和 249 帧

先打开自己设计的烟雾工程。在同一个会话中调用 `effect_match`，传入以下参数。

```json
{
  "path":"参考/扩散.shp",
  "palette":"参考/扩散.pal",
  "mode":"adapt",
  "features":["bounds","timing"],
  "frames":249,
  "reference_scale":0.5,
  "fit_iterations":2,
  "preview":true,
  "dry_run":true
}
```

`reference_scale=0.5` 表示参考图每两个像素对应输出图的一个像素。想保留原素材像素尺寸，改为 `1`。省略它时，按参考画布长边等比缩放并居中，短边留透明区。只选择这两项时，估计和候选搜索目标仅使用范围与透明度随时间的变化，不读取参考色卡、火烟分类、分支或独立事件来改造现有设计。重排总时长会同步伸缩未锁定的时间轴。

### 选择输入信号

| `features` 值 | 能测量的内容 | 用途 |
|---|---|---|
| `timing` | 各帧起始时间、覆盖量、峰值和显隐 | 时长、淡入淡出、强度包络 |
| `bounds` | 可见宽高、透明度加权中心、触边 | 相机缩放、横向和纵向偏移 |
| `colors` | 平均色、亮暗色、亮度斜率 | 色卡与主光的投影方向 |
| `material` | 暖色高亮与中性暗部的比例 | 火焰、烟雾与转烟时刻 |
| `shape` | 环形、轮廓突起、碎片 | 波环、共享喷口方向和粒子发射 |
| `motion` | 图像块的平均位移 | 估计风向与升力，屏幕 Y 正向朝下 |
| `events` | 起始、闪光、峰值、消失等离散事件 | 多阶段延迟和液体脉冲 |

不传 `features` 时使用全部可用项。原始图像和已保存的测量文件共用这一筛选规则。先前只保存了 `bounds` 和 `timing` 的文件，之后无法补回颜色、明暗空间分布或火烟分类。读取原始像素时还会检查遮在火球背后的地面环、暗烟中的小亮点，以及中性色区稳定的亮度梯度。保存的测量文件缺少这些额外像素证据，主光返回 `unknown`。

### 输入和输出控制

| 参数 | 设置 |
|---|---|
| `path` | 必填。传单张带编号的 PNG 且 `sequence=true` 时查找同序列帧，文件夹按序号加载 |
| `palette` | SHP 可指定工作区内的 PAL，省略时查找同名色盘 |
| `threshold` | Alpha 阈值 1–255，默认 4。草稿复测沿用同一阈值 |
| `black_matte`、`matte` | 可选扣除纯黑或指定 RGB 底色，二选一。不会因角落同色就自动扣底 |
| `mode` | `generate` 重建场景，`adapt` 在当前设计上修改。选择全套信号或显式指定新类型时默认重建，只选部分信号时默认修改当前设计 |
| `family` | `auto`、`explosion`、`smoke`、`wave`、`energy`、`splash`、`underwater`、`jet`。指定新类型须使用重建模式。这里的 `jet` 表示液体喷射 |
| `frames`、`fps` | 输出 2–20480 帧，1–300 fps。选择时间信号时默认沿用参考帧数并按总时长估算整数帧率。PNG 序列和 SHP 缺少帧率时使用工程帧率或传入的 `fps` |
| `size`、`seed` | 方形边长 256、384、512、768、1000 或 1024。种子 0–999999。默认使用当前工程设置 |
| `reference_scale` | 0.001–1024，单位为输出像素／参考像素，需要 `bounds` |
| `strength` | 0 以上至 1，默认 1。调节连续参数和新曲线的混合强度，时长、类型等离散选择照常生效 |
| `keys` | 3–64，默认 14。每条新拟合包络的关键帧预算，已有姿态关键帧及模板自带的控制点另外保留 |
| `fit_iterations` | 0–3。有范围且输出不超过 192 帧时默认 1，其余默认 0。0 且不要求预览时只做 CPU 估计 |
| `samples`、`width` | 4–24 个采样点，默认 8。抽帧宽度 64–320，须为 8 的倍数，默认 160 |
| `preview`、`dry_run` | 分别控制预览图和试算。试算仍需可写会话，但不提交工程，也不占用撤销记录 |

已保存的测量文件固定了底色、色盘、阈值和帧列表。需要改动这些选项时回到原始素材。单图无法测量时序，默认保留工程时长并只比较一个代表帧。变帧率 GIF、APNG 按首尾样本的起始时间映射中间帧。输出时间轴为整数帧率，重复或跳过个别源帧是正常现象。短于 8 帧的动画使用 8 帧内部时间轴，导出范围仍是所选帧数，例如 7 帧对应 `first=0,last=6`。

## 工程会生成什么

- 爆炸按明显回落后重新上升的峰值估计点火阶段，最多增加两次延迟起爆。热核、烟雾和发光使用不同曲线，允许从火焰过渡到烟雾。检测到波环或分离亮点时添加对应独立层。持续的放射方向最多转成四个共享体积喷口，可分别调位置、速度和强度。
- 单独的 `wave` 使用腾空白烟，可编辑半径、升起高度、宽度和强度。`energy` 会参考覆盖率和形状，选用能量穹顶，或带环形雾源的电流及旋转粒子。
- `splash`、`underwater`、`jet` 使用原生液体层。二次脉冲换算成液体源时间。水下闪光、泡沫和电弧可能互相混淆，已知题材时建议直接选择类型。
- `adapt` 保留图层结构，优先调整主效果和全局相机。只有一个启用的液体层且主效果关闭时，也支持修改该液体的色卡、时间包络和脉冲。复杂合成中的各独立图层不会被逐一重建。锁定主效果会阻止修改，重建场景前须解锁将被替换的图层。

## 读懂测量和验证结果

`reference_decompose` 返回 `oreofx.decomposition/1`。`range`、`peak_frame` 和 `envelope` 的帧号都从零开始，属于原始参考。每项 `confidence` 表示启发式证据强度，不能用作统计概率。`angles_clockwise_from_up_deg` 以屏幕上方为 0°，顺时针递增。`main_light.sun_degrees` 依据工程仰角和前半球高位光假设推算。平涂、自发光、逆光、严重裁切、抖动仿色都会降低可信度，遇到 `unknown` 时沿用已有灯光。`uncertainty` 会列出当前素材需要人工确认的地方。

`effect_match` 返回 `analysis`、`project` 摘要、建议观察的 `focus_frame`、`fit` 和可选的 `next`。完整工程通过 `project_get` 或 `project_save` 读取。`dry_run` 还会附上精简差异。工程只携带可编辑的数值和本地生成的发射场，不嵌入参考图片、文件路径或来自测量文件的程序。

- `fit.verified=true` 表示确实渲染并测到了有效样本。`weighted_error` 越小代表所选指标越接近，不能换算成视觉相似度百分比。详见 `mean_absolute_errors`。
- `proposed` 是初步方案，`current` 是可比较的已有工程。输出范围、帧率、尺寸、种子相同时，修改模式可以先复测原稿。`initial` 是选定的迭代起点，`trials` 逐次记录是否采纳，`best` 是最终保留的结果。原稿已经足够接近时保留，见 `kept_current` 和 `close_enough`。
- 采用 128 网格草稿，在起始、峰值、过渡和尾段抽样。单轮校正以全局构图、亮度和火烟为主，后续轮次可在新工程中加入随时间变化的构图、透明度和亮度调整。只有有意义的改善才会被采纳。长于 512 帧时使用 `fit_iterations=0` 并关闭 `preview`，再分段查看或交给候选搜索。
- `not_rendered` 表示没有渲染。若默认草稿渲染不可用，`draft_unavailable` 会携带原因并保留 CPU 初稿。显式请求渲染失败会返回错误。`samples_empty` 表示所选帧没有可见结果，不能据此判定拟合成功。

### 继续做候选搜索

在已经应用拟合的工程上，把 `next.name` 及 `next.arguments` 传给 `optimize_parameters`。数值目标只含所选信号，包含逐帧尺寸、重心、覆盖量、颜色或火烟指标，不会再次打开参考文件。`next` 为 `null` 时没有合适的可搜索参数。候选目录名基于工程指纹，重复执行前改为新的 `path`。候选搜索的通用测量阈值为 4，自定义透明阈值时应以 `effect_match` 同阈值复测和最后的逐帧检查为准。

批处理会等待搜索完成。MCP 交互调用请轮询 `render_status`，再用 `review_get` 查验候选图和偏差。对原始网格、全部方向及导出的 SHP 仿色效果分别做检查。

## 开发验证

`cargo test --release --offline --locked --lib -- control::fitting:: --include-ignored --test-threads=1` 包含需要图形适配器的无窗口测试。`node tests/fit_reference.mjs target/release/oreofx-mcp.exe test-output` 会在新建工作区渲染 APNG，验证原图与测量文件、试算、撤销、保存回读、只读限制和候选搜索。
