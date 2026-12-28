# 从意图到可编辑的烟火

先看 `creative_info` 里的当前参数区间、语法、限制和示例。已有烟火调风格用 `semantic_set`，修改图层、注入、曲线和自定义几何用声明式脚本。保持原有颜色、镜头和曲线时先查 `changes`。

## 艺术调节

`semantic_set` 的 `layer` 缺省为主效果 0。`profile` 可选 he 高爆、fuel 油焰、smoke 浓烟、muzzle 炮口。`values` 可给 power 爆发规模、fragmentation 细碎、smoke_weight 烟量、roll 翻滚、impact 冲击、burn_duration 燃烧时间、realism 光影。`mode:"absolute"` 取 0 至 1，默认启用，`values` 覆盖档位。`mode:"relative"` 在现有基础上增减 −1 至 1，不配 `profile`。`strength` 控制幅度。例子如下。

```json
{"mode":"relative","values":{"burn_duration":-0.16,"roll":0.12,"smoke_weight":0.08},"strength":0.8,"dry_run":true}
```

看 `clipped` 是否遇到参数上下限。主通道已关闭时调节亮度不会重开，先确认开关。粒子和喷口的值由 `layer_update` 控制。

## 可复现脚本

`procedural_check` 和 `procedural_apply` 使用相同参数。传 `script` 或工作目录中的 `path`，只选一个。先检查 `warnings/stats/created/fields`，再用同一 `seed` 和 `inputs` 执行。执行会把结果叠在已有工程上，重复尝试先撤销或恢复基线。这里给一个主效果 0 上的放射示例。

```json
{"seed":375,"inputs":{"arms":5},"script":{
  "version":1,"inputs":{"arms":4},"ops":[
    {"op":"set","values":{"seed":"=seed%1000000","fluid.jets_only":true,"fx.wave":false}},
    {"op":"repeat","as":"i","count":"=arms","do":[
      {"op":"emit","angle":"=360*i/arms+rand(-7,7)","pitch":"=rand(16,43)","duration":5,"speed":0.055}
    ]},
    {"op":"curve","parameter":"fire","from":1,"to":20,"step":3,"percent":"=120*(1-t*t)"}
  ]
}}
```

- `=` 引导数值表达式。`t` 为指定区间进度，区间含首尾，`step` 未整除仍含末帧。只允许覆盖 `inputs` 声明的键，脚本随机种子与流体种子分开。`emit` 从 −Z 到 +X 为正角，`pitch` 上仰为正，单位为度。+Y 向上。`motion` 的帧相对图层入点，`curve` 和 `field` 采用源帧。
- 自定义喷口用 `field`。局部坐标 x、y、z 从 −1 到 1，r 是到原点的距离。`sphere/torus/box` 返回有符号距离，内部为负。每场 7³ 采样，最多 64 个时间键，空间三线性插值，时间线性插值。细线应留过渡区或改为移动喷口。下例是一条衰减环流指令，放进 `ops`。

```json
{"op":"field","as":"vortex","strip":{"end":12,"pose":{"position":[0,0.3,0]}},"values":{"radius":0.44,"density":1.12,"heat":1.1},"from":0,"to":12,"step":3,"density":"=(1-t)*(1-smoothstep(-.12,.16,torus(x,y,z,.63,.21)))","velocity":["=-.016*z","=.008*(1-t)","=.016*x"]}
```

单次最多展开 512 条指令、128 次编辑和 8192 个普通时序键。整个工程最多 24 个附加层、12 个共享喷口、2 个程序场。保留脚本和参数以便重新生成。工程内嵌烘焙场，`layer_get` 返回摘要。脚本在本机编译，不运行任意代码。便携包附 `Examples/scripts` 下的 radial-ignition、jade-vortex 和 cobalt-sweep 三个可用样例。
