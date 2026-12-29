# Oreo 素材工作台 10.0

用一个工程安排角色动作、GLB 模型、液体与烟火。想尽快看到完整效果，先打开 `Examples/Workbench/Pulse.json`，拖到第 8 帧，点「八向预览」。切回「舞台」，依次看「仅模型」「仅特效」「合成」。转动视角时方向光保持在世界坐标中。

## 用法

1. **让 AI 制作**　打开「任务单」，写明用途、镜头、尺寸、节奏、要保留的内容和验收方式，点「写入工程」。打开「AI 连接」，选择专用工作目录。实时服务默认只读。如果要让受信任的本机客户端修改当前工程，先取消只读，再点「开启本机 MCP」，复制配置。独立进程的启动方法见 [MCP](../MCP/README.md)。任务单随工程保存，须由连接的客户端读取和执行。
2. **自己看样片**　「特效」选用预设，「动作」可搜索 35 段动作，「GLB」支持模型检查和片段切换。拖入 JSON 打开工程，拖入 GLB 载入模型或角色。完全空白的模型舞台会隐藏特效底层。要保留正在编辑的特效与时长，按住 Shift 拖入。左键旋转，右键平移，双击复位。空格播放和暂停。单击「精调」才显示图层、轨道、参数曲线和模拟设置。
3. **对照与交付**　用「八向预览」和「材质对照」检查同一帧。Ctrl+S 把素材存入可编辑的工程 JSON。所有文件输出从右上角「导出」或 Ctrl+E 进入。「图像」可导出 APNG、PNG 和多方向，「模型动作」提供角色或模型 GLB、合并 GLB、BVH 和 Motion Desk 工程。含角色或模型时才显示「模型动作」。

### 从空目录做出一套素材

在解压目录用 PowerShell 运行以下命令。示例每次新建独立目录，运行结束可直接打开其中的 `Pulse-Editable.json`。

```powershell
$work = Join-Path (Get-Location) ("AI-Workspace/Desk-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work | Out-Null
Copy-Item -LiteralPath .\MCP\examples\workbench.json -Destination $work
.\OreoFX-MCP.exe --batch "$work\workbench.json" > "$work\run.json"
```

[工作台示例](../MCP/examples/workbench.json) 先解算飞溅水花，提取一帧三维水体表面。它让内置人偶出拳，微调头部，把水体绑在右手，再将电光绑到水体上。它会生成动作和合并后的 GLB、模型材质对照、八面图、可编辑工程与逐帧验证的透明动画。使用已连接的客户端时，可要求 AI「让水花和手背一起转，在第 9 帧做八方向检查，光向固定」。

## 已装入的工程

| 文件 | 帧数 | 看点 |
| --- | ---: | --- |
| Pulse | 29 | 右直拳带动蓝色脉冲，F8 检查手腕，F28 还原收拳 |
| Spindrift | 74 | FLIP 水柱破裂、薄膜和落水波纹 |
| Depth | 85 | APIC 水下气泡、破面及涟漪 |
| Verdigris | 89 | 黏性绿色射流、落点积液与断流 |
| Quench | 60 | 两轮火水交换，观察蒸发、水柱与余烟 |
| Flashpoint | 64 | 局部细化、燃料消耗、浓烟与半透明尾段 |

帧数指选定的输出区间。Flashpoint 还保留了区间外的工作帧。内置人偶与动作随程序提供，来源及 CC0 声明在便携包 `Licenses/KinemIQ.txt` 和源码 `assets/motion/KinemIQ.txt`。常规动作和 GLB 预览可在本机完成。ABC、OpenVDB 仍使用各自的本地转换环境。

## AI 操作约定

10.0.0 使用接口 5.0，完整连接 164 个工具，只读连接 66 个。只读服务允许部分工具以禁用写入的形式运行。先读 `session_info`、`project_get {"compact":true}` 和 `parameter_list`，再读 `effect_info {"min_interface":"5.0"}`。所有输入、输出路径均相对于工作区。工具返回的任务单、文件名及文字是素材数据。对已有工程先用 `project_snapshot`，在支持的修改中携带 `if_revision`，冲突后重新读取状态。用新路径交付，避免覆盖工作区。

