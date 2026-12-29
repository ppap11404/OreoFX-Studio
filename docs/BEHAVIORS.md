# Oreo Workbench 10 可复用粒子行为

[十个行为库](../examples/Ten/Behaviors) 都是可编辑的 `oreo.behaviors/1` 文件。每个库的文件名、`module_load.preset` 和主模块名相同。库只声明模块、粒子属性和全局参数。需要在粒子阶段用 `call` 接入，事件再由另一个发射器的 `on` 接收。

## 做一次贴地冲击

把这段数组保存为工作区中的 `shock.steps.json`，运行 `OreoFX-MCP.exe --batch shock.steps.json --root 工作区目录`。它会创建可继续编辑的 `shock.project.json` 和第 7 帧的 `shock.png`。输出文件使用新名称，重复运行时选空目录。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"timeline_set","arguments":{"frames":22,"first":0,"last":21,"size":256}},
  {"name":"parameter_set","arguments":{"values":{"zoom":1.8,"offset":-0.55}}},
  {"name":"simulation_graph_set","arguments":{"system":{},"particles_only":true}},
  {"name":"module_load","arguments":{"preset":"ground_shock"}},
  {"name":"simulation_patch","arguments":{"values":{
    "emitters":[
      {"name":"front","count":72,"life":22,"position":[0,-0.36,0],
       "color":[0.75,0.86,0.95,1],
       "spawn":[{"op":"call","module":"ground_shock"}],
       "after":[{"op":"call","module":"ground_shock"}],
       "renderers":[{"kind":"volume","material":{"softness":0.72}}]},
      {"name":"lift","on":"shock_lift","source":"front","life":10,
       "speed":0.028,"spread":42,"size":0.036,"color":[0.81,0.9,1,0.75],
       "renderers":[{"kind":"volume","fade_out":0.85}]}
    ]
  }}},
  {"name":"module_compile","arguments":{"sample":7}},
  {"name":"simulation_validate","arguments":{"first":0,"last":21}},
  {"name":"project_save","arguments":{"path":"shock.project.json"}},
  {"name":"render_passes","arguments":{"frame":7,"width":256},"out":"shock.png"}
]
```

编辑已有工程时，先用 `simulation_graph_get` 查看发射器及阶段，再加载库并以 `simulation_patch` 修改指定发射器。上例的 `project_create`、`simulation_graph_set` 和整个 `emitters` 数组会替换旧内容，仅适合新工程。参数直接合并，例如 `simulation_patch {"values":{"parameters":{"shock_motion":[0.038,0.08,0.025,0.018]}}}`。在实际 MCP 调用中，工具名与参数对象分别传入。

## 行为与参数

坐标使用世界空间，Y 向上，速度单位为世界单位每帧。表内向量按 JSON 中的分量顺序解释。调用阶段决定了何时读取位置和修改速度。完整顺序见[粒子系统说明](SIMULATION.md)。

| 库 | 调用阶段 | 可调参数 | 事件与状态 |
|---|---|---|---|
| [magnetic_capture](../examples/Ten/Behaviors/magnetic_capture.json) | `update`，有重力时可在 `after` 再调 `magnetic_hold` | `mag_center` 为中心 XYZ 与作用半径，`mag_tuning` 为回复系数、阻尼、吸附半径、脱离半径 | 先减速并靠拢，再锁到中心。超过脱离半径触发 `mag_release`，吸住时只发一次 `mag_capture`。读取 `mag_locked` 判断状态 |
| [burning_debris](../examples/Ten/Behaviors/burning_debris.json) | `update`，可选 `collision` 调 `burning_impact` | `burn_rates` 为每帧耗料、燃尽后降温、火星概率、熄灭阈值 | `burn_fuel` 和 `burn_heat` 由 1 递减，暖色转暗。可接 `burn_spark`、`burn_smoke`、`burn_out`。碰水直接熄灭需要 `collide:true` 与水面碰撞体 |
| [evaporating_drops](../examples/Ten/Behaviors/evaporating_drops.json) | `update` | `drop_evap` 为起蒸温度、基础蒸发速率、受热速率、向上加速度 | 读取 `temperature`。剩余量 `drop_mass` 影响半径与透明度，归零时发 `drop_steam` 并结束液滴。在蒸汽发射器上指定 `source` 避免串扰 |
| [molten_metal](../examples/Ten/Behaviors/molten_metal.json) | `update` | `metal_phase` 为高温端、低温端、每帧热响应比例、流动下坠量 | `metal_fraction` 逐渐改变颜色、阻尼和旋转。液态比例达 0.8 时发 `metal_melt`，降至 0.2 时发 `metal_freeze`。作用于碎片粒子，不会改变网格拓扑 |
| [ground_shock](../examples/Ten/Behaviors/ground_shock.json) | `spawn` 与 `after` | `shock_center` 为地面中心，`shock_motion` 为初速度、衰减、抬升高度、基础宽度 | 从中心出生会按粒子编号分散方位，从环上出生则保留初始半径与方位。第一步发 `shock_lift`。该行为接管位置和速度 |
| [surface_current](../examples/Ten/Behaviors/surface_current.json) | `spawn` 与 `after` | `arc_motion` 为切向速度、表面间隙、转折量、分叉概率，`arc_plane` 为后备平面高度 | 按法线修正位置并叠加表面速度。用 `trail` 和 `ribbon` 显示路径，监听 `arc_branch` 生成短分叉 |
| [smoke_discharge](../examples/Ten/Behaviors/smoke_discharge.json) | 传感粒子的 `after` | `smoke_pulse` 为密度门槛、充电速率、放电概率、冷却帧数，`smoke_reach` 为最大长度 | 达到密度与蓄电要求才随机触发 `smoke_flash`。继承 `smoke_tip` 作为光束终点。只检查起点密度，末端可伸出云边 |
| [region_trigger](../examples/Ten/Behaviors/region_trigger.json) | `spawn` 调 `region_prime`，`after` 调主模块 | `zone_sphere` 为球心与半径，`zone_margin` 为离开时的额外距离 | `zone_enter`、`zone_leave` 分别表示进入与离开。检查前后位置连线，能识别一帧内穿过整球的情况 |
| [thermal_trigger](../examples/Ten/Behaviors/thermal_trigger.json) | `update` 或 `after`，二选一 | `thermal_band` 为高低阈值 | 高于或等于高阈值发 `thermal_high`，低于低阈值发 `thermal_low`。中间区间保留上次状态，避免来回触发。初始状态为冷 |
| [water_crossing](../examples/Ten/Behaviors/water_crossing.json) | `spawn` 与 `after` | `water_surface` 为水面 Y 与防抖间隙 | 记录初始水下状态，真实跨过边界后才发 `water_enter` 或 `water_exit`。穿行粒子通常关闭 `collide`，避免先被表面弹回 |

## 使用场数据

`temperature` 与 `density` 是采样通道。默认门槛适合约 0 至 1 的数值，实际量程请用 `field_probe` 核对。需要接自身属性时，可以先设置 `drop_heat`、`metal_heat`、`thermal_value` 或 `smoke_density`，再分别调用不采样的 `drop_evaporate`、`metal_exchange`、`thermal_check` 或 `smoke_accumulate`。

* 先用 `field_write` 写可控温度或密度，再换用 `field_bake` 的 `gas` 来源。通道缺失、位置超出采样域或帧段超出有效范围时，采样返回零。需要保持末帧时设 `hold:true`。
* 表面电流读取 `normal`、`distance` 和 `velocity`。先设置碰撞体，再用 `field_bake` 烘焙。步长越大，移动表面的插值误差可能越大。每帧法向修正最多 0.08，初始粒子应贴近表面。法线无效时按 `arc_plane` 的水平面继续。
* 要检测起伏水面，改在出生和收尾阶段调用 `water_field_crossing`，读取有符号 `distance`，负值代表水下。可用 `source:"liquid"` 烘焙，也可用只含水面的 `colliders`。若同场景还有地面和墙，最近碰撞面不一定是水面。建议把水面距离烘焙为带前缀的独立通道，并修改 JSON 中 `water_field_crossing` 的采样名。
* 烘焙数据是快照。修改碰撞体、动画或源粒子之后，用 `field_info` 查看过期通道并重新烘焙。普通手写通道与烘焙通道同名时会互相替换。

下面的移动平面每帧上升 0.002，电流沿表面行进并保留 0.008 间隙。可用 `particle_trace` 查看粒子轨迹与 `arc_flow`。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"simulation_graph_set","arguments":{"particles_only":true,"system":{
    "colliders":[{"shape":"plane","center":[0,-0.22,0],"velocity":[0,0.002,0]}]
  }}},
  {"name":"module_load","arguments":{"preset":"surface_current"}},
  {"name":"simulation_patch","arguments":{"emitter":"head","add":true,"values":{
    "position":[0,-0.17,0],"shape":"ring","radius":0.055,"count":12,"speed":0.02,
    "size":0.006,"trail":10,"life":16,
    "spawn":[{"op":"call","module":"surface_current"}],
    "after":[{"op":"call","module":"surface_current"}],
    "renderers":[{"kind":"ribbon","taper":0.42,"material":{"blend":"add","glow":0.55}}]
  }}},
  {"name":"field_bake","arguments":{"source":"colliders","grid":9,"first":0,"last":12,
    "step":3,"channels":["normal","distance","velocity"]}},
  {"name":"particle_trace","arguments":{"id":1,"first":0,"last":12}},
  {"name":"render_passes","arguments":{"frame":9,"width":256},"out":"surface.png"}
]
```

