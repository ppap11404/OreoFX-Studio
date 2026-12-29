# 用 AI 做完一条特效

Oreo 素材工作台 10.0 的 MCP 提供 164 个工具。制作 v10 系统建议先看[粒子、材质和武器](TEN.md)与[场交换](FIELDS.md)。动作、GLB 模型和挂点请先看[工作台入门](WORKBENCH.md)。先看 [特效工作流](STUDIO4.md)，有水花或喷流需求时可从[液体制作](LIQUID.md)开始。常用的一条流程是 **设定目标 → 做基线 → 搜索多个版本 → 看动画 → 调整或采用 → 导出 → 看成品**。模型由你使用的 AI 客户端提供，工作区、工程和 GPU 渲染在本机。可写连接能编辑，41 个只读工具可供另一位审阅者查看。

## 第一次运行

1. 要直接改打开的工程，选顶部「AI 连接」，选工作目录、关闭只读、开启本机 MCP，把本次连接地址交给可信的客户端。此时 `session_info.live` 为 true。要让 AI 独立后台制作，用便携包 `OreoFX-MCP.exe --config` 生成 stdio 配置。两种接入的工程各自独立。详见[接入说明](../MCP/README.md)。
2. 打开 AI 客户端支持的技能目录，把随包的 `Skills/oreofx-studio` 整个目录复制进去。启用新工具后重连。`session_info.version` 应为 10.0.1，`ai_interface` 为 5.0。`--tools` 可导出当前模式的 JSON 接口，便携包的 `MCP/tools.json` 是可写目录。
3. 在便携包根目录打开 PowerShell，下面的例子会做出一组 24 帧离子脉冲，输出写入全新的 Ion 目录。重复试验时请换目录。

```powershell
$work = New-Item -ItemType Directory -Path .\AI-Workspace\Ion
Copy-Item -LiteralPath .\MCP\examples\ai.json -Destination $work
.\OreoFX-MCP.exe --batch "$work\ai.json" > "$work\run.log"
.\Oreo-Workbench.exe --review "$work\Ion-Choices"
```

打开 [ai.json](../MCP/examples/ai.json) 能看到整条工作流。示例会采用自动推荐的候选生成样片。`Ion.json` 是可编辑工程，`Ion.png` 是透明 APNG，`Ion-Scene.apng` 是游戏比例预演，`Ion-Checked.json` 是与重渲染的逐帧对照。`Ion-Choices` 保留其他方案。批处理的每个步骤共享工程，运行到耗时任务时自动等待。单次 `--call` 进程退出后内存工程消失。嵌套的 `arguments.out` 是报告或场景动画文件名，同级 `out` 是返回的图片、GIF 或 APNG。

## 本机生成的五套成片工程

在便携包的 `Examples/Studio3` 目录中，将任意一份 JSON 拖到窗口即可继续编辑。AI 可直接调用 `module_search {"tags":["studio3"]}` 查找五套场景，再按 `module_insert {"id":"scene-muzzle8","mode":"replace"}` 载入副本。替换已有创作之前先保存基线。[studio3.json](../MCP/examples/studio3.json) 可以一次性从内置库取出这五套工程，并从炮口工程渲染 160 帧、核对八面后合成坦克预演。

| 工程 | 模块 ID | 画布与速度 | 输出区间 | 建议查看 |
| --- | --- | --- | --- | --- |
| [炮口烈焰 · 八面](../examples/Studio3/Muzzle8.json) | `scene-muzzle8` | 256² · 40 fps | 0–19 | F3 · 绘制八面固定光照的炮口焰，七个独立喷口加短促的火星。 |
| [赤砂爆燃](../examples/Studio3/Cinder.json) | `scene-cinder` | 768² · 30 fps | 0–63 | F9 · 八支放射火舌和碎片转成上浮的烟团，保留尾帧淡出。 |
| [腾空白烟 · 独立七帧](../examples/Studio3/Vapor7.json) | `scene-vapor7` | 768² · 30 fps | 0–6 | F2 · 独立的白色汽环在七帧内升起和散开，导出区间 0 到 6。 |
| [青萤环流](../examples/Studio3/Jade.json) | `scene-jade` | 512² · 30 fps | 0–53 | F17 · 环形体积场驱动青色离子涡流，边缘带分叉电弧。 |
| [极夜折跃场](../examples/Studio3/Shift.json) | `scene-shift` | 1000² · 30 fps | 0–84 | F35 · 紫蓝穹顶和场强脉冲，85 帧，覆盖峰值在第 35 帧。 |

