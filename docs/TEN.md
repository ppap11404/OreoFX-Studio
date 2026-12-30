# 从挂点到游戏素材

Oreo 素材工作台 10.1.0 采用 AI 接口 5.1。独立服务有 168 个工具，只读连接开放 69 个。使用右上角「导出」或 Ctrl+E 统一管理输出。工作台「特效 → 系统」可直接选片。精调里的 C 打开曲线，T 切换轨道。常用操作仍可离线完成。

## 先挑一个接近的镜头

`project_create {"example":"TenTwin"}` 会载入打好关键帧的完整工程。GLB、遮罩、贴图、碎片和场快照各自内嵌。完整工程在 `Examples/Ten/Scenes`，独立造型在 `Examples/Ten/Models`，纯粒子定义在 `Examples/Ten/Recipes`。可将 JSON 拖入窗口。帧号从 0 开始，区间包含两端。

| 工程 | 帧数 | 建议检查 |
|---|---:|---|
| `TenTwin` 双炮交替 | 42 | F3 左炮、F7 右炮、F9 并排看八向炮口、F20 看抛壳和散烟 |
| `TenArmor` 装甲爆破 | 72 | F7 热碎片向气体注入热量，F12 拉出烟迹，F29 冷却、碰地 |
| `TenNaval` 舰侧水爆 | 74 | F5 炸开，F14 水柱，F28 液滴回落，F55 余波 |
| `TenCollapse` 雷达塔坍塌 | 86 | F6 底座，F14 中段，F21 天线分离，F31 落地，F63 余烟 |
| `TenTesla` 特斯拉放电 | 56 | F8/F9 与 F20/F21 原路径白闪和反相，F13 看塔后遮挡，F40 最后一击 |
| `TenChrono` 超时空传送 | 85 | F15 汇聚，F36 电光显形，F40 光带穿插，F55 重构完成，F74 驶离 |
| `TenMushroom` 电暴蘑菇云 | 96 | F9 初爆，F23 分叉电弧，F41 浓烟，F79 半透明消散 |
| `TenSalvo` 导弹齐射 | 76 | F4–20 依次点火，F34 第一枚命中，F53 对照五条残迹 |
| `TenWeapon` 蓄能炮 | 66 | F2 蓄能，F7 开火，F20 弹迹，F26–30 命中与爆燃，F42 残烟 |

只需要运动和颜色的起点时用 `weapon_create`。`family` 可取 `twin armor naval collapse tesla chrono mushroom salvo weapon` 中的一项。选 `project_create` 或 `weapon_create` 会替换当前工程。修改已有工程前先 `project_snapshot`，在实时会话中把 `project_get` 返回的 `revision` 作为 `if_revision` 提交。

## 一次端到端试做

下面的 PowerShell 在便携包目录里运行。脚本先读能力表，加载带节点动画的双炮车，检查两个炮口，试算并修改左炮喷发和火星。在同一时间轴上回读合成动画和五组透明分件。每次使用新目录，避免覆盖审过的版本。

```powershell
$work = Join-Path (Get-Location) ("AI-Workspace/Twin-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work | Out-Null
Copy-Item -LiteralPath .\MCP\examples\ten.json -Destination $work
& .\OreoFX-MCP.exe --batch ten.json --root $work
```

独立 MCP 用 `OreoFX-MCP.exe --stdio --root <工作目录>`。图像随响应一起返回。`--batch` 会等渲染任务结束，最外层 `out` 存放返回的图像。各工具 `arguments` 内部的 `path` 或 `out` 指工具自己的目标。内置样例不依赖游戏文件。

## 让 AI 修改行为

