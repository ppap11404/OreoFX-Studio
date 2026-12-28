# 4.0 · 从制作要求到交付

编辑器和 MCP 使用相同的工程、模拟和渲染器。AI 客户端负责看图、阅读反馈和作美术判断。Studio 本地计算覆盖尺寸、曝光、运动、地面可读性和帧间变化。即使只用命令行批处理也能制作效果和检查文件。

## 第一次跑

在解压后的便携包目录，打开 PowerShell。每次使用新的输出目录，已有工程不受影响。

```powershell
$root = New-Item -ItemType Directory -Path './WaterDemo'
Copy-Item -LiteralPath .\MCP\examples\studio4.json -Destination $root.FullName
.\OreoFX-MCP.exe --batch studio4.json --root $root.FullName
```

这份 [13 步示范](../MCP/examples/studio4.json) 从水下气腔开始，测量破水时刻，接入雾浪，分两轮生成 6 个候选并输出 `Water-Review.png`。示范保留初始工程作为交付版，方便直接复现。真实制作时应观看候选动画，确认选择后再交付。

| 文件 | 含义 |
| --- | --- |
| `Water-Choices/gallery.json` | 可以在编辑器中打开的候选集 |
| `Water-Delivery/Underwater.json` | 自包含工程，可拖到编辑器窗口 |
| `Water-Delivery/Underwater.png` | 85 帧透明 APNG，示范为 256²，内置成片为 768² |
| `Water-Delivery/Scene.png` | 按游戏尺寸模拟的水面和夜间预演 |
| `Water-Delivery/Validate.json` | 解码后的帧数、色彩、边界、消散、像素比较 |
| `Water-Delivery/Delivery.json` 与各阶段凭据 | 各项输入、版本和校验记录，恢复时请保留整个目录 |

独立的 `--call` 进程不共用内存。多步制作可用同一 MCP 连接或 `--batch`。实时连接对应打开的编辑器，先调 `session_info`、`project_get`、`parameter_list`。接着调 `effect_info {"min_interface":"3.0"}`。当前应用版本 4.0.0，可写连接提供 108 个工具，只读连接开放 41 个。所有路径相对本次工作目录。编辑前记录 `revision`，现有工程可先 `project_snapshot`。工具接受 `if_revision` 时传入刚读到的版本，冲突后重新读取。

## 定方向和选源

- 从空白开始用 `effect_create`。`family` 可选 `splash`、`underwater`、`jet`、`explosion`、`smoke`、`muzzle`、`vapor`、`electric` 或 `chrono` 等。需要定稿样片时用 `module_search {"tags":["studio4"]}`，确认允许替换后再 `module_insert {"id":"scene-splash","mode":"replace"}`。只加一个水层时选 `water-column`、`water-cavity`、`water-jet` 之一。基础模板与样片的参数可以不同。
- 有参考时先调 `reference_decompose`，再用 `effect_match`。只借用帧数和扩散范围时，两步都明确传 `features:["timing","bounds"]`。`mode:"adapt"` 调整当前工程，`mode:"generate"` 新建工程。`fit_iterations` 允许 0–3 次迭代，优化器保留实测误差降低的版本。详见[参考拆解与拟合](FITTING.md)。
- 烟火需要小火舌、低温卷烟和透光时，先做[高阶流体求解](SOLVER.md)的低网格对比。水体另有粒子预算、网格和子步，详见[液体制作](LIQUID.md)。修改之前先区分想改的是运动、材质、镜头还是具体的触发时刻。

## 组合与事件

`effect_combine` 可一次提取多个已保存工程中的图层，支持单独提取 `fire`、`smoke`、`wave`、`sparks`、`electric` 或 `orb`。这里把一段火光放到现有水花的第 2 帧。先检查源层实际开启了所需成分。

```json
{
  "parts":[
    {"path":"Cinder.json","layers":[0],"component":"fire","start":2,"scale":0.62,"opacity":0.75,"blend":"screen","title":"破水火光"}
  ],
  "dry_run":true
}
```

主烟火所依赖的活动发射器跟随源效果，结果的 `embedded_injectors` 指出数量。无需重复选取喷口。带网格约束或网格喷口的图层请保留原工程作为 `base`，再把其他成分追加进去。跨工程合成不自动复制所有场景网格、工程级后期和节点路由。

打开图层面板的「事件联动」或调 `event_apply`。`template:"breach"` 监听气腔破面，`"impact"` 监听水滴接触水面，`"detonation"` 生成多段爆发。自定义编排最多 24 项。`layer` 监听已有层，`after` 监听前一个事件生成的层。触发词包括 `start`、`end`、`ground`、`collision`、`contact`、`apex` 和 `breakout`。例如撞墙时生成水雾，一帧后再带出涟漪。

