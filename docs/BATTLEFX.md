# 把离线特效交给 Oreo BattleFX

工作台 10.1 把体积烟火、液体和其他透明序列烘焙成 `oreo.fx/1` 资源。每一档都有能单独在工坊打开的项目、材质、图集和时间轨。游戏端执行内置的采样和混合，体积模拟留在离线制作环节。导出不修改现有 Mod，不启动游戏，也不引入伤害逻辑。

## 从现成示例开始

在便携包根目录打开 PowerShell。以下命令在新目录生成内置烟柱示例。

```powershell
New-Item -ItemType Directory -Path .\Review
Copy-Item .\MCP\examples\battlefx.json .\Review\Run.json
.\OreoFX-MCP.exe --batch .\Review\Run.json
```

打开 `Review/Battlefield.png` 看第 24 帧。拖入工作台的是 `Review/Battlefield/Project.oreofx.json`。在工坊打开 `Review/Battlefield/high`，检查该档 `BattleFX.json`。示例使用地图起始事件，在格子 [48,48] 延迟 12 个逻辑刻播放一次。演示地图需包含此格子，其他地图应使用相应格子或路径点。

在工作台人工操作时，右上角「导出 → BattleFX → 烘焙三档工程…」使用当前工程的输出区间、分辨率、质量和所选方向，锚点为画布中心，默认监听 `BakedFX` 信号。若希望改为命中、开火或其他触发，使用下面的 AI 接口或在工坊中调整绑定。多面工程一次烘焙当前一面，镜头方向写入导出快照，保留世界光照方向，编辑器状态不变。

## 让 AI 接管

使用 `session_info`、`project_get`、`parameter_list` 和 `effect_info {"min_interface":"5.1"}` 核对工程、功能和参数。四个入口使用与工作台相同的工作区和路径限制。

| 名称 | 用法 |
| --- | --- |
| `battlefx_plan` | 读取目录、首张图像头、工程和运动配置。报告时钟、各层画布与锚点、命中时刻以及预算。不会渲染或写文件。像素、其他帧的格式和哈希在正式烘焙时逐一检查。 |
| `battlefx_bake` | 在计划参数上增加新的 `path`。工作区内父目录必须存在。MCP 返回任务后轮询 `render_status`，需要时用 `render_cancel`。实时编辑可传 `if_revision`。CLI 单次调用和批处理会等到任务结束。 |
| `battlefx_check` | 指定导出根目录 `path`，可以只选 `tier`。核对 SHA-256、实际 PNG 尺寸和解码、页间公共帧、有效像素、锚点、层时间、插件清单和 WGSL。`verify_sources:true` 另比对原始序列。 |
| `battlefx_frame` | 用 `path`、`tier`、原始帧号 `frame` 和最长边 `width` 回读图集。允许小数帧，尺寸范围为 64 至 1024。返回透明图像、参与层、采样源帧和混合比。CLI 可用 `--out` 保存到工作区新文件。 |

只读会话开放计划、检查和内存预览。现有文件及目录受保护，出错或取消后请保留日志并使用新目录。完整导出的最后一项是 `Bake.json`。缺少该文件的目录不能交付。校验检查收据所记录的文件内容，不作为第三方信任证明。

## 透明序列和运动配置

`project` 指向工作区内的工作台 JSON，省略时采用当前工程。改用外部素材时传 `layers`，不要同时传 `project`。以下为一个双层例子，交给 `battlefx_plan` 先查时序，随后传给 `battlefx_bake` 并增加 `"path":"Burst01"`。

```json
{
  "effect":"TowerBurst",
  "binding":{"event":"signal","name":"TowerBurst"},
  "motion":"Effects/motion.json",
  "layers":[
    {"directory":"Effects/Dust","name":"Dust","prefix":"Dust_","anchor":[1152,672],"scale":0.56,"weight":0.8,"stage":"ground"},
    {"directory":"Effects/Crown","name":"Crown","anchor":[640,864],"scale":0.28,"weight":2.9}
  ],
  "first":0,"last":359,"fps":30,"ticks_per_second":45,
  "impact":42,"keep":[43,48,49],"radius":7,
  "budgets":{"high":{"frames":108,"impact_frames":9},"medium":{"frames":64},"low":{"frames":24}}
}
```