1. 用 `session_info`、`project_get {"compact":true}`、`effect_info {"min_interface":"5.1"}` 定位当前工程。`simulation_graph_get {"compact":true,"vocabulary":true}` 提供操作、类型、默认值、上限、材质和行为清单。后期图像节点归 `graph_set` 管。
2. 用 `module_compile` 检查拟议的 `system` 或要补充的 `modules`。可加 `sample` 在指定帧执行一次。为新系统调用 `simulation_graph_set`，已有系统优先用 `simulation_patch`。对象按字段合并，数组整段替换，`null` 删除可选项。默认读取会省略嵌入贴图和碎片几何，留意 `omitted_assets`。只有获取了完整 `assets:true` 且确认没有按发射器过滤，才适合把结果当作整个系统回写。
3. 在 `project_patch.operations` 同时提交关联修改，先试 `dry_run:true`，查看差异再正式提交。`layer_add` 的 `as` 可用在后面的 `id`、`layer`。建立新工程后旧工程的别名会失效。历史恢复可选 `group:"simulation"` 或 `group:"channels"`。
4. `module_load` 可从文件或预设导入，`behavior_save` 保存所选模块、调用依赖及参数和属性声明。内置 `spin`、`cooling`、`embers` 以及[十组行为](BEHAVIORS.md)。载入后还要在对应的生命周期中 `call`。例如 `{"op":"call","module":"burning_debris"}`。系统使用受限的数值和向量指令，带类型、递归和计算预算检查。操作顺序见[可编程模拟](SIMULATION.md)。
5. 系统的 `seed:0` 跟随工程种子，九宫格可以逐格预览，非零值固定该系统的随机流。`visible:false` 只关绘制，`enabled:false` 还会停止发射及相应的事件。需要独立输出次级烟迹时让上游仍然运行。

`weapon_create` 的 `energy` 范围为 0.01–8，`scale` 0.16–4 控制画面尺寸，`style` 可选 `classic`、`furnace`、`ion`、`plasma`，`color` 为 RGB8 乘色。`speed` 0.1–10 通过调整播放帧率保持各发射时刻同步，返回实际帧率和时长。高倍放大后必须复查裁切。带逐帧行为的工程使用 `timeline_set.fps` 变速。`frames` 默认扩充或截短，主动禁止只拉伸传统关键帧而留下旧的程序事件时刻。绑定的外部动作如按秒采样，改变帧率后应重看触发帧。

## 空间、动效和材质

`asset_import` 载入主模型，`scene_object` 可再放 GLB、骨骼角色或同源实例，支持父子装配和位移、旋转、缩放关键帧。`stage_info` 查询 `node:Muzzle_L`、`runner/node:Command`、`bone:hand_r`、`mount:name`。附加对象的 [phase 材质](PHASE.md) 可沿给定轴向显形或消隐。每个发射器独立选 `marker`，可让已发射的烟和弹壳留在世界中，或用 `follow` 跟随。`stage_update.mounts` 可以挂普通图层。场景最多 64 个附加对象、64 个命名挂接点。多面旋转固定世界光照。

`mesh_import` 管理网格碰撞和采样槽。`collision_probe` 可查询带符号距离或从 `point` 到 `to` 做扫掠。支持移动平面、水面、球、胶囊、旋转盒和动画三角网格。`collide` 与 `peers` 分别控制环境和粒子间接触。静态、旋转或挂接的刚体可按需让 `gas:true` 和 `liquid:true` 参与体积求解，液体层还需开启 `collision`。粒子用连续扫掠，气体与水滴用各自分辨率的碰撞掩码。开放网格没有封闭内体积。

`fracture_mesh` 可处理导入的槽位或箱体。`options` 可设 `slot`、取样 `frame`、开裂 `start`、`parts`、`impact`、`material`、`strength`、`delay`、`power`、`intact`、`secondary` 和 `smoke`。接触面连接、传播顺序和各批碎块会写进工程，可再编辑。金属、混凝土与玻璃采用视觉破坏模型。它适合做可重复的游戏碎裂动画，不能用于结构安全计算。

同一发射器可有多个渲染器。用 `material_set` 指定 `emitter` 和零基 `index`，`add:true` 添加，`remove:true` 删除，`values` 修改渲染器，`material` 修改材质。最后一个渲染器移除后发射器会隐藏。

| 渲染器 | 常用属性或检查点 |
|---|---|
| `sprite`、`mesh` | 贴图、法线、遮罩、粗糙度、金属度和黑体温度。网格实例共享几何 |
| `ribbon`、`beam` | 连续轨迹、挂点、端点、噪声和分支。检查起点、末端、拖尾寿命 |
| `volume`、`light` | 局部烟团和受光表面。持续影响气体时另用 `field_bake` |
| `decal`、`distortion` | 地面焦痕、折射、热浪。检查背景与被扭曲物体是否可见 |

