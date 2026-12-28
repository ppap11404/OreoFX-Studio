# 视觉诊断、参考提取与游戏比例验收

先用 `reference_profile` 明确参考范围和节奏，再用 `analyze_quality` 看模拟。导出完成后对成品调用 `export_validate`，最后让 `scene_preview` 把实际文件放到地形和单位上。这样可以分清问题发生在生成、仿色、色盘量化还是挂点合成阶段。

这四个工具不会改工程、预设或历史。所有路径相对于本次工具会话的工作区。它们在只读会话中可直接返回报告或图片。需要保存时，在可写会话中指定 `out`，父目录须已存在，文件名须全新。前三项的 `out` 是完整 JSON，场景的 `out` 是独立 PNG 或 APNG。CLI 的 `--out` 单独保存工具返回的静态图片。

## 推荐的调用次序

假设已经有 `impact.json` 和 `source.png`。下面这些参数可直接用作同名 MCP 工具的 `arguments`。也可以写成 `steps.json` 并在该目录执行 `oreofx-mcp.exe --batch steps.json`。示例按 24 帧、30 fps、256 像素的工程编写。

```json
[
  {"name":"project_open","arguments":{"path":"impact.json"}},
  {"name":"reference_profile","arguments":{"path":"source.png","features":["timing","bounds"],"out":"size-time.json"}},
  {"name":"analyze_quality","arguments":{"width":256,"expect_fade":true,"out":"quality.json"}},
  {"name":"render_animation","arguments":{"path":"rgba.png"}},
  {"name":"render_shp","arguments":{"path":"sprite","half":true,"diffusion":30}},
  {"name":"export_validate","arguments":{"path":"sprite/FX.shp","source":"rgba.png","expected":{"format":"SHP","frames":24,"width":128,"height":128,"max_palette_rgb_mae":0.06},"preview":true,"out":"loss.json"},"out":"difference.png"},
  {"name":"scene_preview","arguments":{"path":"sprite","fps":30,"grid":true,"backgrounds":["grass","city","sand","night","snow","water"],"columns":3,"width":240,"height":180,"out":"terrain.apng"},"out":"peak.png"}
]
```

在 MCP 会话中，请等导出任务的 `render_status` 报告 `completed` 再验收。CLI 批处理会等待导出结束。查看工具响应里的 `valid`、`issues` 和 `mismatches`。工具能读完整份文件与成品符合验收要求是两个独立结论。

## 通用约定

- 帧下标从 0 开始，`first` 和 `last` 均包含端点。`stride` 为采样步长，最后一帧始终入选。`frames` 允许指定一组帧，工具会排序、去重，它和区间参数互斥。
- `start`、`count` 只控制报告里的 `frames` 分页，默认每页 32 条，最多 256 条。`next_start` 为空表示读完。分页不会改变全片统计或 `out` 保存的内容。
- `size` 为 `[宽,高]`。原点在画布左上方，向右和向下为正。`center` 是 Alpha 加权中心，左上角首像素的中心是 `[0.5,0.5]`。`bounds` 为 `[左,上,宽,高]`，两者在空帧都为 `null`。`radius` 为可见框长边的一半。颜色按显示空间 RGB 计，每通道 0 至 255。
- `threshold` 为测量采用的最低 Alpha，范围 1 至 255，默认 4。颜色、边界和覆盖量在测量画布上逐像素计算。参考和文件回读采用素材原始画布，模拟诊断采用请求的渲染宽度。比较不同尺寸时先按各自的画布宽高归一化。
- 参考可使用单个 PNG、APNG、GIF、一组连续编号 PNG 所在目录或 SHP(TS) 加 768 字节 6 位 PAL。给出某个编号 PNG 并设 `sequence:true` 可读取同名前缀的序列。SHP 默认找同名 `.pal`，也可用 `palette` 指定。`fps` 为无时钟文件提供播放帧率，范围 1 至 300，缺省取当前工程。动画文件保留实际每帧时长。

## `reference_profile` 生成可复用描述

直接传 `path` 得到完整特征集。选择 `features` 后，返回和写入的文件只含所选组。例如只比较爆炸范围和持续时间可选 `["timing","bounds"]`，不会引入颜色、形状、明暗或事件数据。需要去除已知纯色底时可设 `matte:[r,g,b]` 或 `black_matte:true`。估计的 `corner_matte` 仅供参考。

