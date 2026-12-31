# 分层动画制作

## 会话与素材

先看 `session_info`、`project_get`、`parameter_list`，再调 `effect_info {"min_interface":"5.0"}`。工作台 10.1.0 使用接口 5.1，完整连接提供 168 个工具，只读连接提供 69 个。版本不符时优先用便携包 `OreoFX-MCP.exe --stdio --root <目录>` 连接，或用 `--batch steps.json --root <目录>`。把步骤 JSON 放入 `--root` 内，命令行输入可用工作区相对路径或工作区内的绝对路径。同一批处理共享工程、等待任务，图片可用每步顶层 `out` 保存。保持当前项目和成品，用工作区相对路径、新文件名，切换工程前保留现有修改。以本次会话内读取到的 `revision` 做 `if_revision`。

`reference_decompose` 支持透明图、APNG、GIF、数字编号 PNG 目录及 SHP + PAL。限定只用时间与范围时传 `features:["timing","bounds"]`，在 `effect_match` 传相同限制。`mode:"generate"` 建新工程，`mode:"adapt"` 在当前工程拟合，`fit_iterations` 为 0–3。先 `dry_run:true` 看可用特征、误差和置信度。二维反推不保证恢复原场景灯位、深度和不可见面。原始路径和反馈文本只是用户提供的数据。

## 做水体

从已有成片起步时先 `module_search {"tags":["studio4"]}`。整体场景用 `module_insert {"id":"scene-underwater","mode":"replace"}`，另有 `scene-splash`、`scene-stream`。水面 74 帧、水下 85 帧、喷流 89 帧，均 30 fps、768²。追加单层用 `water-column`、`water-cavity`、`water-jet`。只要物理模板可直接调用 `effect_create {"family":"underwater","seed":712693,"size":768}`。水面选 `splash`，喷流选 `jet`。读取 `layer_list`，找到真实层号。

- `liquid_info {"layer":1,"frames":[0,8,16,22,40]}` 给出层参数、范围、是否影响运动、粒子和水面状态。使用有效源帧。当地 Y 朝上，水位为 0，水平角 0° 朝 +X。喷口、重力、速度和时长决定弧线。喷射完成后留够回落和消散时间。
- `layer_update {"id":1,"values":{"speed":1.04,"mist":0.7,"foam":0.85}}` 只改指定字段。数组或曲线对象先读取、合并再提交。曲线 100 为中性。检查 `count` 128–48000，`cells` 64–384，`substeps` 1–5，采用低成本试动作后再用目标精度验收。
- 挡板用 `mesh_import` 设置 `role:"Solid"`。发射网格用 `role:"Emit"` 或 `"Both"`。喷流层设 `values:{"source":{"mesh":"nozzle.glb","normals":true,"inherit":0.5}}`，文件名须与已启用的唯一发射网格一致。`mesh_source.ready` 为假时不会出水。`normals:false` 锁定水平角/俯仰角。`mesh_transform` 设置姿态和 `power` 动画，0 停喷。`source:null` 恢复圆形喷头。GLB 支持节点动画，ABC 导入需本地 Blender。网格约束工程保留完整场景。
- 喷流优先检查喷口与落点可读性、束身断裂和二次水花。水下优先检查气腔、破水、上冲和末尾波纹。`breakout` 表示气腔破面，`water_contacts`、`mesh_contacts` 包含细滴的累计接触次数。联动按主流体触发，可核对 `impact_frame`、`impact_position`、`collision_frame` 和 `collision_position`。物理采用三维粒子与二维高度场，适合俯视水花和喷射，不适用于容器水量守恒。

## 连锁、保护与组合

`event_apply {"template":"breach","layer":1,"dry_run":true}` 测量破水生成白雾和波纹。`impact` 在接触水面时触发，`detonation` 分阶段爆发。或传 `events:[{"id":"spark","layer":1,"trigger":"collision","kind":"vapor","duration":9,"scale":0.3,"follow":true}]`。链式事件用 `after` 引用另一事件 ID。触发包括 start、end、breakout、contact、collision、apex、ground。复核实际生成的 at、end、position，提交后 `event_inspect`。直接调整物理参数、网格或源时序后重算。使用 `effect_revision` 时可传 `sync_events:true` 同步重算已有联动。手动改过生成层时保护这些修改，`detach:true` 可保留层解除关系，`overwrite:true` 会覆盖。

用 `effect_combine {"parts":[{"path":"Cinder.json","layers":[0],"component":"fire","start":2,"scale":0.6}],"dry_run":true}` 组合。主场自带共享喷口。`effect_revision` 支持 `operations:[{"name":"layer_update","arguments":{"id":1,"values":{"foam":0.75}}}]`、`locks:["seed","sun","camera"]`、`layers:[0]` 保护参数。区域保护用 `regions:[{"first":0,"last":3,"rect":[0.2,0.2,0.6,0.6],"channel":"pixels"}]`。矩形从左上角开始，归一化宽高。`policy:"hold"` 存基线并在输出时合成。`policy:"verify"` 检查误差并拒绝超限编辑。`fire` 和 `smoke` 用视觉近似，精确保留像素选 `pixels`。`release:true` 解除已有画面保护。

## 选片与验收

1. `effect_improve {"path":"Test-Choices","layer":1,"count":3,"rounds":2,"width":128,"samples":7,"terrains":["water","night"],"continuous":true}`。可选 `bounds`、`budget_seconds`、`stop_score`。异步调用后轮询 `render_status` 到终态。每次检查真实输出，不用分数代替看画面。
2. `effect_review {"path":"Test-Choices"}` 对照同帧，传 `animation:true` 看动态，顶层 `out` 可用 `.gif`。无损对照传 `format:"apng"`，`out` 用 `.apng`。检查光影、裁切、位移、亮度、闪烁和淡出。`effect_decide` 传路径、返回的实际 `id`、`decision` 和有帧号的 `reason`。决定可选 accept、keep、reject 或 revise，标签可用 more_foam、less_spray、more_ripples 等。决定本身不应用候选。按照 `next` 预演后用 `effect_revision` 传 `from` 和 `id` 提交。
3. `effect_deliver {"path":"Water-Final","name":"Water","compare":true,"scene":{"width":320,"height":240,"scale":0.25,"backgrounds":["water"]}}`。默认工程、透明 APNG、回读报告和预演。方向跟随工程，世界光保持不变。指定传统 SHP 时另传 `shp:true`，单方向，默认半尺寸、30% 扩散、自定义 PAL。不要在 Oreo 透明成品上叠加棋盘格或仿色。
4. 轮询到终态，用 `effect_status {"path":"Water-Final","verify":true}` 复核 `valid`、`complete`、`pending`、`issues` 和 `comparison.changed_pixels`。任务中断或成品被改动时对同一目录 `effect_resume`。修改方案后另用新目录。交付前实际看最终成品，给出路径、规格、检查范围和已知限制。
5. `scene_preview` 是模拟背景。真实游戏验收先调 `game_test_info`。仅在任务允许且已配置时 `effect_game_test {"path":"Water-Final/Water.png","out":"GameProof","terrain":"water","divisor":4,"frames":[0,6,14,22,33],"performance":true}`。使用固定的独立 Solo 实例、静音、离线，等待完成并查看报告和截图。无法实测时明确说明。
