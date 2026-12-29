# 烟火、液体、粒子和碰撞体之间的三维场

三维场用名字连接不同的模拟。例如先让粒子沿涡流飞散，再把它们的温度和速度注入主烟火。如果只想观察烟雾运动，用 `field_probe` 或 `field_slice` 即可，无需向工程添加数据。

## 试做一圈火焰

把下面的数组另存为新工作目录里的 `jobs.json`，在该目录运行 `oreofx-mcp.exe --batch jobs.json --root .`。示例先创建工程和三维涡场，让环形发射器在出生时采样。粒子沿切线散开，热量随寿命衰减。下一步把四个物理量交给烟火解算器，再把模拟后的气体流速和温度保存为另一组通道。最后重开工程，输出第 3、7、14、23 帧的对照图。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"simulation_set","arguments":{"grid":128}},
  {"name":"parameter_set","arguments":{"values":{"fluid.jets_only":true,"fx.wave":false,"shading.show_sparks":false}}},
  {"name":"fluid_settings","arguments":{"profile":"burst"}},
  {"name":"field_write","arguments":{"channel":"swirl","shape":"vortex","grid":32,"center":[0,-0.33,0],"radius":0.54,"value":[0.043,0.043,0.043]}},
  {"name":"simulation_graph_set","arguments":{"system":{
    "seed":274,"backend":"cpu","attributes":{"wind":[0,0,0],"heat":1.0},
    "emitters":[{
      "name":"pilot","shape":"ring","position":[0,-0.33,0],"radius":0.19,
      "speed":0.015,"speed_spread":0.7,"velocity":[0,0.012,0],
      "count":64,"life":11,"size":0.007,"color":[1,0.42,0.09,0.9],
      "spawn":[{"op":"sample","channel":"swirl","target":"wind"},{"op":"add","target":"velocity","value":"wind"}],
      "update":[{"op":"set","target":"heat","value":"max(0,1-t)"}]
    }]
  }}},
  {"name":"field_bake","arguments":{
    "source":"particles","emitter":"pilot","prefix":"jet.","first":0,"last":11,"grid":32,
    "channels":["temperature","density","fuel","velocity"],"attributes":{"temperature":"heat"},
    "gain":{"temperature":0.42,"density":0.24,"fuel":0.25,"velocity":0.7}
  }},
  {"name":"field_probe","arguments":{"source":"bank","frame":2,"point":[0.2,-0.31,0]}},
  {"name":"field_slice","arguments":{"frame":6,"channel":"temperature","axis":"y","position":-0.24,"size":256},"out":"fire-cut.png"},
  {"name":"field_bake","arguments":{"source":"gas","channels":["velocity","temperature"],"prefix":"gas.","first":3,"last":15,"step":3,"grid":24}},
  {"name":"project_save","arguments":{"path":"fire-ring.json"}},
  {"name":"project_open","arguments":{"path":"fire-ring.json"}},
  {"name":"preview_sheet","arguments":{"frames":[3,7,14,23],"columns":2,"width":256,"background":[22,27,38]},"out":"fire-ring.png"}
]
```

检查 `fire-cut.png` 的环心和边缘温度，再看 `fire-ring.png` 中亮焰转为烟圈的时间。想让旋转更强，可提高 `swirl` 的三个分量，然后重烘焙 `jet.` 和 `gas.`。想让烟圈更浓，可只调 `density` 的增益。要避免额外的中心火球，保留 `fluid.jets_only:true`。真实会话写入前先取最新修订号，按会话要求传 `if_revision`。

## 选择工具

| 命令 | 适用场景 |
| --- | --- |
| `field_info` | 查询已有通道、维数、峰值、时段、注入目标、待重烘焙的通道、内存开销、粒子属性和烟火参数范围 |
| `fluid_settings` | 设置主烟火或独立烟火的燃烧、输运和散射，详见[高阶火烟求解](SOLVER.md) |
| `field_write` | 创建自定义标量场、矢量场、距离场或随时间变化的一组采样 |
| `field_bake` | 从气体、粒子、液体或碰撞体提取一组通道，或用 `source:"refresh"` 按依赖顺序重烘焙过期通道 |
| `field_probe` | 查询实时气体、碰撞表面、液体、粒子或已保存通道，便于自动诊断 |
| `field_slice` | 输出带最小值、最大值和比例的 PNG 截面，适合观察界面、运动和耗氧 |

体积在 `[-1,1]³` 内，Y 向上，中心为原点，速度按每帧的位移表示。气体以主解算器局部坐标和源帧采样，忽略后续的画面缩放、相机旋转与镜头模糊。粒子、液体和碰撞体烘焙使用场景帧。需要空间对齐时，优先让主烟火从 0 帧按原速播放，保留单位姿态。所有帧号从 0 开始。

### 读取场

`source:"gas"` 直接读取活动主烟火的速度、墨量、温度等原始网格。求解器会恢复必要的检查点并重算目标帧压力。纯冲击波、解析蘑菇云、VDB 回放等没有可读取的主烟火时，请选用独立保存的 `source:"bank"` 通道。对命名场或粒子做采样时，体积外返回零。工具中的探针坐标须在体积内。

- `field_probe` 可以传一个 `point`，也可以传 `points:[x1,y1,z1,x2,y2,z2]`，最多 42 点。可传一个 `channel` 或一组 `channels`，省略时读取该来源的默认通道。返回的 `grids` 列出每个通道的采样网格。
- `source:"liquid"` 或 `source:"particles"` 可对当前帧临时采样，无须先烘焙，不写入通道，也不改变工程。两者支持 `grid`、`gain`，前者可传液体层 `layer`，后者可传 `emitter`、`attributes`、`average`。单帧临时场使用与烘焙完全相同的算法，相同网格与参数可直接比较。用 `field_slice {"source":"liquid","frame":8,"axis":"z","grid":48}` 看水面正负距离，或用 `field_probe {"source":"particles","frame":4,"channels":["velocity","density"],"point":[0,-0.3,0]}` 看粒子运动。
- `field_slice` 的 `axis` 是剖面的法线方向。`position` 在 −1 到 1 之间，默认 0。`size` 取 32 到 512，默认 256。矢量默认显示模长，也可指定 `component` 为 `x`、`y`、`z`、`w` 中存在的一项。负值用蓝色显示，亮度对应绝对值。多帧比较时固定正数 `scale`，避免每帧自动归一化。
- 温度、压力、氧气和燃烧数值采用引擎单位。气体的 `reaction` 表示燃烧残留强度。`vorticity` 和 `speed` 为非负模长。它们适合比较同一特效的帧和参数。

### 用碰撞表面引导粒子

以球体和水平面为例，让粒子在出生时读取距离与法线，从球体内部沿法线弹出。下面的批处理可在新的工作目录中独立运行。第 0 帧的探针位于球内，预期 `distance` 为 −0.125，法线指向 X 正方向。看 `particle_inspect` 返回的自定义属性和速度，可以核对粒子是否读到了相同的场。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"simulation_graph_set","arguments":{"system":{
    "backend":"cpu","attributes":{"surfaceN":[0,0,0],"gap":0},
    "colliders":[{"shape":"sphere","radius":0.375,"velocity":[0.03125,0,0],"material":7},{"shape":"plane","material":2}],
    "emitters":[{"name":"push","position":[0.25,0,0],"spawn":[
      {"op":"sample","target":"surfaceN","channel":"wall.normal"},
      {"op":"sample","target":"gap","channel":"wall.distance"},
      {"op":"add","target":"velocity","value":"surfaceN * max(0,-gap) * 0.25"}
    ]}]
  }}},
  {"name":"field_probe","arguments":{"source":"colliders","frame":0,"point":[0.25,0,0]}},
  {"name":"field_slice","arguments":{"source":"colliders","frame":2,"axis":"z","size":256,"scale":0.4},"out":"wall-cut.png"},
  {"name":"field_bake","arguments":{"source":"colliders","prefix":"wall.","grid":25,"first":0,"last":4}},
  {"name":"field_probe","arguments":{"source":"bank","frame":0,"point":[0.25,0,0]}},
  {"name":"particle_inspect","arguments":{"emitter":"push","frame":1}}
]
```