预设为 `steel brass glass ember smoke energy plasma ripple dissolve scorch`。支持 `over add screen multiply refract erase` 混合，`uv_scale`、`scroll`、`rotation`、流动噪声、边缘光、`dissolve`、`depth_fade` 和 `softness`。`temperature_attr`、`emission_attr`、`opacity_attr`、`radius_attr`、`dissolve_attr` 与 `mask_attr` 可读取模拟属性。`texture`、`normal_map`、`mask` 接受 PNG、APNG 或 GIF。将贴图路径设置为空字符串可移除该贴图。

## 排查模拟与交付

| 问题 | 从哪里开始 |
|---|---|
| 应该生成的碎片不见了 | 用 `particle_inspect` 找编号，再用 `particle_trace` 看一生。`event_trace` 按事件或父编号检查碰撞、熄灭和级联 |
| 烟雾太厚或没有翻卷 | `fluid_settings` 选燃料、前沿、自适应积分与散射。`field_slice` 看断面，`field_probe` 量局部速度、温度、密度和压力 |
| 改了输入，旧的热场仍在 | `field_info.stale_channels` 和 `reads` 指明重算顺序。`field_write` 创建解析通道，`field_bake` 从粒子、气体、液体或碰撞体烘焙。`fluid_bake.options.auto` 控制气液联动 |
| 画面变暗、遮挡不对 | `render_passes` 可查 particles、alpha、depth、normals、emission、velocity、id。`scene_pass` 看模型的深度、法线、ID、遮罩、颜色、材质和环境遮蔽 |
| 帧率低或想换后端 | `performance_profile` 查调度、传输量和实时粒子数。`simulation_compare` 按稳定编号比较两个系统，`simulation_validate` 查非有限值、穿透、速度和事件预算 |
| 游戏里看不到小火星 | 用 `effect_phases`、`preview_sheet` 和 `sprite_optimize` 以目标像素宽度检查。需要 SHP 时启用 `indexed:true`、`diffusion:30` 检查色盘和透明度损失 |

改了上游发射器、随机种子或碰撞体时，用 `field_bake {"source":"refresh","dry_run":true}` 预查依赖顺序和开销。可用 `channels` 限定下游，确认要更新的快照后去掉 `dry_run`，提交并再次查询 `field_info`。没有配方的快照需要提供原始烘焙参数。

`MCP/examples/ten-rebake.json` 会从两个内置工程重建装甲碎片的热场、舰侧水爆的热场和双向交换。先烘焙上游粒子，再处理气液，最后保存、重开检查。场的用途、分辨率与开销见[场交换](FIELDS.md)。[烟火求解](SOLVER.md)与[液体](LIQUID.md)分别解释求解限制。

`weapon_inspect` 将名称第一个下划线之前的部分作为分组。`composite_only` 列出单独输出不产生覆盖的灯和折射。`weapon_export` 保存独立 APNG 或 PNG 序列及 `project.json`、`manifest.json`。各组保留原来的空帧、事件来源和时间轴，适合在游戏中分别播放。受光、相互遮挡和折射依赖接收物，分件简单叠加未必能完全还原合成。用 `render_animation` 保存合成，用 `render_directions` 输出 8、16 或 32 面，朝向见 `directions.json`。

正式导出必须轮询 `render_status` 至 `completed`。检查 `clipped`、`render_audit.degraded`、实际绘制量、显存缓冲与局部细化。武器分件的审计在 `result.components[]`。通过 `effect_deliver` 交付时看 `effect_status` 的 `complete`、`valid`、`degraded`。文件完整有效和画面降级可以同时出现。`prior_frames` 会标出导出片段之前或采样间隔内的预算异常。有降级时先修订再交付。最后用 `export_validate` 回读尺寸、帧数、帧率、方向和边界，复看实际图像。`simulation_validate.valid` 仅说明数值检查结果。游戏尺寸审阅见[像素与色盘](SPRITE.md)。[Oreo 实机检查](GAME_TEST.md)依赖独立配置的本机游戏，模拟地面预览不等于实机载入。

## 从独立进程复验

