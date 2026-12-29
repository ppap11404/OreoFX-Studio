# 让 AI 制作可编辑的特效

工作台支持两种工作方式。已有工程只需加重烟雾、降低亮闪时，优先使用 `semantic_set`。要生成多喷口、运动轨迹、粒子群、定时爆发或自定义密度和速度场时，使用 `procedural_check` 和 `procedural_apply`。两者都保留可继续调整的原生工程数据。

## 从样例开始

先读取 `project_get`、`parameter_list` 和 `creative_info`。最后一个工具返回语义滑块的参数映射、配置档、可用指令、几何函数、资源限制和一份小脚本。已经打开旧工程时先保存副本。以下样例按橙焰预设、72 帧、30 fps 设计，其他长度会影响运动和消散。

| 脚本 | 适合观察 | 可覆盖的输入 |
| --- | --- | --- |
| [radial-ignition.json](../examples/scripts/radial-ignition.json) | 放射喷流、二次爆发、碎片和火转烟 | `arms` 喷口数、`dust` 烟量、`aftershock` 为 0 或 1 |
| [jade-vortex.json](../examples/scripts/jade-vortex.json) | 局部环流、翡翠色焰环、随亮度变化的粒子 | `spin` 旋向和强度、`intensity` 热源强度、`duration` 注入帧数 |
| [cobalt-sweep.json](../examples/scripts/cobalt-sweep.json) | 两束沿曲线运动的蓝焰、撞击和余烟 | `travel` 交汇帧、`span` 起始半跨度、`bow` 弧高 |