- `field_probe` 和 `field_slice` 对 `source:"colliders"` 直接查询该帧的世界几何，返回的网格大小为 `null`。切片默认显示 `distance`。传 `channel:"normal",component:"y"` 可辨认朝上的表面。只有烘焙时才传 `grid`。粒子程序通过 `sample` 读取烘焙结果，高速接触仍应启用发射器的 `collide` 做连续碰撞检测。
- 碰撞体来自 `simulation_graph_set.system.colliders`。导入 OBJ、GLB 或 ABC 后添加 `{"shape":"mesh","mesh":0}`，用 `mesh_transform` 或动画片段改变网格。按最小有符号距离选取表面，所有返回量都属于同一个碰撞体。实体内部和指定平面的负侧为负。只有闭合且启用 `fill` 的网格有内部，开放面或未填充网格两侧均为非负。水面碰撞体 `shape:"water"` 是平面，起伏水面与湿度请用 `source:"liquid"`。
- `velocity` 为该表面从上一帧到当前帧的位移，`collider` 为列表中的零基编号，`water` 标记水面。没有活动表面时 `present=0`、`collider=-1`、`distance=4`，其他量为零。查询时先检查 `present`。若选择的全部采样帧都没有活动表面，烘焙会报错并保留原有通道。
- 建议用 `prefix:"wall."` 区分水面、粒子和碰撞体的同名通道。快照的法线插值后归一化，零向量保持为零。编号和标记使用最近空间样本和最近时间键，避免在材质交界处混出新的编号。烘焙 `material` 要求编号在 0 到 32767 之间，原生探针保留完整的 32 位无符号编号。移动快、薄壁或频繁启停的几何建议用 `step:1`，用原生探针对照网格精度。
- `gain` 只可缩放距离和速度。默认关闭注入。若开启 `inject:true`，必须选取 `velocity`，整个体积会收到各处最近表面的速度。要限制影响范围，可在粒子程序中按距离衰减。旋转相机、改灯光或单纯切换网格选择不需要重新烘焙碰撞场。改变所引用网格的位置、动画、填充状态或碰撞体参数后检查 `field_info.stale_channels`。