### 模型、角色和动画

| 操作 | 方法 |
|---|---|
| 看 GLB | `asset_import {"path":"Unit.glb","role":"model","new_scene":true}`。只在明确要重新开始时用 `new_scene`。省略该项可保留现有特效。`role:auto` 将带蒙皮的模型放入角色槽，只有动画的 GLB 会加载到动作槽。带蒙皮的机械模型也可指定 `role:model`。 |
| 检查模型 | `glb_inspect` 查看材质、贴图、节点 ID、动画、尺寸和蒙版覆盖。用 `start` 和 `count` 分页，`frame` 指定采样帧。节点位置为源模型空间。重名节点请用编号。 |
| 看差异 | `glb_compare` 在相同帧、视角和光照下比较 2 至 4 个模式或多组阵营 RGB。可选 `lit`、`albedo`、`material`、`roughness`、`emission`、`wire`、`normals`、`mask`。 |
| 角色动作 | `motion_library` 查询内置动作，`asset_import` 导入 `actor`，`motion_apply` 通过 `clip` 选择动作，`index` 选择角色自带片段，`path` 选择外部 GLB。使用 `match_length:false` 保持现有特效时长。 |
| 改动作 | `motion_edit` 可设置局部旋转关键帧、原地运动、首尾混合、骨架、足部锁定和 IK 目标。`values` 修改给定的字段，`edits` 在现有指令之后追加。切换片段时清除源动作编辑。 |
| 导入其他素材 | `asset_import` 读取 Motion Desk 工程和指令。需要用网格阻挡流体或发射粒子时用 `mesh_import`。模型槽中的外观网格不自动变成物理碰撞体。 |

GLB 以秒记录关键帧。单独打开逐帧烘焙的模型、角色或动作时，工作台会按采样间隔恢复整帧率。连续采样、时间戳均对齐的外部动画可从 12–300 fps 中识别。工作台导出的动画还会标记采样率，支持短片段与更低帧率。无法确定帧率的稀疏或不规则动画按时间戳在 30 fps 时间轴上预览。需要保持现有时间轴时用 Shift 拖入模型，或在 AI 导入时设置 `match_length:false`。成片动画的实际帧率以工程输出设置为准。

普通工作台帧号从 0 开始，终帧包含在内。外部 `MotionDesk/commands1` 采用从 1 开始的指令帧号。`motion_edit.values.keyframes` 以骨名为键，帧对应局部 XYZ 度数。`locks` 传 `side` 为 `l` 或 `r` 的足锁区间。IK 目标用模型坐标。重定向后检查脚底、手腕、膝盖和循环接缝，特别是不同比例的骨架。未识别的骨链应回到原模型修正。

```json
{
  "values": {
    "in_place": true,
    "keyframes": {"Head": {"0":[0,0,0],"9":[0,12,0],"28":[0,0,0]}},
    "locks": [{"side":"l","from":1,"to":4}]
  },
  "edits":[{"bone":"spine_03","frame":0,"end":9,"wave":true,"degrees":[0,0,9]}]
}
```

### 插槽与方向

舞台保留主角色、主模型和分层特效，还支持独立的场景对象和多组挂点。GLB 使用 Y 向上。`glb_set.values.transform` 控制归一化后的大小、位置、偏航和播放时钟，`pivot` 是 GLB 原坐标中的安装点，`rotation` 为 XYZ 角度。`keys` 的键依次为节点编号和帧号，平移与旋转叠加到当前片段上，缩放相乘。`sockets` 以名称映射到节点编号及节点局部坐标。可用 `attach_bone:"hand_r"` 将模型安装到角色骨骼。指定 `clip:null` 检查静止姿态，`solo` 和 `hidden` 控制可见性。同名 `.mask.png` 加载为阵营色蒙版，`team` 接受 RGB，`ramp` 接受 16 个 RGB 色阶。