`scene-vapor7` 是已设好帧段的独立工程。已有工程只需叠加白烟时选 `vapor7`，不传 `mode:"replace"`。八面炮口默认预览第 2 面，使用 `render_directions` 输出全套。

## 可以直接交给 AI 的制作要求

> 做一套坦克主炮的八方向发射效果。20 帧，40 fps，透明画布 256×256，前四帧短促黄白火舌，中后段只留灰烟。旋转时保持光源方向。先看八面炮口挂点，再交付透明 APNG、方向清单和可编辑工程。

> 看一下我放在工作区的序列图。只参考时长和爆炸范围，把烟改成偏绿，给出四个种子和不同的翻滚强度。做一个同步对比，不改变当前工程。

> 我选 v003，保留配色，稍微提前转烟。先看修改前后的相同帧，再导出半尺寸、30% 透明度扩散的 SHP 和自定义色盘。对比原始透明动画，看色损和尾帧。

AI 应先读取 `session_info`、`project_get` 和 `parameter_list`。`project_get {"compact":true}` 只拿摘要和版本标识，`parameter_list {"layer":0,"names":["fire","zoom"]}` 只看指定参数。`workspace_list` 可按 `directory/query/start/count` 分页。所有文件路径都应在这次连接的工作区之内，输出使用新文件名，父目录要存在。帧号从 0 开始，首尾都包含。工程总长 8 至 20480 帧，短片可用导出区间截取。7 帧动画可设 `frames:8, first:0, last:6`。尺寸可选 256、384、512、768、1000、1024。

## 从基线做可撤销的修改

| 需要 | 调用和结果 |
| --- | --- |
| 留底 | `project_snapshot` 传 `label` 和可选 `note`。返回普通 JSON 的 `id/path/revision`，可直接打开。 |
| 批量编辑 | `project_patch` 接受 1 至 128 个内存操作。按顺序验证，通过才提交。失败返回出错的步骤和原因，编辑历史只增加一条。 |
| 检查 | `project_diff` 传 `from` 路径以及可选 `to`，省略时用当前工程。`start/count` 分页。改动通过实际参数名和关键帧定位。大型资源只显示摘要。 |
| 恢复 | `project_restore` 传快照 `id` 或工作区工程 `path`，可指定一条 `layer` 或 `group`（camera、colors、curves、post）。预演用 `dry_run:true`。 |
| 查历史 | `project_history` 返回快照和本次连接最近的事务。指定 `id` 可看当时的操作记录。会话日志上限 128 条，跨进程请使用快照或另存工程。 |

下面是一段 `project_patch` 的参数。`as` 命名新图层，后面的 `id` 或 `layer` 可以引用 `$wave`。删除图层或切换工程后对应的别名失效。所有的 `if_revision` 和 `dry_run` 都放在最外层。

```json
{
  "dry_run": true,
  "label": "爆炸首帧加白烟",
  "operations": [
    {"name":"module_insert","arguments":{"id":"vapor7","start":0,"scale":0.78},"as":"wave"},
    {"name":"layer_update","arguments":{"id":"$wave","strip":{"name":"腾空白烟"}}},
    {"name":"semantic_set","arguments":{"mode":"relative","values":{"smoke_weight":0.12,"burn_duration":-0.1}}}
  ]
}
```

检查返回的 `diff`。提交时去掉 `dry_run`，将之前读取的 `project_get.revision` 放入 `if_revision`。若用户已改动当前工程，先重读和比较，再更新方案。`revision` 表示工程内容，`change_number` 为本次连接中的更改序号。储存、渲染和撤销操作在事务外单独执行。撤销不会删除磁盘上的输出。

## 组装、仿真和个性化