- 一层对应一个目录，同层每张图像保持固定画布。支持含 Alpha 的独立 PNG，按文件名末尾十进制数字排序。`Dust_0043.png` 表示全局第 43 帧。`prefix` 为尾号之前的完整字符串。前缀混用、重复、段内缺号、APNG、整层透明等会报错。不同层起止号可以不同，区间外隐藏。每层命名应使用独立的短 ASCII 标识。
- 工程最多 8 个同步输入层，单张每边最多 8192，最多 16 Mi 像素。合计最多 20480 帧和 32 Gi 输入像素。分析阶段流式读取，不会把整段序列同时解码进内存。
- `motion` 接受带 `rate`、`impact`、`space`、`origin`、`loop`、`columns` 和 `rings` 的运动 JSON。`columns` 第一列为 `frame`，`rings` 按全局帧号严格升序。可省略不需要的字段。`rate` 和 `impact` 填补请求未指定的帧率与冲击帧。`origin` 只用于匹配 `space` 的序列或未指定空间的序列。不同画布优先逐层写锚点。数值通道在区间内简化为最多 32 键，随 `Motion.json` 保存误差和循环提示，便于工坊后续接地面波纹等效果。播放资源自身按单次循环生成，附加曲线需要在工坊项目中显式接线。
- `anchor` 从原画布左上角量像素，支持小数或画面外锚点。`scale` 是每个原始像素占用的游戏未缩放像素。`radius` 以格为单位，默认 7。统一裁剪仅去除全片透明空边并尽量保留两像素余量。`offset = (裁剪框中心 − 原锚点) × scale`。`size = 裁剪宽高 × scale ÷ (60 × radius)`。纹理预算改变精度，保留位置和比例。工坊若在触发时覆盖半径，需同时核对偏移。
- `stage` 支持 `ground`、`body` 和默认 `world`，`pass` 可取 0 至 3。同阶段和通道内使用输入顺序。`sensitivity` 可取 `none`、`flash`、`shake`、`distortion`。只在与实际内容匹配的图层设置，以便游戏端响应玩家的表现选项。
- `first` 和 `last` 首尾包含。默认按序列最早及最晚帧或工程输出段取值。`duration = round((last − first + 1) × ticks_per_second ÷ fps)`，至少 1 刻，最多 54000。默认时基 45 逻辑刻每秒，需按目标项目节奏核对。`impact` 仅保护采样，未将命中改为第零帧。绑定命中事件时若输入含投射前摇，通常应令 `first` 等于冲击帧，并移除完全落在区间外的输入层。
- 默认 `binding` 为与 `effect` 同名的 `signal`。例如 `{"event":"detonate","name":"MyWeapon"}`，名称需要从目标工坊核实。`start` 必须指定 `cell` 或 `waypoint` 其中一项。只有命名的独立 `animation` 可以申请 `replaceNative:true`，至少要保留一个可见的非地面层。部署前在副本确认低画质、遮挡、无效资源和原生表现回退。

## 帧数与显存

| 独立项目 | 图集像素总上限 | 格子最长边 | 每层目标帧数 | 冲击起连续帧数 |
| --- | ---: | ---: | ---: | ---: |
| high | 23,068,672 | 768 | 144 | 8 |
| medium | 10,485,760 | 512 | 80 | 5 |
| low | 4,194,304 | 320 | 40 | 3 |

默认导出全部。可指定 `tiers:["medium"]`，也可传 `budgets.medium`。每档 `pixels` 为 4096 至 25165824，`edge` 为 8 至 1792，`frames` 为 2 至 512，`impact_frames` 为 0 至 32。若只设置一项，其余沿用默认值。层 `weight` 在 0.05 至 20 之间，用于分配图集像素和页面。

程序统计 28×28 分区的 Alpha 与预乘颜色变化。每层强制保留首尾、首次和末次可见及两侧透明样本、亮度与覆盖峰值、命中前一帧、命中连续区间及 `keep`。剩余帧向运动剧烈区间倾斜。`frames` 是目标数，遇到强制帧过多或 32 个绘制层上限时会报告修订。像素上限包含空格和跨页共用帧。

每页最多 32 键，整张图最多 400 万像素、4096 单边、16 MiB 编码。每个相邻页共享一个像素完全相同的接缝帧，时间段左闭右开。所有基础页都计入加载占用，同一逻辑层同一时刻只绘制一页。`rgba_bytes` 为解码后 RGBA 原始字节，未计驱动和渲染目标。每档为独立项目，按设备或发布目标选择一档。同一档还需要验证游戏自身的运行画质选项。

输入按直通 Alpha、sRGB 颜色解释。缩放在近似线性光的预乘空间完成，再还原成直通 Alpha，并填充透明边缘的 RGB。着色器调用 `fx_smooth_image` 平滑混合时间邻帧。若上游已经把黑底烘焙进颜色，请先在来源项目重新导出正确透明序列。