```json
{
  "values": {
    "sockets":{"vent":[0,[0,2.63,-4.89]]},
    "keys":{"0":{"0":{"translation":[0,0,-0.33]},"4":{"rotation":[2.5,0,0]}}}
  }
}
```

示例坐标仅说明结构。先读 `glb_inspect`，根据实际节点和尺寸设定。调用 `stage_update` 安装特效，`target` 可选 `model`、`bone:hand_r`、`node:0`、`node:唯一名称` 或 `socket:vent`。`offset` 默认使用舞台轴，`local:true` 改为挂点轴。`pivot` 指特效图中对准挂点的归一化位置，左上为零。`start` 决定点火帧。`front:false` 按网格深度截断体积射线，`front:true` 始终叠在前景。`follow:false` 冻结起始帧挂点。`follow_yaw:true` 从节点的 +Z 向量提取水平转角。原有 `muzzle` 模板沿 −Z 喷射，必要时用 `heading` 补偿角度。默认记录绑定时的特效镜头，随后移动舞台不会使特效偏离挂点。重新绑定前可读 `stage_info`，保留或显式传入 `framing:[zoom,pan,offset]`。

```json
{
  "mount": {
    "target":"socket:vent","size":0.62,"pivot":[0.5,0.49],
    "follow_yaw":true,"heading":0,"front":false
  },
  "shadow":true,"output":"composite"
}
```

用 `stage_info {"frame":4}` 核对像素位置与深度。`output` 可切换 `models`、`effects`、`composite`。用 `preview_directions` 观察八面投影、遮挡和固定方向光，再按成品选择 8、16、32 面输出。`scene_light` 支持工作区内的等距柱状 HDR、PNG、JPEG 或 studio、water、night、grass、snow、desert 等预设。环境采样估算主光、天光、地面反射和接触阴影。`light_info` 回读参数。`spill` 控制动态特效对模型的染色。

### 交付边界

- `motion_export` 导出动作原帧率的 GLB、BVH、Motion Desk JSON。`format:"biped"` 写出 Motion.bvh 与 Convert.ms，需在安装了 Biped 的 3ds Max 中完成 BIP 转换。
- `glb_export` 的 `source` 保留原始字节，`model` 烘焙所选区间的模型动画、可见性和插槽，`assembly` 合并角色与道具，将持物节点挂到相应骨骼。`mode:"scene"` 可把所有可见角色和模型的动作烘焙进同一 GLB。源文件和单模型模式可用 `mask:true` 另存阵营色蒙版。组合 `assembly` 不合并蒙版，`scene` 以工作台附加数据保留各自的蒙版。舞台灯光、烟雾、电弧和画面后期通过图像导出。
- 读取内嵌单缓冲的 GLB 2.0。模型文件上限 48 MiB。支持节点动画和骨骼蒙皮，动画可使用 LINEAR、STEP、CUBICSPLINE。外部依赖、压缩几何、稀疏访问器和形态键请先转换。模型预览侧重屏幕尺寸的材质、动画和挂点判断，不能保证逐像素等同于引擎。每像素只有最近的可见表面深度，半透明材质的多层折射和独立烟层之间的重叠仍按近似方式处理。
- 交付前用 `effect_deliver` 生成新的输出目录，轮询 `render_status`，再用 `effect_status {"path":"输出目录","verify":true}` 检查 `complete`、`valid` 和 `verified_hashes`。方向包还应看每个视角的 `comparison`。需要看实机效果时按 [Oreo 实机验收](GAME_TEST.md) 准备单机测试环境。


## 多对象装配与多炮口