便携包里的 `tools/ten-acceptance/gallery.py` 使用 Python 3.10 以上的标准库和公开 stdio 协议。默认导出工程、诊断图、逐例报告和请求记录。以下命令另外生成九个完整镜头、带模型镜头的透明特效层、九组武器分件，以及双炮三个方向数的成片和八方向特效层。指定一个全新目录。这个步骤不会启动游戏。

```powershell
python tools/ten-acceptance/gallery.py ./OreoFX-MCP.exe ./TenReview --full --parts --angles 8 16 32
python -B tools/ten-acceptance/review.py ./TenReview
```

打开 `TenReview/index.html`，空格播放，左右键逐帧，数字 1–9 切换。可在 80、128、256 与 512 像素之间切换，查看透明度、地格、方向和独立分件。复验工具会检查 APNG 帧时间、CRC、降级、实际方向清单以及同角度文件一致性。`Player` 是可以重建的本地播放缓存。网页直接读取独立帧，不需要安装服务器。转交时保留目录结构。`review.json` 记录原始文件摘要及需目视复核的提示。

粒子使用 CPU 与 GPU 协同路径，严格 GPU 模式要求设备执行受支持的更新与空间哈希。出生、接触响应、事件及渲染的部分阶段仍在主机上。烟火的基础网格为规则网格，活跃块选择性细化。游戏资产制作应以实际相机、尺寸和透明成片为准。


## 为游戏尺寸重新制作

需要直接上游戏的透明小图时，脚本会按目标宽度重新设置采样与细线半径，保留相机、关键帧、父子事件和播放速度。输出采用两倍画布，例如 128 游戏像素对应 256 × 256 APNG 和 `PictureSize=128,128`。默认生成九个镜头、五组纯特效层，以及双炮的两套八方向。只做一部分可以加 `--scenes Twin Tesla Chrono`。游戏宽度可选 128、192 或 256，方向数可选 8、16、32，传 0 跳过额外方向。每次选一个全新目录。

```powershell
python -B tools/ten-acceptance/game_size.py ./OreoFX-MCP.exe ./TenSmall --pixels 128 --strength 0.8 --faces 8
python -B tools/ten-acceptance/review.py ./TenSmall --scaled
```

打开 `TenSmall/index.html`，可在原图和游戏宽度下看动画，点「尺寸对照」比较调优前后的透明细节。先看炮口火焰、闪电反相和尾烟。`--strength` 范围为 0 到 1，0 保留原始表现。每个版本都会检查全部导出文件和数值模拟，再为采样帧保留调优报告。`clips.json` 提供每段的工程、方向、尺寸、时长信息和文件摘要。独立分件请使用上面的完整母版流程。

`game_size.py` 仅生成本次选中素材的离线实机计划，不启动游戏。需要单机检查时，完成下文的本机配置，然后创建 `TenSmall/InGame`，直接运行 `./OreoFX-MCP.exe --batch playtest.json --root ./TenSmall`。保留小图目录内自动生成的计划。再运行 `python -B tools/ten-acceptance/review.py ./TenSmall --scaled --game`。多方向组均匀抽取八个朝向，选择 0 时仅检查单面。审阅器会核对素材和每张截图的 SHA-256，包括触发前和消失后。

## 在本机游戏复核

完成上面的九组导出并按[实机配置](GAME_TEST.md)指定支持抓图的单机环境后，才运行以下可选步骤。命令会启动离线、静音的 Oreo 测试实例。为避免覆盖，`InGame` 目录在首次运行时应尚不存在。批处理按载入顺序检查九组镜头，其中双炮包含八个视角。每个视角最多指定十个采样点。每条游戏报告的输入文件摘要必须与当前原片一致。

```powershell
New-Item -ItemType Directory -Path ./TenReview/InGame | Out-Null
Copy-Item -LiteralPath ./tools/ten-acceptance/playtest.json -Destination ./TenReview
& .\OreoFX-MCP.exe --batch playtest.json --root ./TenReview
python -B tools/ten-acceptance/review.py ./TenReview --game
```

实机页按采样点切图。镜头页按原始帧率播放完整序列。实机测试在游戏里显示已渲染的动画，检查位置、尺寸、可见性和消失时刻。接入某个模组的武器规则和 AI 逻辑需要单独做玩法测试。不要把游戏目录、实机截图或私人路径放进公开的软件包。