将脚本复制到 MCP 工作区。先让 `procedural_check` 读取相对路径和输入覆盖值，确认 `created`、`stats`、`fields` 和 `warnings`，再用同一组输入调用 `procedural_apply`。也可用 `script` 直接传 JSON 对象。`path` 和 `script` 二选一。下面是可保存在工作区的 `--batch` 文件，文件名和输出路径可改。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"project_get"},
  {"name":"parameter_list"},
  {"name":"timeline_set","arguments":{"frames":72,"fps":30}},
  {"name":"simulation_set","arguments":{"grid":192}},
  {"name":"procedural_check","arguments":{"path":"radial-ignition.json","inputs":{"arms":6}}},
  {"name":"procedural_apply","arguments":{"path":"radial-ignition.json","inputs":{"arms":6}}},
  {"name":"preview_sheet","arguments":{"frames":[3,9,17,27,40,56],"columns":3,"width":256},"out":"review.png"},
  {"name":"analyze_animation","arguments":{"width":256}},
  {"name":"project_save","arguments":{"path":"six-jets.json"}}
]
```

执行 `oreofx-mcp.exe --batch batch.json`。脚本会叠加到当前工程。试不同种子时从同一基线开始，或撤销上一轮后重试，以免重复添加图层。与编辑器共用项目时可带上 `project_get.revision` 作为 `if_revision`，防止覆盖别人的编辑。完整脚本只有一次工程提交，失败时保留原状态。`procedural_check` 可在只读会话使用。写入工具也接受 `dry_run:true`。

## 让现有效果更接近目标

`semantic_set` 的 `layer` 默认为 0。可选择其他独立烟火层，粒子和共享喷口请使用 `layer_update`。`profile` 可取 `he` 高爆、`fuel` 长燃油焰、`smoke` 浓烟、`muzzle` 短促炮口火。配置档只调节参数，原有镜头、颜色、曲线、组件开关和种子保持不变。关闭的火焰不会因为调亮而自动开启。

| `values` 中的键 | 主要影响 |
| --- | --- |
| `power` | 爆发宽度、初始发射量、热膨胀和冲击半径 |
| `fragmentation` | 放射分叉、火舌、噪声细节和破碎程度 |
| `smoke_weight` | 烟量、消散速度、厚度和耗氧 |
| `roll` | 上浮、涡旋、局部扰动和卷云 |
| `impact` | 火焰亮度、辉光、火星和冲击波 |
| `burn_duration` | 燃料、热量、冷却和燃烧速度 |
| `realism` | 阴影、散射、反射补光和半影 |

`mode:"absolute"` 默认将每项 0 到 1 映射到艺术调节区间，`values` 优先于 `profile`。`mode:"relative"` 接受 −1 到 1 的增量，按区间跨度做加减，不能和 `profile` 混用。`strength` 默认为 1，0.5 表示走到目标的一半。实际工程数值会按软件的合法范围截断。`changes` 给出每一项的前后数值，`clipped` 列出被截断的参数。

例如，希望稍微加重烟雾、减弱亮闪，先用这组参数预览改动。

```json
{"mode":"relative","values":{"smoke_weight":0.15,"impact":-0.1},"strength":0.8,"dry_run":true}
```

## 脚本语法

根对象包含 `version:1` 和非空 `ops`，可选 `seed` 与数值输入对象 `inputs`。工具参数中的 `inputs` 只可覆盖已声明项。随机种子优先取工具参数，再取脚本值，最后取当前工程种子。它控制表达式中的随机数。若希望体积求解器与新增图层也跟随随机种子，在最前面用 `set` 设置 `"seed":"=seed%1000000"`。

- 字符串以 `=` 开头时按数值表达式解析。其他字符串为字面量。数组及对象中的数值项也能使用表达式。帧数与 RGB 需要整数，必要时调用 `round`。
- `let` 绑定常量。`repeat` 必须指定 `count`、`as`、`do`，序号从 0 开始，每轮都有独立作用域。`if` 使用 `test`、`then` 和可选 `else`，0 为假。条件块只影响编译时生成哪些图层和关键帧。
- `base.fire`、`base.fluid.fuel`、`base.flame.0` 等表示脚本启动时主效果的值。`curve.smoke` 等表示采样时主效果已有轨道的百分数。先生成驱动曲线，再创建使用它的曲线，见翡翠环流样例。链接会烘焙成普通关键帧，之后修改驱动轨道需要重新生成依赖它的轨道。
- 内建常量有 `pi`、`tau`、`frames`、`fps`、`seed`。动画采样额外提供 `frame`、`seconds` 和 `t`。`t` 表示指定时间段内 0 到 1 的进度，单个采样点时为 0。
- 运算符有 `+ - * / % ^ ! < <= > >= == != && ||`。括号可改变优先级。`^` 为右结合乘幂。比较结果为 0 或 1，`if(test,yes,no)`、`&&` 和 `||` 按需计算分支。除零、零的非正次幂、负底数的分数幂、非法平方根和非有限结果都会报错。
- 常用函数有 `abs floor ceil round fract sign sqrt exp log min max pow atan2 sin cos sind cosd rad deg`。`sin` 与 `cos` 使用弧度，`sind` 与 `cosd` 使用度数。插值函数有 `mix(a,b,t)`、`clamp(x,lo,hi)`、`step(edge,x)`、`smoothstep(lo,hi,x)` 和三次贝塞尔 `bezier(t,p0,p1,p2,p3)`。
- `rand()` 生成 [0,1) 内的数，`rand(lo,hi)` 指定区间，每次调用都会前进。`noise(x)` 生成连续的一维值噪声，不改变随机序列。要让一束火焰的形态在多帧间稳定，先在循环里用 `let` 抽一次方向或长度，再用 `motion` 插值。
- `layer` 使用 `layer_add` 的 `kind/preset/strip/values`，`as` 可保存返回的图层 ID。`set` 可以更新已解锁层的 `strip` 或 `values`。`semantic` 支持上述高层控制。`stage` 设置第 2 或第 3 次爆发的 `frame/gain/scale/enabled`。两个时间点必须满足 `3 ≤ 第二段 < 第三段 ≤ frames−2`，调整早晚时注意赋值顺序。
- `curve` 用 `parameter` 和 `percent` 替换一条完整轨道，100 为中性值，支持 0 到 1000。主效果和独立烟火层用 `parameter_list` 返回的可动画参数名。粒子层使用 `count/speed/life/size/opacity/trail/glow` 等通道名。
- `motion` 在图层本地时间生成 `position/rotation/scale/opacity/gain/tint` 关键帧。既有姿态键的其他通道值会保留，区间内统一采用本次缓动。默认 `Linear`，也支持 `Smooth`、`Hold`。参数曲线还能使用 `Bezier`。`motion` 驱动整个粒子层时，既有粒子也随图层移动。要留下真实体积尾烟，应移动 `jet` 喷口。
- `from/to` 含两端，默认 0 到末帧，`step` 默认为 1，未整除时仍包含最后一帧。`motion` 的帧相对图层起点。`field` 和 `curve` 使用源时间，受片段裁剪、速度、倒放和循环控制。`field` 未指定 `to` 时只生成一个静态场。
## 自定义几何发射源

下面四份脚本可分别在新建的 0 号预设中执行。`fluid.jets_only` 停止主爆炸的自动注入，让共享喷口和程序场独立塑形。`emit` 的 `angle` 从 −Z 朝 +X 增加，`pitch` 向上为正。角度单位为度。位移相对特效原点，原点在求解器的 [0, −0.36, 0]，+Y 向上，速度按帧计。`emit` 默认角度 0、仰角 20、速度 0.052、高度 0.035、持续 6 帧。喷口的 `values` 可以指定 `radius/density/heat/fuel/swirl/turbulence`。

### 一条三次贝塞尔路径

喷口从左侧升起，再向右俯冲。将 `heat` 和 `fuel` 调为 0 可得到冷烟。`wind` 设置共享求解器的风和旋流，`center` 使用求解器绝对坐标。

```json
{
  "version":1,
  "ops":[
    {"op":"set","values":{"fluid.jets_only":true,"fx.wave":false,"shading.show_sparks":false}},
    {"op":"wind","center":[0,-0.1,0],"radius":0.76,"wind":[0.32,0.04,0],"eddy":0.13},
    {"op":"emit","as":"comet","name":"曲线焰尾","start":2,"duration":24,"speed":0.011,"values":{"radius":0.075,"turbulence":0.31}},
    {"op":"motion","layer":"=comet","position":["=bezier(t,-.58,-.26,.27,.59)","=bezier(t,.1,.66,.78,.13)","=-.16*sin(t*tau)"],"gain":"=1.2-.8*t*t"}
  ]
}
```

### 两个反向涡环

`field` 会创建一个共享喷口。`values.radius` 决定局部采样立方体的半边长。`density` 是一个标量遮罩，分别乘以 `values.density/heat/fuel` 三个注入量。`velocity` 是逐帧加入的局部加速度，允许单独使用。下面用两个具有相反角速度的圆环影响同一团烟，外侧速度按半径衰减。

```json
{
  "version":1,
  "ops":[
    {"op":"set","values":{"fluid.jets_only":true,"fx.wave":false,"shading.show_sparks":false}},
    {"op":"repeat","as":"i","count":2,"do":[
      {"op":"let","name":"dir","value":"=1-2*i"},
      {"op":"field","as":"ring","strip":{"end":15,"fade_out":4,"pose":{"position":[0,"=.13+i*.29",0]}},
       "values":{"radius":"=.52-.15*i","heat":1.2,"density":0.75},
       "density":"=1.3*(1-smoothstep(-.08,.17,torus(x,y,z,.62,.15)))",
       "velocity":["=-dir*.016*z*exp(-2*r*r)",0,"=dir*.016*x*exp(-2*r*r)"]},
      {"op":"motion","layer":"=ring","step":2,"scale":"=.5+.5*smoothstep(0,.75,t)","rotation":["=dir*9","=dir*70*t",0]}
    ]}
  ]
}
```

### 扇形扫射

下例在 17 帧内扫过 130°。`emit.angle` 设定初始速度方向，图层绕 Y 轴旋转时会一起旋转该速度。下方的负号把右手系的 Y 旋转转换为上述 `angle` 约定。只旋转喷口，场景光源保持原方向。

```json
{
  "version":1,
  "inputs":{"arc":130},
  "ops":[
    {"op":"set","values":{"fluid.jets_only":true,"fx.wave":false,"shading.show_sparks":false}},
    {"op":"emit","as":"fan","duration":17,"angle":0,"pitch":13,"speed":0.086,"values":{"radius":0.06,"heat":1.36}},
    {"op":"motion","layer":"=fan","rotation":[0,"=-arc*(t-.5)",0],
     "position":["=.12*sind(arc*(t-.5))",0.11,"=-.12*cosd(arc*(t-.5))"],"gain":"=.9+.23*cos(t*6*pi)"}
  ]
}
```

### 任意隐式形状与速度场

在 `field` 里，`x,y,z` 是沿喷口局部三轴归一化到 [−1,1] 的位置，`r` 是到局部原点的距离。可以自由使用算术、三角函数和条件组合出任意标量遮罩。

`sphere(x,y,z,radius)`、`torus(x,y,z,大半径,管半径)` 和 `box(x,y,z,半宽,半高,半深)` 返回有符号距离，内部为负。圆环绕 Y 轴。`min(a,b)` 为并集，`max(a,b)` 为交集，`max(a,-b)` 为差集，`smin(a,b,k)` 用正半径 k 平滑并集。下例先合并两个球，再切出一条槽，最后把密度转为持续减弱的喷发。

```json
{
  "version":1,
  "ops":[
    {"op":"set","values":{"fluid.jets_only":true,"fx.wave":false,"shading.show_sparks":false}},
    {"op":"field","as":"lobes","grid":13,"strip":{"end":12,"pose":{"position":[0,0.3,0]}},
     "values":{"radius":0.47,"density":1.14,"heat":1.26},
     "from":0,"to":12,"step":3,
     "density":"=1.4*(1-t)*(1-smoothstep(-.12,.16,max(smin(sphere(x-.3,y,z,.46),sphere(x+.3,y,z,.46),.18),-box(x,y,z,.14,.84,.21))))",
     "velocity":["=.015*x*exp(-3*r*r)","=.009*(1-t)*exp(-2*r*r)",0]}
  ]
}
```

### 采样方式和限制

- 每个 `field` 的 `grid` 可独立取 7 到 33，默认 7。间距为 `2 / (grid - 1)`。细管或刻槽宜用 13 或 17，短时喷发可上调到 25 或 33。提高主模拟精度不会自动提高程序发射源精度。空间采用三线性插值，时间线性插值，首尾以外保持最近值，喷口边界柔和减弱。
- 单场最多 64 个时间键，累计 `键数 × grid³` 不超过 524288。例如 33³ 可用 14 键，17³ 可用 64 键。每次脚本最多 1048576 个场样本，复杂表达式可能先达到计算限制。用 `procedural_check` 的 `stats.field_cells` 检查实际开销。需要跨粒子和流体传递数据时，可使用[命名三维场](FIELDS.md)。
- `density` 合法范围是 0 到 8。`velocity` 每个分量限于 ±0.25。速度独立于密度，即使遮罩为零仍能推动周围烟雾。希望加速度只作用于形体附近时，给每个分量乘同一个遮罩或径向衰减。`values.velocity` 是额外的恒定偏置。给已有喷口重新烘焙时，可用 `"layer":图层ID` 指向它，并按需清零原有偏置、湍流和旋流。
- `layer_get` 只返回场的 `size/frames/peak_density/peak_acceleration` 摘要与喷口参数。完整场随工程保存，重开无需脚本。可在编辑器中继续修改姿态、时间、强度和注入系数。保留脚本原件可重新生成几何。
- 操作总量按展开结果计算。每次最多 512 条指令，其中编辑至多 128 次。嵌套块限 8 层，每个 `repeat` 至多 128 次，输入最多 64 项。普通动画键总数最多 8192，程序场最多烘焙 128 个时间键。工程总计最多 24 个附加图层，其中共享喷口最多 12 个，程序场最多 4 个。也要满足工程本身的独立求解器等限制。
- 脚本文件最大 128 KiB。表达式最多 512 个 ASCII 字节、128 个词元，语法树深度最多 24，整次编译最多计算 400 万个表达式节点。普通数值绝对值不超过 1 亿。图层和参数仍受原生编辑器的具体范围约束。
- 解释器不运行系统命令或任意代码，不导入插件，也不执行文件中的其他指令。仅支持工作区相对路径的一份 JSON 脚本。不能通过脚本解锁图层、读取纹理或注入原始场数据。输入不合法、超限或会话关闭时会放弃本次编辑。只读检查会验证所有分支的指令名、顶层字段和表达式语法，实际数值及图层关系按本次输入触发的分支检查。

## 回归检验

可在仓库根目录执行 `python tests/creative_examples.py --exe target/release/oreofx-mcp.exe --out test-output --grid 192 --size 384 --render`。每次使用新的隔离工作区，会用命令行逐个编译脚本、保存并重新打开工程、生成多帧接触表、分析裁边和空帧、保留消散尾部两帧，再导出 APNG 并校验数据块与帧数。