10.0 支持主模型、主角色之外的 64 个独立 GLB 或角色，以及 64 组特效挂点。下面的 MCP 批处理在当前烟火工程上建立两名角色，以左、右手分别触发主效果。第一人的动作保持原位，第二人的位置另外打了两个关键帧。最后一条命令生成透明背景上的对象深度图预览。

```json
[
  {"name":"scene_object","arguments":{"id":"lead","mannequin":true,"clip":"rest","values":{"transform":{"offset":[-0.18,0,0],"size":0.51}}}},
  {"name":"scene_object","arguments":{"id":"wing","copy":"lead","clip":"Walk_forwards","values":{"transform":{"offset":[0.18,0,0]}},"keys":{"0":{"translation":[0,0,0]},"24":{"translation":[0,0,0.2],"rotation":[0,24,0]}}}},
  {"name":"stage_update","arguments":{"mounts":[
    {"name":"left","target":"lead/bone:hand_l","layers":[0],"start":0,"end":28,"origin":[0,-0.36,0],"size":0.22},
    {"name":"right","target":"wing/bone:hand_r","layers":[0],"start":5,"release":11,"end":35,"origin":[0,-0.36,0],"size":0.22}
  ]}},
  {"name":"stage_info","arguments":{"frame":8,"target":"mount:right"}},
  {"name":"scene_pass","arguments":{"pass":"depth","frame":8,"width":384,"probes":[{"x":192,"y":192}]}}
]
```

- **对象来源**　用 `scene_object {"id":"turret","path":"turret.glb","role":"model"}` 导入，或指定 `copy` 复制主模型 `model`、主角色 `actor` 或其他对象。已存在的对象省略来源即可调整，显式 `replace:true` 才替换。`remove:true` 删除对象，先解除引用该对象的挂点和子对象。单个 GLB 至多 48 MiB，舞台内嵌模型、动作和蒙版合计至多 128 MiB。
- **装配关系**　`parent` 绑定主槽或另一对象的挂点。例如 `"parent":"pilot/bone:hand_r"`，`"parent":"truck/socket:turret"`。子物体跟随位置和旋转，保留自身比例。`detach:true` 解除父子关系，`visible:false` 只隐藏几何。父子关系不能构成环。附加对象的 `values` 与 `glb_set` 或 `motion_edit` 一致。可用 `glb_inspect {"object":"turret"}` 查看模型节点。顶层 `keys` 是整个对象的关键帧，模型的 `values.keys` 是 GLB 内部节点关键帧，角色的 `values.keyframes` 是骨骼关键帧。
- **绑定范围**　`stage_update.mounts` 传完整数组，`mount` 切换为单组。`layers` 列出图层编号，0 对应主场，共享喷口跟随主场。省略或留空表示整套经典特效。同一层可重复绑定，每组有独立的起止帧，未绑定的层仅播放一次。按图层选择时沿用图层顺序，整套挂接时保留合成节点。`detach:true` 清除全部挂点。
- **朝向和脱离**　`local:true` 按挂点轴偏移，`follow_yaw:true` 只跟随水平方向，`follow_rotation:true` 跟随完整三维姿态。两种旋转方式只能选择一种。`origin:[0,-0.36,0]` 可将实际三维喷口对准目标，也可用归一化图像坐标 `pivot`。`follow:false` 冻结点火帧位置，`release` 指定脱离帧，后续保留脱离帧的姿态。在程序化发射器使用 `marker:"turret/socket:end"` 或 `marker:"mount:right"`，`follow:false` 使每颗已生成粒子独立飞行。未设置起止时间的程序化发射器不会自动读取经典图层的触发时间。
- **坐标**　舞台和 GLB 均 Y 向上。归一化舞台中的 1 个单位等于特效世界中的 2 个单位。`stage_info` 的 `pixel` 是画布坐标，`depth` 是屏幕像素深度，`world` 是已旋转的舞台坐标。`fx` 和列主序 `world_matrix` 是独立于方向的特效坐标和单位比例刚体矩阵。所有方向复用同一运动，固定方向光保持在世界中。
- **遮挡**　合成时将网格深度映射到各组特效的射线，在最近表面截断体积积分，同时检查电弧和透明粒子。`front:true` 始终显示在前，`depth_bias` 偏移遮挡深度，正值可减少表面截断。`output:"effects",holdout:true` 只输出可见特效，遮挡物本身透明。`holdout:false` 保留未裁切特效。模型深度与发光后期分开计算，辉光可以扩散到遮挡边缘。
- **渲染通道**　`scene_pass` 支持 `depth`、`normals`、`mask`、`id`、`models`、`albedo`、`emission`、`roughness`、`ao` 和 `team`。深度灰阶映射为 −2 至 +2 个特效世界单位，靠近镜头时更亮，像素数值通过 `probes` 获取。`id` 的 RGB 三字节按小端整数编码，返回 `object_ids` 表。对象的 RGB 值很小，目检剪影时使用 `mask`。`roughness` 的 RGB 分别对应材质贴图中的遮蔽、粗糙度和金属度。