`out:"motion.json"` 写入 `schema:"oreofx.reference/1"`。后续将该文件作为 `path` 即可重新读取，仍能缩小 `features` 范围。若需要当时未提取的特征，请从原素材重建。描述保留画布、曲线与统计，不含素材路径和可执行内容。`frame_count` 始终是原素材总帧数，`frames[].frame` 为素材内序号，`source_number` 为原编号。

| 特征 | 单帧字段与单位 | 汇总和用途 |
| --- | --- | --- |
| `timing` | `time_ms` 从零累计，`duration_ms` 单帧时长。`coverage` 是可见像素的 Alpha 之和除以整幅面积与 255。`peak_alpha` 为 0 至 255。`visible_pixels` 为阈值以上像素数，`mean_alpha` 和 `opaque_fraction` 分别为这些像素的平均不透明度和完全不透明占比 | `first_visible`、`last_visible`、`peak_frame`、`peak_coverage`、`tail_ratio`。`profile.duration_ms` 是总时长 |
| `bounds` | `bounds`、`center`、`radius` 均按像素计，另含 `clipped` 与 `coverage` | `max_width_px`、`max_height_px`、`peak_center`、触边数和帧号 |
| `colors` | `mean_rgb` 为可见区加权均色。`highlight_rgb`、`shadow_rgb` 为最亮和最暗各 1/8 权重的颜色。`brightness`、`contrast`、`local_contrast`、`overexposed` 按 0 至 1 计 | `profile.gradient` 五档亮度色标，`summary.mean_rgb` 取覆盖峰值帧 |
| `shape` | `branches` 为明显径向突出数。`tips` 含从正上方顺时针的 `angle_deg` 及像素半径和突出长度。`complexity` 约为轮廓周长与等面积圆周长的比值。`specks` 为独立亮小块数，`ring` 为空心圆环置信指标 0 至 1 | `branches` 取活跃阶段最大值，`branch_frame` 标记对应帧 |
| `motion` | `flow_px` 为每帧有向平均位移 `[dx,dy]`。`motion` 为位移长度均值，`drift` 为重心位移，均除以画布长边和帧间隔。`tracked` 为可信跟踪块数。`expansion_px_s` 为宽度一半的变化速度，`rise_px_s` 向上为正。`change`、`flicker` 按 0 至 1 计 | `motion` 汇总有可靠跟踪的区间，`tracked_intervals` 给出区间数。`loop_ratio` 和 `seam_delta` 用于复核衔接 |
| `material` | `fire` 与 `smoke` 均为 0 至 1 的可见区颜色估计。前者偏暖亮，后者偏中性低饱和。白闪、蓝焰、染色烟雾需要人工结合素材判断 | `fire_peak_frame`、`smoke_peak_frame` 按各自占比与覆盖量的乘积定位 |
| `events` | 顶层 `events` 按时间排序，每项有 `kind`、`frame`、`time_ms` 和 `signal` | 起止、最大覆盖、能量峰、暖色峰、暖色转中性色、中性色峰、环、碎点或闪光 |

`events` 的 `onset` 与 `last_visible` 按峰值覆盖量的 0.5% 定位，可避开零星尾点。`peak_coverage` 是最大覆盖，`peak_light` 是亮度与覆盖量乘积的峰值。`warm_peak`、`warm_to_neutral`、`neutral_peak` 是颜色阶段。`ring_onset`、`speck_onset` 与 `flash` 各自给出环指标、独立亮点数和相对邻帧的亮度增量。事件是定位建议，不能证明三维物理状态。

## `analyze_quality` 找到问题帧

```json
{"frames":[0,2,4,8,15,23],"directions":8,"width":256,"looping":false,"expect_fade":true}
```

默认分析当前工程导出区间，`width` 默认 256，允许 64 至 1024 的 8 倍数。`draft:true` 使用 128 模拟网格。验收请保留原网格，也可传 `layer` 单看一个可导出的图层。`directions` 支持 1、8、16、32，默认当前方向。若阶段或供能曲线变化快，建议连续检查峰值前后各几帧。

`frame_count` 和 `samples` 表示实际测量帧数，`project_frames` 为工程总数，`sampled` 指出是否仅测量部分导出区间。`score` 从 100 开始扣除 `issues[].penalty` 并限制到 0 至 100，可用于相同目标、画布、网格和采样策略下的候选排序。每条问题含 `code`、`severity`、`frame`、`value` 和处理建议。分数是规则筛查结果，最终需看图。