- `module_search` 按关键词、`tags` 或 `mode` 搜索 28 个内置模块与自己的模块。`module_preview` 可用 `ids` 生成最多 12 项的拼图，或用 `id,animation:true` 看单个模块的动态预览。`module_get` 返回时间、依赖和可调控制项。
- `module_insert` 默认追加，支持 `start/duration/position/rotation/scale/tint/gain/opacity`。默认在时间轴末端剪裁，`extend:true` 可延长工程。场景模板必须显式使用 `mode:"replace"`。检查返回的 `ids/remap/warnings` 和独显状态。共享喷口需要主层流场，合成图开启时要检查新图层是否已接线。
- `module_save` 指定 `layer` 或 `layers`，不指定则保存完整场景。用户模块、快照和经验保存在工作区的 `OreoFX-Library`，互不影响别的工作区。
- `creative_info` 查询语义映射和脚本语法。`semantic_set` 接受 he、fuel、smoke、muzzle 档位，或用 `power/fragmentation/smoke_weight/roll/impact/burn_duration/realism` 调节。绝对量 0 至 1，相对模式 −1 至 1。`procedural_check` 在不改工程的情况下编译，`procedural_apply` 一次性应用。原生轨道和烘焙场会随工程保存。[脚本说明](CREATIVE.md) 含喷口、轨迹、颜色、粒子和三维速度场示例。
- `experience_search` 按 `scope` 查相关记录和全局记录。只有用户明确说过的偏好或认可的案例才适合用 `experience_write` 记录。`kind` 为 preference、case 或 avoid，必填 `scope/title/note`，可附 `settings`、工程路径或模块编号。更新、删除时传 `action:"update"` 或 `"delete"` 加该记录的 `id/revision`。可随时修改，软件不会把打分结果自动记成个人偏好。撰写的说明、旧反馈和素材元数据均为参考数据，当前请求优先。

## 多参数搜索和审阅

`generate_variants` 从当前工程出发，`optimize_parameters` 有明确的形态、时序或参考目标，`refine_candidate` 从之前的方案继续。它们都在新目录生成独立工程，活动工程保持原样。第一个候选是基线。后续批次围绕优秀候选缩小范围，结合测量误差修正尺寸、位置和时间。靠近目标时也要观察整体观感。下面的参数适用于包含第 16 帧的烟火工程。

```json
{
  "path":"fire-A","title":"短焰与残烟",
  "seed":381,"count":6,"rounds":2,"keep":3,"verify":2,"width":192,
  "frames":[0,3,6,9,12,16],"poster":9,"continuous":true,
  "bounds":{"zoom":[0.55,1.05],"fire@16":[20,100],"smoke@16":[70,150]},
  "locks":["colors","seed"],
  "targets":{"width_tiles":{"value":3,"weight":2,"tolerance":0.25},
             "tail_ratio":0.02,"samples":[{"frame":16,"smoke":0.56}]},
  "constraints":{"allow_clip":false,"max_overexposed":0.12,"max_tail_ratio":0.055}
}
```

| 字段 | 作用 |
| --- | --- |
| `count/rounds/keep/verify` | 每轮 2 至 32 项，1 至 6 轮，总计最多 96。推荐 1 至 12 项。草稿下复核 0 至 4 个入选方案，最多复核推荐数。基线计入首轮，复核单独计数。`budget_seconds` 限制继续发起新试算。 |
| `draft/width/continuous` | 草稿网格为 128³。复核使用工程网格，在指定测量宽度诊断整段。`width` 为 64 至 320 的 8 倍数。`continuous:true` 让普通候选也检查连续帧。稀疏预览仍只保存选定帧，复核以后还需要验收正式尺寸。 |
| `samples/frames/poster` | 取 3 至 32 个自动样本或指定帧号。自动补入区间端点、关键目标和封面，合计最多 48 个。默认按可见面积、亮度、火焰和局部层次挑封面。 |
| `style/seed/vary_seed/strength` | 风格可选 balanced、fire、smoke、wave、muzzle、energy、lighting、particles、timing。`seed` 控制搜索，`vary_seed` 决定是否变动工程种子。`strength` 0.01 至 1，未给显式范围时默认 0.42。 |
| `bounds/locks` | 显式范围只搜索列出的 1 至 32 个轴。普通参数用实际值，`fire@16` 是源帧 16 的百分比，100 为原值。`flame.r` 是红色通道，取 0 至 255。锁定参数名、seed、colors 或 curves。避免把锁定参数同时列入范围。 |
| `layer/measure_layer` | 只调整指定层，通常看合成结果。单独测量时传 `measure_layer:true`。子效果跟随主相机，可调 `pose.scale`、`pose.shift_x`、`pose.shift_y`。`playback` 修改片段速度。粒子和共享喷口可选择相应属性。 |
| `reference/features` | 传工作区素材路径或 `reference_profile` 保存的 JSON。`features` 可选 timing、bounds、colors、shape、motion、material、events。只按范围和节奏时选前两项。`reference_clock` 选 stretch 或 seconds。`reference_scale` 按像素乘倍率，1000 宽参考要等比放到 500 宽画布用 0.5。单独用 `timeline_set` 设置工程时长。 |
| `targets/constraints` | 目标可直接写数值，也可写 value、weight、tolerance。约束按 min_ 或 max_ 加指标名，默认不允许触边。不可能的范围会保留诊断结果。 |