```json
{
  "events":[
    {"id":"hit","layer":1,"trigger":"collision","kind":"vapor","duration":9,"scale":0.25,"follow":true},
    {"id":"ring","after":"hit","trigger":"start","delay":1,"kind":"wave","duration":15,"scale":0.38}
  ],
  "extend":true,"dry_run":true
}
```

示例需要第 1 层确实撞到刚体。先通过 `liquid_info` 查 `mesh_contacts`。`event_inspect` 显示已生成层、记录的触发帧和手动改动。直接改变运动或网格后先 `event_apply {"dry_run":true}` 复算，再提交。已有事件方案时也可给 `effect_revision` 传 `sync_events:true`，同一步修改参数并重新计算落点。遇到手工调整、超出时长或保护条件冲突会一起回滚。整段缩放时间轴会更新生成层记录，保留已有手动改动标记。若手动改过生成层，可用 `detach:true` 保留图层、解除联动。`overwrite:true` 会替换相关手工调整。重算失败不会提交部分结果。

## 局部修改和比较

用 `effect_revision` 一次提交多条编辑。`locks` 可保护 `seed`、`sun`、`lighting`、`colors`、`camera`、`motion`、`timing`、`curves`、`mesh`。`layers` 保护指定图层的参数。`regions` 则保护最终渲染出的画面。以下操作减弱喷雾，保留开始 5 帧的中央区域。

```json
{
  "operations":[{"name":"layer_update","arguments":{"id":1,"values":{"mist":0.65}}}],
  "locks":["camera","sun","timing"],
  "regions":[{"first":0,"last":4,"rect":[0.25,0.25,0.5,0.5],"channel":"pixels"}],
  "checks":[{"first":0,"last":4,"rect":[0.25,0.25,0.5,0.5],"width":128}],
  "dry_run":true
}
```

区域为左上角起算的归一化 `[x,y,宽,高]`，帧段含首尾。默认 `policy:"hold"` 存入基线快照，相关时段会额外渲染原工程。可选 `feather` 羽化边缘。`channel` 可选全部像素、`alpha`、`color` 或依据亮度和颜色估算的 `fire`、`smoke`。保护精确轮廓时用 `pixels` 或 `alpha`。`policy:"verify"` 只比较，误差超限会回滚。显式 `checks` 可指定宽度、方向、最大误差和平均误差，比较采用预乘颜色。`release:true` 清除画面保护。原始工程可通过撤销恢复。

## 候选、复审和决定

1. `effect_improve` 可用 `count`、`rounds`、`width`、`samples`、`bounds` 和 `stop_score` 控制搜索。320 帧以内默认检查连续帧，长动画可分段抽查。`terrains` 可选水面、雪地、夜间、草地、城市和沙地，单次最多 4 种。先用低成本估计，再看正式尺寸。
2. 异步工具返回后轮询 `render_status`，直到任务终止。`effect_review` 先看同一时刻的比较图，再传 `animation:true` 看动态。默认 GIF，指定 `format:"apng"` 输出无损动态图。CLI 的顶层 `out` 支持 `.gif` 或 `.apng`。核对喷口、峰值、接触位置、余波和最后几帧。技术分数适合排查问题，美术选择由看过图的人或模型做出。
3. `effect_decide` 记录 `accept`、`keep`、`reject` 或 `revise` 和理由。修改标签支持 `more_foam`、`less_foam`、`more_spray`、`less_spray`、`more_ripples` 和 `less_ripples` 等。按返回的 `next` 先预演下一次修改。选择候选时用 `effect_revision` 传 `from` 和 `id`，复核后附 `if_revision` 提交。决定本身不会改变工程。

## 导出和恢复

`effect_deliver {"path":"WaterFinal","name":"Splash","compare":true}` 保存冻结工程、生成 APNG、回读并与工程比较、制作预演。也能传 `project` 路径、`from` 与 `id`，或直接传 `create` 新建。`format:"sequence"` 可输出 PNG 序列。多方向按工程的 8、16 或 32 面渲染。单方向需要传统素材时另传 `shp:true`，默认半尺寸、30% 透明度扩散仿色、自定义 PAL。Oreo 透明动画默认保留连续 Alpha。

先看任务结束状态，再调 `effect_status {"path":"WaterFinal","verify":true}` 核对 `complete`、`valid` 和各阶段报告。`effect_resume` 会复核文件摘要，跳过完整阶段，中断或被改动的输出另取文件名。修改工程内容要另开交付目录。`scene_preview` 和 `Scene.png` 为模拟背景。需要真实游戏截图和性能时单独检查 `game_test_info`，环境可用后按 [Oreo 实机验收](GAME_TEST.md) 操作。