| 检查 | 如何解释 |
| --- | --- |
| `empty`、`clipped`、`faint` | 没有可见像素、阈值以上像素触及画布边缘，或全片最高 Alpha 小于 24。触边提示可能裁切，不能单凭它断言素材已经损坏 |
| `white_clip`、`flat_mass` | 近白像素要求三个通道都至少 245 且 Alpha 至少 64。活跃段近白比例超过 18% 会提醒。大面积、低明暗变化且缺少轮廓细节的区域会提示复核，白色冲击波或规则能量球可保留原设计 |
| `centroid_jump`、`pulse`、`hard_cut`、`interior_gap`、`static` | 重心单帧移动超过画布长边 12%、连续三帧出现高反差往返变化、突然消失、中间断帧及多帧几乎静止。瞬发炮火和闪电需结合意图判断 |
| `tail` | 非循环且要求淡出时，末帧覆盖量除以峰值超过 5.5% 会提醒。默认仅在检查到工程末帧且工程不循环时启用。可指定 `expect_fade` |
| `loop_seam` | `looping:true` 下比较首尾变化和普通相邻帧变化。比值 `loop_ratio` 超过 2.25 且绝对差 `seam_delta` 大于 0.035 时提示。非连续采样、少于三帧或完全静止不计算比值 |
| `direction_anchor`、`direction_extent` | 通过一阶正余弦拟合各面峰值重心，允许偏心炮口随视角形成椭圆轨迹。`anchor_max_residual_px` 超过画布宽度的 7.5% 时提醒。`width_cv` 为各面最大宽度的标准差除以均值，长条喷射可能自然偏大 |

`contrast` 为可见区亮度标准差，`local_contrast` 为临近可见点亮度差。`overexposed` 是活跃段最严重一帧的比例，`mean_overexposed` 按覆盖量加权。活跃段计入覆盖量达到峰值 6% 的帧。`tail_ratio` 和 `peak_coverage` 均按 Alpha 加权面积计算。`clipped_frames`、`gap_frames` 仅列前 64 条，完整数量见对应 `*_count`。

轮廓和运动在长边最多 112 个采样点的预乘网格上分析。分支用 72 个扇区检测突出轮廓，不能直接表示发射器数量。光流使用稀疏双向 5×5 块匹配，超过搜索范围、透明区域和低纹理区可能无法跟踪。`tracked:0` 时不能用零向量推断物体静止。`change` 混合预乘亮度和 Alpha 差，`flicker` 更关注 A、B、A 式的单帧反转。跳采可能错过真实闪烁。

多面报告用 `views` 列出各方向摘要，`worst_direction` 指向评分最低方向，`detail_direction` 指明分页 `frames` 来自哪一面。每面按相同标准测量，光源方向沿用工程设置。

## `export_validate` 回读成品

```json
{"path":"views/directions.json","compare_project":true,"expected":{"directions":8,"frames":24,"format":"APNG","width":256,"height":256,"fps":30,"max_premultiplied_rgb_mae":0.001},"preview":true,"index":5}
```

`path` 可指 APNG、PNG、PNG 序列目录、`FX.shp` 或含 `FX.shp` 的目录、含 `directions.json` 的目录或清单本身。方向清单逐项检查索引、步幅、方向角、旋转顺序、成员名、帧段和画布。工具会实际解码每一面，还会检查其动画时钟和播放次数的一致性。遇到损坏文件、截断、路径越界或无法配对时返回调用错误。