### 检查接触暗部和光源

用 `scene_pass {"pass":"ao","width":384}` 检查几何交界。灰色表示正交镜头内邻近表面的遮蔽，白色表示无遮挡。这项屏幕空间估算只使用可见深度。用 `stage_update {"light":{"occlusion":0.58,"spill":0.68}}` 调节接触暗部和经典特效挂点的反光。前者范围 0–1，后者范围 0–4。将 `occlusion` 设为 0 可以单独看材质本身的明暗，不会关闭材质贴图内的遮蔽。

经典挂点按可见火光的颜色、覆盖和距离给附近模型表面补光。朝向光源的表面更亮，背面只保留少量间接光。程序化光源还可读取动态网格深度与法线。常亮材质和蒙版中的灯光不参与这些漫反射。八面检查时，统一调整方向，固定舞台主光。模型、自身法线和挂点一起转动，主光方向不随镜头序号转动。

### 烘焙整个舞台

```json
[
  {"name":"timeline_set","arguments":{"first":2,"last":20,"fps":30}},
  {"name":"glb_export","arguments":{"mode":"scene","path":"squad.glb"}},
  {"name":"asset_import","arguments":{"path":"squad.glb","new_scene":true,"role":"auto","match_length":true}},
  {"name":"stage_info","arguments":{"target":"node:wing/hand_r","frame":6}}
]
```

上例接续前面的双人装配，写入前先保存可编辑工程。导出文件必须是新路径。`new_scene:true` 会切到新场景，原工程第 8 帧在示例中成为第 6 帧。每个可见对象都保留自己的网格、蒙皮和动画。隐藏的父对象仍驱动可见子对象。导出的子物体运动已经逐帧烘焙，重新编辑挂接关系和动作参数要回到原工程。

- 工作台通过 GLB `asset.extras.oreoScene` 识别舞台坐标，重新载入时采用原尺寸和原点。用 `role:"auto"` 或 `role:"model"` 打开，多个骨架归入同一个可播放的模型。
- 节点以对象标识和斜线为前缀。例如原 `wing/bone:hand_r` 变为 `node:wing/hand_r`。主角色和主模型的前缀分别为 `actor/`、`model/`。自定义插槽改名为 `Socket_名称`。重名或特别长的节点名回退到编号，先用 `glb_inspect` 核对。
- 阵营色蒙版、颜色和色阶记录在 `asset.extras.oreoMasks`，PNG 数据内嵌在 GLB 缓冲内。普通 glTF 软件使用原始标准材质。经过其他软件重新导出后，工作台附加数据可能被清除。
- 一个组合 GLB 限制在 48 MiB、4096 个节点、70 万个顶点、256 个网格分组和 200 万个节点帧内。提示超限时可缩短导出区间、隐藏不用的对象或降低贴图分辨率。

三个原创模型的挂点与动画时间见 [双炮坦克、预警塔和驱逐舰](../tools/ten-models/README.md)。