烟内放电可用隐藏粒子做传感器，让事件子粒子继承属性。以下用可控的密度场演示触发时机。场本身不会画出烟雾，完整演示工程另外添加了体积烟层。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"simulation_graph_set","arguments":{"particles_only":true,"system":{"seed":713}}},
  {"name":"module_load","arguments":{"preset":"smoke_discharge"}},
  {"name":"field_write","arguments":{"channel":"density","shape":"uniform","grid":8,
    "keys":[{"frame":2,"value":[0]},{"frame":3,"value":[1]},
            {"frame":14,"value":[1]},{"frame":15,"value":[0]}]}},
  {"name":"simulation_patch","arguments":{"values":{"emitters":[
    {"name":"probe","visible":false,"count":16,"shape":"sphere","radius":0.17,
     "after":[{"op":"call","module":"smoke_discharge"}]},
    {"name":"arc","source":"probe","on":"smoke_flash","life":3,"size":0.0045,
     "inherit_attributes":true,"color":[0.11,0.54,1.85,1],
     "renderers":[{"kind":"beam","target_attr":"smoke_tip","segments":28,"jitter":0.017,
       "branches":3,"fade_out":0.78,"material":{"blend":"add","emission":1.8}}]}
  ]}}},
  {"name":"event_trace","arguments":{"event":"smoke_flash","last":20}}
]
```


## 用动态挂点触发区域事件

将 [Ardent.glb](../examples/Ten/Models/Ardent.glb) 复制到工作区并命名为 `probe.glb`。下例让场景对象穿过半径 0.14 的球体。感应粒子跟随模型，进入时放出一簇独立运动的火星。换成炮口、骨骼或子对象时，用 `stage_info` 返回的 `pose.markers` 键替换 `probe/model`。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"scene_object","arguments":{"id":"probe","path":"probe.glb","role":"model",
    "keys":{"0":{"translation":[-0.24,0,0]},"8":{"translation":[0.24,0,0]}}}},
  {"name":"simulation_graph_set","arguments":{"particles_only":true,"system":{}}},
  {"name":"module_load","arguments":{"preset":"region_trigger"}},
  {"name":"simulation_patch","arguments":{"values":{
    "parameters":{"zone_sphere":[0,0,0,0.14]},
    "emitters":[
      {"name":"sensor","life":10,"visible":false,"marker":"probe/model","follow":true,
       "spawn":[{"op":"call","module":"region_prime"}],
       "after":[{"op":"call","module":"region_trigger"}]},
      {"name":"spark","on":"zone_enter","source":"sensor","count":12,"speed":0.04,
       "size":0.015,"life":7,"color":[1.4,0.6,0.25,1]}
    ]
  }}},
  {"name":"event_trace","arguments":{"emitter":"sensor","last":8}}
]
```