- `valid:false` 表示已解码但至少有严重质量问题或预期不符。`mismatches` 给出预期值与读回值，`invalid_directions` 列出未通过的面。`issues` 中的警告和提示供复核，默认不作为失败条件。多面报告优先返回未通过方向的逐帧详情。
- `expected` 可检查 `format`、`frames`、`width`、`height`、`directions`、`fps`、`looping`。`fade:true` 要求尾帧覆盖不高于峰值的 5.5%。需要预览循环接缝时设顶层 `looping:true`，这不改文件本身。`expected.looping` 检查文件自身的循环标记。
- `fps_source` 为 `file`、`manifest`、`argument` 或 `fallback`。SHP 与 PNG 序列不保存播放速度，提供 `fps` 可按约定速度验收。仅有工程缺省速度时不会宣称文件包含该速度。`file_looping` 在没有 APNG 循环标记时为 `null`。
- 使用 `source` 指向同一导出段的 RGBA 文件或 PNG 目录，或者 `compare_project:true` 用当前工程逐帧重渲。`source_first` 表示源里第一帧的下标。文件源默认从 0 开始并要求等长，显式传 `source_first` 后允许截取子段。工程默认从清单或工程导出起点开始。对齐只允许同尺寸或源画布宽高各为成品 2 倍。减半采用与 SHP 导出相同的 Alpha 加权 2×2 平均。
- 透明度统计给出 `opaque`、`partial`、`transparent` 像素数，`binary` 表示没有半透明像素。SHP 的 0 号索引固定透明。`palette` 的 `unique_visible_colors` 排除 0 号槽，`used_visible_colors` 统计重新解码后的不同可见颜色。未提供源时只报告读到的数据，不推测量化损失。
- `preview:true` 默认返回覆盖量最大的实际帧，也可给 `index`。有比较源时左侧是对齐后的源图，中间是成品，右侧用红色表示丢失的 Alpha、蓝色表示新增的 Alpha、绿色表示放大五倍的可见颜色差。预览图每栏最长边 384 像素，指标始终按成品完整尺寸计算。

`comparison` 及各帧的 `comparison` 解释如下。下面的误差以两图可见区的并集权重为基准，颜色量化误差单独按重叠区权重计算，避免透明边距拉低误差。所列 `max_*` 参数放在 `expected` 中，按整段累计结果检查。

| 字段 | 含义 |
| --- | --- |
| `alpha_mae` | 各像素 Alpha 绝对差之和除以两边较大 Alpha 之和。可用 `max_alpha_mae` |
| `block_coverage_mae` | 将 Alpha 在 4×4 小块中相加后求差。仿色会重排单像素覆盖，该值更便于检查局部透明度。可用 `max_block_coverage_mae` |
| `premultiplied_rgb_mae` | 预乘颜色的三通道平均绝对误差，归一到 0 至 1。可用 `max_premultiplied_rgb_mae` |
| `palette_rgb_mae` | 同时可见像素的原始 RGB 差，按较小 Alpha 加权后归一到 0 至 1。没有重叠时为 `null`。可用 `max_palette_rgb_mae` |
| `palette_rgb_p95_8bit` | 同时可见像素三通道平均绝对差的加权第 95 百分位，范围 0 至 255 |
| `coverage_ratio`、`changed_pixels`、`worst_frame` | 成品 Alpha 总量除以源总量、可见差异像素数、Alpha 与预乘颜色合计误差最大的帧 |

## `scene_preview` 按游戏比例预演

不传 `path` 时直接渲染当前工程，也可给出已导出的 APNG、SHP 加 PAL、PNG 序列或方向目录。该工具只做离屏合成，不能验证实际客户端对挂点、混色或游戏规则的解释。

### 八面火炮的枪口和光照

```json
{"path":"views","directions":8,"index":5,"unit":"tank","mount":"muzzle","width":192,"height":168,"columns":4,"backgrounds":["grass"],"marker":true}
```

内置 `tank` 和 `bunker` 是本地绘制的原创比例模型。基准朝向正上方，正角顺时针，模型随方向旋转，受光方向固定。静态单位朝向取方向清单、首个采样帧的工程视角或独立文件的 0°。`yaw` 可指定单位的基准朝向，不会旋转已解码的素材。`mount:"muzzle"` 会把效果中心放到内置模型的炮口。

### 自带截图和真实单位

```json
{"path":"views","views":[0,2,4,6],"frames":[3,7],"width":240,"height":180,"columns":4,"background_path":"screen.png","background_origin":[320,180],"unit_path":"unit.shp","unit_palette":"unit.pal","unit_frames":[0,8,16,24],"mount_offsets":[0,-26,32,-10,0,8,-32,-10],"anchor":[120,90],"pivot":[0.5,0.5]}
```