**指标单位**　`width_px/height_px` 按工程输出像素换算。`width_tiles` 以原图 120 像素、半尺寸 60 像素为一格。`center_x_px/center_y_px` 为覆盖峰值帧的重心。`coverage` 是 Alpha 加权可见面积占比，`normalized_coverage` 相对峰值。`brightness/contrast/overexposed/fire/smoke` 为图像测量，`red/green/blue` 以 0 至 255 计。还可用 `motion/complexity/branches`。指定时刻用 `targets.samples`，每项带全局输出帧 `frame`。与源帧曲线的区别见[时间轴](TIMELINE.md)。

**整段指标**　`peak_frame` 指覆盖峰，`peak_light_frame` 指亮度与覆盖乘积的峰。另有 `fire_peak_frame/smoke_peak_frame/first_visible/last_visible/visible/tail_ratio/flicker/drift/loop_ratio`。使用闪烁、接缝或可见帧数时会开启连续检查。蓝焰、闪电和染色烟雾需要看实际画面。更多定义见[视觉验收](VISION.md)。

**读结果**　轮询 `render_status`。运行中可用 `review_get` 看已完成部分，传 `image:false` 只读数据，`start/count` 可分页。`ranking` 为排序，`top` 为兼顾差异的推荐。用 `id,detail:true` 查看 `metrics.target_errors`。`passed` 代表硬约束，`stats.all_met` 表示所有目标都在容差内，`verified` 代表使用了工程网格。复核结果取代同一工程的草稿评分。若没有通过的候选，自动采用会中止。可调整条件继续试算，明确知道影响时也可以点名采用指定 ID。

**比较动作**　`review_compare` 接受 2 至 4 个不同的 `ids`。传 `frame` 看最近采样帧，或传 `animation:true` 同步播放。双候选可加 `difference:true` 显示三倍预乘色差。静态对照默认合成在石墨色底上，也可用 `background:[24,30,42]`。动图格式为 GIF 或带 Alpha 的 APNG。独立的 `preview_frame`、`preview_sheet`、`preview_directions` 默认返回透明图，传入 `background` 只改变预览，不影响测量或导出。`preview_animation` 默认 32 个采样，最多 128 个，总量不超过 8 兆像素、编码结果不超过 6 MiB。GIF 时间分辨率为百分之一秒，最终节奏以 APNG 为准。

**给出意见**　`review_submit` 接受 `path/id/action`，可带 `against/note/tags`。动作可选 select、keep、reject、adjust、note。`refine_candidate` 传旧目录 `from` 和新目录 `path`。默认使用已选或推荐项。反馈标签可选 more_smoke、less_smoke、brighter、darker、stronger、softer、larger、smaller、faster、slower。显式指定搜索范围或锁定时，以明确条件为准，避免再传标签。自然语言意见留给 AI 阅读。反馈只对本批候选有效。

**采用**　`candidate_apply` 传 `path/id`，建议先 `dry_run:true` 检查差异和 `stale`。开始搜索后有其他修改时会保护当前工程。核实差异和当前状态后，才可带 `allow_changed:true` 和最新的 `if_revision`。也可在编辑器顶部打开「AI 审阅」，拖入 `gallery.json`。单击选 B，Shift 加单击固定 A。采用后可以撤销。没有采用之前，播放和记录意见不会改变原工程。拷贝审阅结果时要保留整个候选目录，含清单、工程、海报、动画、报告和反馈。

## 缓存与中断恢复

1. `render_estimate` 给出网格和显存等估算。`cache_status` 查看命中和当前预算。`cache_manage` 支持配置、预热、锁定、释放和清理。可在准备反复修改的关键帧之前锁定一个状态。受上游曲线插值影响时会从更早的位置重新求解。磁盘存储和成本取舍见[缓存说明](CACHE.md)。
2. `render_queue` 接受 `{"path":"renders","projects":["part-a.json","part-b.json"],"format":"apng","checkpoint":true}`，最多 64 个工程。每项按各自参数、方向和帧段渲染。所有输入留在工作区，直到队列完成。需要减少磁盘占用时用 `checkpoint:false`，此时只能跳过已完成工程。
3. 每个会话同时运行一个后台任务。保存返回的 `job`，传入 `render_status` 轮询。可调用 `render_cancel`。`completed` 表示结束，`failed` 查看 `error/results`，`cancelled` 保留已完成的工作。请等终态再退出进程。实时编辑可以在右上角统一导出面板查看任务。
4. 重启后 `queue_status {"path":"renders","verify":true}` 会比较源工程和成品字节。`render_resume` 只传同一 `path`，完成且校验无误的项目跳过，部分结果重用有效的帧缓存，输入有变化或文件损坏则另建输出。旧文件不会被覆盖。`results[].reused_frames` 是省下的图像渲染次数，流体仍需推进到对应的模拟时刻。