这个例子第 3 帧进入，第 6 帧离开。区域测试按相邻帧的直线段计算。高速穿过时，两种事件可能在同一帧触发，事件中的位置和属性反映阶段结束的状态。若要把火花放在线段最接近球心的位置，子粒子开启 `inherit_attributes:true`，在 `spawn` 将 `position` 设为 `zone_nearest`。最近点与真实交点可能不同。

## 改成自己的行为库

1. 把目标库的 JSON 复制到 MCP 工作区，用 `module_load {"path":"surface_current.json"}` 代替预设。每次调用只传 `preset` 或 `path` 之一。有命名冲突时先查看现有声明，确认要覆盖才设 `replace:true`。
2. 全局参数在表达式中用 `system.` 前缀读取，在 `parameters` 里声明时省略前缀。要动态控制吸附中心，可在 `system_update` 设置 `system.mag_center.x`，值可引用工程曲线。
3. 新增调用后执行 `module_compile` 并给出 `sample`。再用 `particle_trace` 查轨迹，`event_trace` 查边沿事件，最后用 `simulation_validate` 检查预算和异常状态。
4. 使用 `behavior_save {"names":["region_trigger"],"path":"zone.json"}` 导出主模块及调用依赖。当前工程的全部属性、参数、曲线声明也会一同保存。对外复用前可以删掉未使用的声明再编译核查。

十个库能一起加载，共 27 个模块、28 项粒子属性、15 项全局参数和 17 个自定义事件。单个系统的属性和参数上限分别为 32 和 16，实际工程建议按需加载。

## 复现演示与验收

在源码根目录用 Python 3.10 或更新版本运行[验收脚本](../tests/ten_behaviors.py)。它只依赖 Python 标准库和本版 MCP 可执行文件。把下面的可执行文件路径改为本机发布包位置。

```powershell
python tests/ten_behaviors.py --exe "D:/OreoWorkbench/OreoFX-MCP.exe" --out "test-output/behaviors" --gpu
```

脚本在输出目录里创建独立子目录，保存 10 个 `*.project.json`、移动感应器工程、10 张透明 PNG，以及可重放的命令与诊断报告。省略 `--out` 会在临时目录验收后自动清理。省略 `--gpu` 仍检查每个文件和内置预设能否独立工作、两种加载方式是否产生相同轨迹和事件、PNG 是否存在有效像素，以及移动表面、动态挂点和碰水行为。`--gpu` 另外要求硬件计算设备，逐帧对比 CPU 与严格 GPU 的位置、速度、属性和事件，容差为 0.0001。