- `width` 和 `height` 指单格场景画布的像素尺寸，默认 320×240。`anchor` 是单位在单格里的像素位置，默认单格中心。`pivot` 是效果图内部 0 至 1 的归一化挂点，`unit_pivot` 是自带单位图的挂点，两者默认 `[0.5,0.5]`。`mount_offsets` 按选择的方向顺序提供成对的屏幕像素偏移。
- `unit_path` 支持参考素材读取器接受的单位图片、动画和 SHP。所有方向共用一帧时给 `unit_frame`，分别指定时给 `unit_frames`。`unit_scale` 默认 1，范围 1/32 至 8。可设置 `unit:"none"` 只看特效。
- `backgrounds` 支持 `grass`、`snow`、`sand`、`city`、`water`、`night` 和 `custom`。自带截图支持 PNG、JPEG、WebP。`background_origin` 给出截图里取景框的左上像素，默认居中裁剪，保留原始像素比例。`brightness` 调整背景与单位明暗，范围 0 至 3，不改变效果颜色。`grid:true` 在底图画 60×30 地格，`marker:true` 在挂点上画小十字。
- `directions` 取 1、8、16、32。工程可请求重新渲染不同方向数，清单必须使用文件中实际拥有的方向数。不指定方向数时，工程沿用当前面，方向清单默认第 0 面。`view` 选单面，`views` 按需选择多面并保留顺序。
- `scale` 表示素材像素到场景像素的缩放，范围 1/64 至 8。工程和 RGBA 默认 0.5，遵循编辑器的游戏尺寸约定。SHP 默认 1，避免已减半的成品再次缩小。实际游戏以其他比例显示时请明确指定。

### 连续多帧与多次触发

```json
{"path":"sprite","fps":30,"first":0,"last":23,"grid":true,"backgrounds":["snow","night"],"placements":[{},{"offset":[32,12],"delay":3,"opacity":0.8},{"offset":[-26,-14],"delay":5,"scale":0.7}],"looping":false,"out":"overlap.apng"}
```

`placements` 的顺序是从后到前，每项是一次触发。`{}` 代表在挂点原位、无延迟、原比例、完全可见。`offset` 用屏幕像素，`delay` 用源帧数，`opacity` 取 0 至 1，`scale` 在整体缩放基础上再乘 1/16 至 8。延迟从素材第 0 帧起算，尚未到触发时刻的副本不会出现。最终时长以采样区间为准，末尾不会自动补帧。

不设 `out` 或帧段时，工程预览当前帧，单份素材预览覆盖峰值，方向清单预览中间帧。可用 `index` 明确指定。多帧静态图按时间、方向、背景顺序排列。提供 `out` 后，默认为完整素材或工程导出区间，按时间写入一份 APNG，同时返回覆盖量最大的场景海报。需要固定封面时，传入 `poster` 指定入选帧的帧号。它只影响海报，`index` 只选择单帧且与帧段互斥。场景动画在相邻帧之间无损复用未改变的背景像素。`looping` 默认开启。连续时钟沿用文件，显式给 `fps` 可覆盖播放速度。跳采时把跳过的帧时长计入上一张图，使整体节奏保持一致。单帧 `.png` 保存为静态图。

返回的 `scenes` 为各方向和底图提供 `mount_px`、`peak_bounds`、最大宽度 `max_width_px`、按 60 像素折算的 `ground_width`、`visible_frames`、画面外 Alpha 最大占比 `max_lost_alpha`，以及峰值时与底图相比的平均明暗差和颜色差 `peak_luma_delta`、`peak_rgb_delta`。`outside_scene` 表示合成窗口外仍有可见像素，与源文件本身的 `clipped` 分开判断。`low_visibility` 可用于定位在雪地或夜景上不容易识别的效果。

## 容量和回归测试

- 单一素材每边最多 8192 像素，每帧上限 16 兆像素，最多 20480 帧，解码总量约 16 亿像素。单文件最多 256 MiB，描述文件最多 64 MiB。方向清单最多 128 KiB，最多 131072 个方向帧和约 43 亿像素。
- 工程诊断最多 40960 个方向帧，总量约 16 亿像素。增加 `stride` 可减少图像生成次数，模拟仍会按原时间推进。需要细查闪烁时改用连续帧。
- 场景每格边长 64 至 1536，单帧不超过 32 个场景，静态拼图最多 64 格，整图单边最多 4096，面积最多 8 兆像素。动画最多 4096 帧、约 5.37 亿个输出像素。单个缩放后的精灵每边最多 2048。最多 16 个触发副本。自带单位缓存上限 64 MiB，方向与延迟帧缓存上限 224 MiB。超过上限时可分批选择方向、缩小画布或减少并发触发。
- 成品验收和工程预览会真实读取像素或模拟。可用 `node tests/vision.mjs` 检查默认 release 工具，也可用 `node tests/vision.mjs "路径/oreofx-mcp.exe" "验收目录"` 指定工具和输出父目录。脚本新建独立目录，渲染 12 帧、八方向、30% 透明度扩散的半尺寸 SHP、六地形动画，再回读检查图片、描述文件和只读保护。
