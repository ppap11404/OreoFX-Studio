# Oreo 素材工作台 10.1 · AI 接入

[全帧高清示例](examples/battlefx-hd.json) 为支持材质 `detail` 的工坊生成可流式读取的增强页，并回读同一帧的高清和基础两种画质。确认目标支持后再启用该选项。

**输出到游戏工坊**　[BattleFX 样例](examples/battlefx.json) 从内置体积工程完成三档烘焙、文件校验和第 24 帧回读。在空工作区运行 `OreoFX-MCP.exe --root . --batch <脚本路径>`。外部 RGBA 序列、同轴分层和触发绑定见[工作流](../docs/BATTLEFX.md)。

**直接创作武器特效**　见 [ten.json](examples/ten.json) 和 [v10 操作说明](../docs/TEN.md)。批处理从内置双炮 GLB 开始，试算一次修改，检查发射点、粒子状态和光照，生成分组动画，回读合成成片。粒子逻辑用 `simulation_graph_set`，图像后期用 `graph_set`。已有系统优先用 `simulation_patch` 和 `material_set`，保持贴图和碎片数据。

[传送样例](examples/ten-arrival.json) 会组装 GLB、设置显形过程和镜头，并在保存后重开检查。在新工作目录放入脚本和整个 `Examples/Ten/Models` 文件夹，保持 `Models/*.glb` 的相对位置，再运行 `OreoFX-MCP.exe --batch ten-arrival.json --root <工作目录>`。[重算样例](examples/ten-rebake.json) 从内置装甲和战舰镜头开始，只需要在新工作目录放入该脚本。

模型和动作的完整示例见 [workbench.json](examples/workbench.json)。从一个空工作目录运行，生成 FLIP 水体网格、带蒙皮的动作、右手装配、材质对照、八方向预览和透明动画。[工作台入门](../docs/WORKBENCH.md) 提供运行命令、连接方式和坐标约定。


先调 `session_info`、`project_get`、`parameter_list`，再用 `effect_info {"min_interface":"5.1"}` 确认功能。[完整流程](../docs/STUDIO4.md) 涵盖水体、原子修订、视觉评审和交付。[工作示例](examples/studio4.json) 在批处理模式下生成一套水下爆炸和候选对照表。实机探针需要另行准备本机游戏，示例不会启动游戏。

程序自带 MCP 服务与命令行。运行时无需安装 Python、Node 或 Rust。渲染需要本机 GPU，首次导入 ABC 和转换 OpenVDB 文件需要 Blender。可先让 AI 执行一条具体的任务。

> 使用当前工程，在不改随机种子和光照方向的前提下，让火焰更早转烟。先给我看第 3、6、12、18、24、36 帧拼图，再比较八方向第 6 帧。检查裁切，另存工程并导出透明 APNG。

## 在编辑器里一起修改

1. 打开工程，点击顶部「AI 连接」，选择一个专门的工作目录。默认只读。要允许 AI 改图、撤销或生成文件，取消只读。
2. 点「开启本机 MCP」，复制地址到支持 Streamable HTTP 的客户端。也可以复制 JSON 到使用 mcpServers 配置的客户端。每次启动的地址都不同。
3. 先调用 session_info 和 project_get。实时编辑会暂停播放，参数、时间轴和预览同步刷新。Ctrl+Z 可以撤销。project_save 在工作目录另存副本，编辑器原来的保存路径保持不变。
4. AI 面板显示最近调用和导出进度，可随时取消渲染或点「断开并停用」。关闭面板保留服务，退出软件停止服务。切换工作目录和权限要先断开。

服务只绑定 127.0.0.1，地址含随机访问凭据。只交给信任的本机客户端。可写模式可修改当前工程、读取工作目录内支持的素材并写新文件。只读允许查看工程、素材文件名、参考图对比和渲染预览。连接的 AI 客户端可能把返回的图片与工程参数发送给其模型服务。软件自身不上传素材。

## 先试一组候选

在便携包目录执行以下命令。运行报告保存在新工作区的 run.log 中。

```powershell
$work = New-Item -ItemType Directory -Path .\AI-Workspace\Ion
Copy-Item .\MCP\examples\ai.json $work
.\OreoFX-MCP.exe --batch "$work\ai.json" > "$work\run.log"
.\Oreo-Workbench.exe --review "$work\Ion-Choices"
```

该示例保存工程基线、搜索参数、复核两个候选，再输出透明脉冲动画、双地形预演和逐帧验收报告。再试请使用新目录。详见 [AI 工作流](../docs/AI.md)、[程序化脚本](../docs/CREATIVE.md)、[缓存与估算](../docs/CACHE.md) 和 [视觉验收](../docs/VISION.md)。