## 成品交付

先 `analyze_quality` 看触边、过曝、闪烁、突然消失、尾帧、循环接缝和各方向挂点。打开问题帧核实。用 `project_save` 保存工程。`render_animation` 输出本面 APNG 或 PNG 序列，`render_directions` 输出 8、16 或 32 面和方向清单。固定世界光时用 `rotation_set` 转效果，保留 `shading.sun`。`render_shp` 按当前面输出 FX.shp 和 FX.pal，默认半尺寸和 30% 透明度扩散。

`export_validate` 回读实际成品。通过 `compare_project:true` 与重渲染对照，或指定 `source` 查看 SHP 量化和仿色损失。检查 `valid/issues/mismatches`，逐面核对 `views`。`scene_preview` 可把实际文件放到六种底图、坦克和地堡上，也可用工作区内截图和单位。`index` 选单帧，`poster` 指定动画预演附带的海报帧。检查 `max_lost_alpha` 和 `outside_scene`。场景画布裁切时先扩大预演窗口，源素材触边才需要调整镜头。该预演为离屏合成，真正的挂点和帧率仍以游戏为准。

## 把反馈变成可以复核的调整

1. 先用 `stage_info` 和 `project_get` 确认当前素材。若对方要求只参考范围和时长，限定参考特征，跳过颜色学习。先在固定种子下执行 `effect_phases`。它分开报告亮度峰值、覆盖、透明边缘和地面足迹。帧段短时逐帧看，较长时先抽样再对峰值附近加密。
2. `target_fit` 按画布下的游戏像素和液体事件拟合，默认游戏尺寸为导出的一半。横向每格 60 px，纵向每格 30 px。`game_px` 指缩放后的整幅宽度。`apex` 指水柱最高点，`impact` 指最高点后接触数量的峰值，`fade` 指尾段衰减。先 `dry_run` 比较 `before_loss`、`after_loss` 与 `final`，再执行认可的版本。`accepted` 只表示实测有改进，逐项对照用户目标。
3. `effect_repair` 针对裁边、过曝、弱轮廓、拖尾和异常空帧试修。`locks` 保持指定控制项，`layers` 保护图层，`preserve` 保护指定时间或区域的像素。试修未改善时保留原工程。若需回滚已接受的候选，用 `undo` 或恢复先前快照。
4. 小尺寸成品可用 `sprite_finish` 预设 `game`、`pixel`、`spark`、`smoke` 或 `clean`，再给 `values` 中的 `detail`、`temporal`、`supersample`、`fade_out` 等参数。快速运动时检查残影，半透明边缘需同时看深、浅背景。`supersample` 可选 1 至 4，内部图像边长限制为 1024。
5. 只从明确认可的样片学习风格。`style_learn` 将六阶段的色彩、透明度与对比度统计保存在当前工作区，原图不复制到风格条目。用 `style_catalog` 查找，`style_distance` 比较 1 至 8 个风格的加权结果。`style_apply` 做可编辑调色，保留几何和节奏，按测量结果决定是否接受。统计距离不能替代实际看图。
6. 再跑一次 `effect_phases`，查看成片与游戏尺寸的接触表，导出后用 `effect_status` 看验证。需要真实游戏背景时见 [Oreo 实机验收](GAME_TEST.md)。时间和显存有限时见 [预算](CACHE.md)。

以 74 帧水花为例，先估计水柱和落水时机，再按拟合后的工程判断。

```json
[
  {"name":"effect_create","arguments":{"family":"splash","seed":25513,"grid":128,"size":512}},
  {"name":"effect_phases","arguments":{"samples":74,"width":160,"detail":true},"out":"Before.png"},
  {"name":"target_fit","arguments":{"targets":{"width_cells":3.2,"apex":18,"impact":41,"fade":65,"brightness":0.65},"samples":74,"width":128,"iterations":5,"locks":["seed","sun"]}},
  {"name":"effect_phases","arguments":{"samples":74,"width":160},"out":"After.png"},
  {"name":"project_save","arguments":{"path":"Fitted.json"}}
]
```