### 让烟火、液体与粒子共用障碍物

同一个碰撞体可以直接影响多个解算器，无需先做 `field_bake`。给 `simulation_graph_set.system.colliders` 中的目标物体设置 `gas:true`，主烟火就会按它的轮廓流动。设置 `liquid:true` 会让启用 `collision` 的液体层参与碰撞。两项默认均关闭，可各自启用。粒子是否响应碰撞由发射器的 `collide` 决定。下面的独立示例放置一个球形障碍物，分别输出碰撞距离、烟火温度和液体湿度的截面。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"simulation_set","arguments":{"grid":128}},
  {"name":"layer_add","arguments":{"kind":"splash","values":{"collision":true}}},
  {"name":"simulation_graph_set","arguments":{"system":{
    "backend":"cpu",
    "emitters":[{"name":"spray","position":[0,0.15,0],"velocity":[0,-0.06,0],"collide":true,"bounce":0.65}],
    "colliders":[{"shape":"sphere","center":[0.02,-0.18,0],"radius":0.11,"gas":true,"liquid":true}]
  }}},
  {"name":"field_info","arguments":{}},
  {"name":"field_probe","arguments":{"source":"gas","frame":10,"channel":"temperature","points":[-0.18,-0.18,0, 0.02,-0.18,0, 0.24,-0.18,0]}},
  {"name":"field_probe","arguments":{"source":"liquid","frame":10,"grid":48,"channel":"wetness","points":[-0.18,-0.18,0, 0.02,-0.18,0, 0.24,-0.18,0]}},
  {"name":"field_slice","arguments":{"source":"colliders","frame":10,"size":384,"scale":0.22},"out":"obstacle.png"},
  {"name":"field_slice","arguments":{"source":"gas","channel":"temperature","frame":10,"size":384},"out":"gas.png"},
  {"name":"field_slice","arguments":{"source":"liquid","channel":"wetness","frame":10,"size":384,"grid":48},"out":"water.png"}
]
```

对照三张切片，烟火和水花应从球体两侧绕开。两次探针都依次检查左侧、球心和右侧。球心落在障碍物内，温度和湿度应接近零，两侧则仍有读数。若把半径调得过大，球体可能覆盖整个发射源。

- `field_info.shared_colliders` 中的 `gas_indices`、`liquid_indices` 列出各自勾选的碰撞体编号。实际生效还要看当前帧是否落在 `start` 到 `end` 之间，以及网格是否启用。查看 `liquid_layers` 确认接收层 ID、活动状态与碰撞开关。例如 `layer_update {"id":1,"values":{"collision":true}}` 会启用第 1 层的液体碰撞，请按实际层号替换。
- `plane`、`water`、`sphere`、`capsule`、`box` 和 `mesh` 都能参与。给 `water` 开启共享后，平面负侧作为实体半空间处理。液滴按碰撞体运动，水面仍按独立高度场计算。湿度等通道使用随快照保存的实体掩码，避免网格插值把水分带入障碍物内部。若需要水面和烟火交换热量或冲力，可另外配置 `fluid_bake`。
- 导入网格原本的 `Solid`、`Both` 角色仍会自行参与碰撞。若只需要按 `marker` 挂接或额外旋转后的碰撞体，先将原网格设为 `mesh_set_role {"role":"Emit","replace":false}`，再用 `mesh_transform {"power":0}` 关闭发射。已有姿态键时也要将各键的 `power` 设为 0。保持网格启用。
- 仅读取几何时，`source:"colliders"` 会查询全部活动碰撞体。切换 `gas`、`liquid` 开关会使相应解算器的场快照待更新，原有碰撞距离和独立粒子快照仍可用。已启用自动气液联动时，受影响的另一端及采样这些场的粒子也可能需要重新烘焙。

### 写入场

`field_write` 需要 `channel`，`value` 用含 1 到 4 个数的数组。默认在原点写半径 0.4 的单位球。以下形状可组合成不同的运动源。

| `shape` | 控制 |
| --- | --- |
| `sphere`、`box` | `center`、`radius` 或三轴半长 `extent`，边缘由 `falloff` 柔化 |
| `torus` | `axis` 指定环面法线，`radius` 为主半径，`width` 为管半径 |
| `uniform` | 给整个体积赋同一数值 |
| `vortex` | 围绕 `axis` 旋转，三个 `value` 分量逐轴调节切向速度，中心速度趋近于零 |
| `sdf_sphere`、`sdf_box` | 乘以标量 `value` 的有符号距离，取 `[1]` 时内部为负，外部为正 |

可以用 `keys:[{"frame":0,"value":[0]},{"frame":8,"value":[0.2]},{"frame":14,"value":[0]}]` 制作脉冲。每个键继承外部形状设置，允许覆盖形状、中心、尺寸、数值等。按帧严格递增，最多 128 键，分量数量一致。时间插值混合相邻两张场，快速平移的窄源应增加中间键。默认 `hold:true`，首尾之外保持最近值。用 `field_write {"clear":true,"channel":"swirl"}` 删除指定场。省略 `channel` 并传 `clear:true` 会清空全部命名场。

### 烘焙和注入

`field_bake` 的 `first`、`last` 含首尾，默认取当前导出区间，`step` 默认为 1。即使步长没有落在末帧，也会采样末帧。默认 `hold:false`，区间外返回零。每次可烘焙 1 到 16 个通道。烘焙读取操作开始前的全部场，计算结束后一次性替换同名结果，避免边读边写导致跨帧反馈。修改源运动或上游场后，可显式调用 `field_bake` 的 `source:"refresh"` 重烘焙所需通道。

| `source` | 可提取的量 |
| --- | --- |
| `gas` | `velocity`、`pressure`、`density`、`temperature`、`fuel`、`tracer`、`oxygen`、`reaction`、`vorticity`、`speed` |
| `particles` | `density`、`temperature`、`fuel`、`velocity`、`count`，以及粒子的内建和自定义属性。可指定 `emitter` |
| `liquid` | `velocity`、`distance`、`wetness`、`height`、`foam`、`mist`。用 `layer` 选择液体层，距离在水下为负 |
| `colliders` | `distance`、`normal`、`velocity`、`present`，还可选 `material`、`collider`、`water`。按场景帧读取粒子系统中的碰撞体 |

- 粒子按二次 B 样条分配至邻近 27 个体素。默认标量累加，矢量按所在体素权重平均，权重不足 1 的边缘平滑衰减。可通过 `average:["velocity","temperature"]` 明确指定需要平均的通道，空数组表示全部累加。没有同名属性时，`density`、`temperature`、`fuel` 和 `count` 按每个粒子贡献 1 计算。
- `attributes` 可以把任意输出名映射到属性，支持 `"temperature":"heat"`、`"mask":"color.a"`、`"tint":"color"` 和 `"lift":"velocity.y"`。向量通道保留分量。粒子运动程序里用 `{"op":"sample","channel":"gas.velocity","target":"wind"}` 读取命名场，目标属性要预先声明，参见[可编程粒子](SIMULATION.md)。
- `field_bake.gain` 是按输出通道名设置的乘数，在存储前生效。粒子来源默认 `inject:true`，其余来源默认关闭。只读取数据或给粒子采样时传 `inject:false`。启用后按加前缀之前的名字将 `density`、`temperature`、`fuel`、`oxygen` 和三分量 `velocity` 写入主烟火。其他通道保存在场库中。
- `field_write` 通过 `injection` 指定以上五个目标之一，默认 `none`。其 `gain` 为单个数，范围 −10 到 10，只在注入时生效。每帧累加到烟火，负的温度输入可降温，正的氧气输入可减少缺氧。单次标量变化限制在 ±8，速度各分量限制在 ±0.2。每个物理目标最多一个写入通道，`prefix` 只区分保存的名字。
- 水面蒸发、气体冲力和双向降温可使用 [`fluid_bake`](LIQUID.md)，支持随动力学变化自动重算。这里的 `field_bake` 保存指定通道，适合跨系统采样。

### 输入改动后如何更新

用 `field_info` 检查 `stale_channels` 和每个通道的 `stale`。烘焙记录会随工程保存。更改粒子运动、关键帧、帧率、对应网格或粒子程序实际采样的场会使已有快照待更新。切换相机方位、重打光、增加与粒子程序无关的笔刷场可继续复用数据。没有来源记录的外部快照返回 `stale:null`。

调用 `field_bake {"source":"refresh"}` 会按依赖顺序更新全部过期快照。只更新部分结果时传入带前缀的完整通道名，程序会先重算必要的过期上游。已是最新的结果保持不变。打开工程、查看 `field_info` 或播放动画均不会自动重写命名场。

下面的批处理接着本页第一节的 `fire-ring.json` 运行。更改涡场后，先查看更新 `gas.velocity` 所需的步骤，再执行。第一轮只会更新它和依赖的四个 `jet.` 通道，`gas.temperature` 留到最后一个请求更新。

```json
[
  {"name":"project_open","arguments":{"path":"fire-ring.json"}},
  {"name":"field_write","arguments":{"channel":"swirl","shape":"vortex","grid":32,"center":[0,-0.33,0],"radius":0.54,"value":[-0.05,-0.05,-0.05]}},
  {"name":"field_bake","arguments":{"source":"refresh","channels":["gas.velocity"],"dry_run":true}},
  {"name":"field_bake","arguments":{"source":"refresh","channels":["gas.velocity"]}},
  {"name":"field_bake","arguments":{"source":"refresh"}}
]
```

- `dry_run:true` 只检查配方、当前输入、依赖顺序和批次上限。它保留现有 `stale_channels`，不启动场求解。查看返回的 `refresh.planned`、`upstream`、`groups` 和 `sample_frames`。执行后检查 `refresh.refreshed`、`unchanged` 和剩余的 `stale_channels`。真实编辑器会话可加 `if_revision` 保护当前修订。
- `field_info.channels` 中的 `reads` 记录上次烘焙读取的场。输入列表发生变化时，`current_reads` 会列出当前程序依赖。检查 `has_recipe` 和 `recipe` 可确认每个输出的输入名、前缀、步长、增益及粒子属性映射。网格、时间区间、保持方式、液体层和注入绑定随该通道保存。单纯更新记录且样本不变时，解算器仍可复用缓存。
- 每个快照仅保存自身的烘焙参数。刷新时会重新校验输出名、维数、来源和参数。只读取已保存的结构化参数，不会执行工程内的任意工具命令。同组某通道后来被 `field_write` 手调或改由其他来源生成，刷新其余通道会保留该修改。手调通道可以作为输入，直接把它指定为重烘焙目标会报错。
- 刷新请求仅接受 `channels`、`dry_run` 和 `if_revision`。如需改帧段、网格、增益，或 `has_recipe:false` 的快照缺少配方，请用具体来源重新烘焙一次。每次最多 8 组，合计最多 1024 个采样帧，同组的多个通道共享一次采样。超过时可先指定少量上游通道分批处理。
- `feedback:true` 表示快照依赖同名输入。存在循环、输入丢失或源属性变化时，应先修正依赖，例如将气体回读改为独立前缀并关闭 `inject`。执行时如遇预算不足、求解失败或输出不匹配，整次刷新回滚。原有快照仍可用于播放。

### 精度和预算

`grid` 指每轴样本数，默认 32，可取 4 到 64。样本位于单元中心，连续场采用空间三线性插值和时间线性插值。工程使用每个键独立峰值的有符号 16 位量化并压缩保存，内存和重开后的采样使用同一组数据。特别尖锐的高速区域建议提高网格、缩短步长。相同分量数下，32³ 的每键解码内存是 64³ 的八分之一。

通道名含 1 到 48 个 ASCII 字母、数字、点、下划线或短横线。每个工程最多 24 个通道，每个烘焙通道最多 512 个时间键。解码体积上限 128 MiB，编码数据上限 104 MiB，单次粒子烘焙不超过 800 万个样本。使用 `field_info` 观察余额。快速试做时可以先设 `grid:20`、`step:3`，确认范围后再提高精度。

一次碰撞场请求最多构建 1600 万个三角面，查询上限为 6400 万个加权采样单位和 1.28 亿次实际三角面测试。权重按每帧的活动碰撞体数量和网格加速树深度估算，多个通道共享同一次表面查询。达到限制时缩短采样区间、降低网格或切片分辨率，也可以用简化的碰撞网格。