`session_info` 的工具界面版本为 `ai_interface:"5.1"`，应用版本为 10.1.0。打开已有工程可先用 `project_get {"compact":true}` 和 `parameter_list {"names":["zoom","fire"]}` 控制返回量。用 `if_revision` 保护编辑，先在内存试算一次 `project_patch`，通过后只生成一步撤销。无需安装模型服务，接入的 AI 客户端负责提出方案、查看输出和解释反馈。

## 分层工程

在同一个客户端会话里调用 `session_info`、`project_get` 和 `parameter_list` 确认当前状态。已有修改时先另存工程。调用 `preset_list` 查看 7 个预设和 4 个带说明的分层示例。使用 `project_create` 的 `example` 参数选取 EmberDrift、CrownStorm、ChronoGate 或 Vortex。示例工程以独立副本加载，无需额外放置文件。

- `layer_list` 返回按合成顺序排列的编号，主效果为 0。`layer_get` 返回时间、变换键和内容设置。修改后重新读取分层信息。可在视图和输出工具中指定单层。
- `preview_variants` 返回九宫格图与种子。固定帧号和 round，再传 draft=false 比较成片精度。用 `variant_apply` 套用其中一个种子。
- 动画对照从 `reference_analyze` 开始，使用 `reference_compare` 看左右图或叠加图。需要调构图或曲线时再调用 `reference_match`。可用 `reference_export` 导出测量表。
- `render_tracks` 按指定 ID 分轨。`render_layers` 将单个效果拆成火、烟、火星、波环等通道。`render_queue` 接受多个工程路径。逐项检查返回的 results，包括失败项。撤销编辑不会撤销已经导出的文件。

可直接运行 [layers.json](examples/layers.json)，也可查看[分层接口与例子](../Skills/oreofx-studio/references/studio.md)。启动独立服务时请指定专用工作目录。新进程会使用新版工具清单，已经连接的客户端需要重新连接。

## 超时空球

用 `project_create` 选择 `preset: 6` 创建 85 帧、1000 像素的穹顶，也可以把示例工程复制到工作目录后用 `project_open` 打开。用 `parameter_list` 查看 `orb.enabled` 和 11 个支持曲线的参数。参考 `Skills/oreofx-studio/references/parameters.md`。用 `render_layers` 导出时，已启用的穹顶单独写入 `orb`。

## 后台制作

在 AI 面板里选好目录和权限后点「复制后台 MCP 配置」。也可在便携包目录运行以下 PowerShell 命令，复制输出。MCP/mcp-config.json 是示例，手动使用时把两个路径改成解压后的实际路径。

```powershell
.\OreoFX-MCP.exe --config
.\OreoFX-MCP.exe --config --root 'D:\FX' --read-only
```

每个 stdio 进程有一个独立工程。默认工作目录为 EXE 旁的 AI-Workspace，指定 --root 时请使用已存在的目录。可在连接参数里加 --project scene.json 预载目录内的工程。Oreo-Workbench.exe --mcp 也能作为 stdio 入口。命令行交互优先使用带控制台输出的 OreoFX-MCP.exe。

客户端不支持 MCP 时可使用 --http 0 启动独立的本机服务。将控制台返回的 URL 末尾 /mcp 换成 /call，向该地址 POST application/json，正文例如 `{"name":"preview_frame","arguments":{"frame":6}}`。响应提供 result 和可选的 png_base64 或 gif_base64，失败提供 error。限本机非浏览器调用，Ctrl+C 停止。

## 命令行和批量处理

```powershell
.\OreoFX-MCP.exe --new AI-Workspace\demo.json --preset 0
.\OreoFX-MCP.exe --preview AI-Workspace\demo.json --frame 8 --draft --out peak.png
.\OreoFX-MCP.exe --analyze AI-Workspace\demo.json --width 256
.\OreoFX-MCP.exe --render AI-Workspace\demo.json --out effect.png
.\OreoFX-MCP.exe --render AI-Workspace\demo.json --directions 32 --out all-views
.\OreoFX-MCP.exe --batch MCP\examples\orange.json
.\OreoFX-MCP.exe --batch MCP\examples\directions.json
.\OreoFX-MCP.exe --batch MCP\examples\shp.json
.\OreoFX-MCP.exe --batch MCP\examples\layers.json
.\OreoFX-MCP.exe --batch MCP\examples\studio3.json
```