## 可选高清分页

默认导出保持基础格式。先在目标工坊核对材质是否支持 `detail`。支持时，给 `battlefx_plan` 和 `battlefx_bake` 增加同一个 `detail` 对象。增强只应用于 `high` 目录，已有的基础纹理和时间轨继续负责回退。旧版工坊应使用省略 `detail` 的烘焙配方或未增强档位。

```json
{
  "detail": {
    "layers":["Crown"],
    "mode":"all_frames",
    "rate":3,
    "edge":1024,
    "pixels":100663296
  }
}
```

- 默认 `mode:"adaptive"` 保持普通版的选帧与格子大小。`rate` 为 1 至 4，默认 2。每两个原基础帧之间采用最近的原序列帧，恰好位于中点时取较晚的一帧。`rate:1` 可单独提高空间精度。
- `mode:"all_frames"` 为选定层重排基础帧。首个可见帧开始，按 `rate` 步长取样。保留最后一个可见帧之后的首张透明帧，只在原序列有这张帧时使用。冲击时刻和手动指定的 `keep` 仍受保护，必要时会细分区间。该层的精确步长优先于 `budgets.high.frames`。导出器检查首个可见帧至收尾的全部源帧都出现在高清流，保留原全局时钟。若超过单层 512 个基础样本或多层 32 页的上限，请提高步长、裁短输入或拆分效果。
- 单层可省略 `layers`，工程视图默认层名为 `Studio`。多层需指定名称，一般只增强主体火焰、烟雾等一至两层。游戏端同时可容纳的高清页有限，优先让地面灰尘和远景继续使用基础图集。
- 额外页上限为 96 张、96 Mi 像素。每页不超过 4096 单边、4194304 像素和 16 MiB。高档项目基础与增强 PNG 的编码总量上限为 120 MiB。若实际压缩后超限，会在写入增强图前按剩余空间重算并提醒。若无法维持至少等于基础格子的尺寸，导出会停止并指出预算问题。`edge` 为 8 至 2048，默认 1024。不会把原图放大。
- 每种基础材质有 N 帧，高清时间轴使用 `(N-1) × rate + 1` 个时刻。一页 M 格，相邻页共享一个完整格。末页多余格子重复末帧。`battlefx_check` 报告 `detail.tiles` 的 `source_frames` 和 `source_range`、`detail.all_png_bytes` 等，并逐页核对接缝与末格。采样时刻数 `samples` 可大于不同的源帧数。

随包 `MCP/examples/battlefx-hd.json` 是可单独运行的高清示例。它把工作台烟柱转成低成本基础材质与全帧高清页。`battlefx_frame` 默认在有增强时回读增强数据，传 `detail:false` 可对照回退。同一视点分别输出 `Enhanced.png` 和 `Fallback.png`。这是离线解码演示，不包含游戏运行时的缓存换入、调度或瞬时降档。

## 检查与移交

```powershell
.\OreoFX-MCP.exe --root .\Review --call battlefx_check '{"path":"Battlefield","verify_sources":true}'
.\OreoFX-MCP.exe --root .\Review --call battlefx_frame '{"path":"Battlefield","frame":42.5,"tier":"low","width":640}' --out Low.png
python -B .\tools\battlefx\verify_forge.py --studio "D:\Trusted\OreoStudio.exe" --bake .\Review\Battlefield --pack
```

最后一条需要 Python 3.9+ 和受信任且具备 BattleFX 的 OreoStudio.exe，请替换示例路径。只对刚导出的独立项目运行。脚本比较实际文件与收据，用本地工坊进行 `fx.validate`、`project.index`、`fx.inspect` 和三个质量档的 `fx.profile`。`--pack` 会本地构建和验证 `.oreopak` 并比对包内素材，可加 `--tier low` 只处理一档。脚本不联网、不发布、不启动游戏。

`Recipe.json` 记录请求，`Sources.json` 记录每帧哈希。工作台工程输出还包含可编辑的 `Project.oreofx.json` 和本次区间的 `Frames`。工程引用的外部模型、贴图和缓存需自行保留。外部序列的复查依赖原工作区，游戏端仅需对应档的项目内容或验证后的包。

接入已有 Mod 前先复制到隔离工作区，合并 `BattleFX.json` 的材质、效果和触发，核对同名项。插件 `game.json` 需登记相应 PNG、WGSL 和效果索引，保留目标 Mod 原有资源和插件。重新跑工坊检查和静音游戏验收，检查地形遮挡、单位交叠、多个同时触发、降档和低帧率。图集回读是 CPU 合成抽查，实机结果仍需另行确认。