--preview、--analyze、--render 和 --batch 默认以输入文件所在目录为工作目录。示例的输出会写进 MCP/examples 目录。重复运行前请换输出名或复制脚本到新的空文件夹。--render 使用工程设置的方向数，可加 --directions 1 导出当前视角，--sequence 输出 PNG 序列。

--batch 接受按顺序执行的 JSON 数组，步骤共享工程，渲染默认等待完成。步骤出错即停止，保留之前的成果。--call 单次执行一个工具，--tools 列出完整输入定义。预览可带 --out 保存 PNG、透明动画或 GIF。批处理步骤的 out 写入工具返回的图片。arguments.out 是分析报告或场景动画的保存位置。普通 MCP 调用的导出是异步的，客户端要等待 render_status 返回 completed 再关闭连接。每个会话同时只运行一个导出。任务使用开始时的工程快照。

## 调参和验收

便携包 MCP/tools.json 由可执行文件生成，列出 168 个工具的输入类型，只读服务开放其中 69 个。参数名、当前值及范围用 parameter_list 查询。随包 Skills/oreofx-studio 目录可整体复制到支持技能的客户端。详细说明见 [参数与曲线](../Skills/oreofx-studio/references/parameters.md) 和 [动画与导出](../Skills/oreofx-studio/references/animation.md)。

compare_reference 对比图片第一帧和当前渲染的可见边界、平均颜色和透明度平均绝对误差。透明图适合比较轮廓，不透明图片的边界是整张图。auto_fit 最多尝试五次，仅修改 zoom，按目标最大边比例和触边惩罚选取结果。颜色、流动、形状和时间曲线由接入的 AI 看预览后判断和调整。不同模拟精度会改变形态，定稿时请关闭 draft。

## 白烟冲击波

在 parameter_set 中将 fx.wave 和 fx.vapor 都设为 true。fx.vapor_lift 范围为 0 到 2，0 为贴地，0.76 为常用腾空高度。用 fx.radius、fx.width、fx.intensity 和 fx.duration 调整范围、厚度、亮度和持续帧数。白烟属于 wave 图层，独立于火焰、烟雾及电流。Examples/WhiteSurge.json 和 GroundSurge.json 是单独输出示例。用 preview_sheet 查看前沿、峰值和散开的末段。

## 环形蘑菇云

将 Examples/Crown61.json 复制到工作区后用 project_open 打开，或调用 parameter_set 将 shading.mushroom 设为 true。用 spread、lift 和 curl 调节火环大小、云冠高度和卷动，从 1 附近开始。用 fire、smoke、shading.breakup、shading.billows 及颜色曲线控制燃烧和冷却。示例可用 preview_sheet 查看第 0、9、16、22、27、38、44、60 帧。蘑菇云的轮廓和翻卷由自身的种子与时间控制。切换回普通体积模拟时设为 false。

环形蘑菇云使用 shading.mist_tail 指定额外的渐隐帧数。调用 parameter_set 将它设成 30，会在原时长基础上延长 30 帧，并返回更新后的 frames。重复设为同一值不会叠加，设为 0 可还原。无需额外调用 timeline_set 加长。若原导出区间未覆盖末帧，请手动扩展导出区间。示例见 Examples/Mist91.json。

## 电流

用 `parameter_list` 查询 `electric.*`。用 `parameter_set` 设置 `electric.enabled` 为 true，再通过 `curve_set` 调整 `electric.radius` 和 `electric.power`。启用后 `render_layers` 增加独立的 electric 层。完整工程见便携包 Examples 下的 IonBloom.json，使用前将工程复制到 MCP 工作区内。

云内闪电示例见 `Examples/StormBank.json`。设置 `electric.cloud` 控制短弧，`electric.occlusion` 控制烟火对弧线的遮挡，`electric.scatter` 控制烟团受光。这三项都可以打关键帧。检查遮挡与透光时应使用联合预览或 render_animation。单独的 electric 层不含前方烟雾。

要让同一条闪电从白色瞬间切到黑色，先选有电弧的帧，用 parameter_set 将 `electric.white_flash` 和 `electric.black_flash` 均设为 1（范围 0 到 1）。用 curve_set 为两条曲线写入 Hold 键。例如从第 29 帧开始，白闪键为 0→0%、29→100%、31→0%、32→0%，黑闪键为 0→0%、29→0%、31→100%、32→0%。帧号从 0 起算。白闪起始的 Hold 键让这三帧共用电弧路径。先读取并保留其他时段的键，预览第 28 到 32 帧检查前后过渡。
