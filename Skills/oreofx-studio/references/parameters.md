# 参数和曲线

参数名采用扁平路径，颜色是三个 0 至 255 的整数。通过 parameter_list 读出当前工程使用的范围和中文名称。

```json
{"name":"parameter_set","arguments":{"values":{"fire":1.25,"smoke":1.4,"shading.shadow":1.25,"fx.wave":true,"ash":[82,80,77]}}}
```

- 体积运动先调 spread、lift、curl、wind、vortex。分支由 seed、variation、spikes 和 fx.fan 共同影响，修改这类参数需要重新模拟。比较方案时保留相同种子。
- 火焰可调 shading.breakup、shading.warmth 和 shading.glow。颜色由 shading.ember、flame、shading.core 控制。火转烟可提前压低 fire 曲线，保留 smoke，再用 decay 调整消散。
- 浓烟内部层次可调 shading.billows、shading.shadow、scatter、depth、light。对比偏硬时用拼图检验整个转烟阶段，避免仅压暗单帧。
- fx.enabled.0 和 fx.enabled.1 开启两段追加喷发。延时满足 3 ≤ fx.delay.0 < fx.delay.1 < 总帧数减 1。强度和规模分别用 fx.gain.0、fx.scale.0 等。
- 只有 curve 为 true 的参数支持轨道。curve_set 整轨替换，空数组清空。keyframe_set 和 keyframe_delete 适合单点修改。百分比为 0 至 1000 的整数，100 为基准。Smooth、Linear、Hold 区分平滑、线性与保持。
- yaw 和 shading.sun 在 100 时没有额外角度，每增加 1 增加 1.8°。elevation 每 1 增加 0.9°。wind 每 1 增加 0.01，offset 每 1 增加 0.005。颜色轨道按亮度乘算。

## 流体和时间

- v6.0 每个烟火效果有 97 条连续轨道。高阶解算用 fluid.advanced 启用。fluid.transport、fluid.cascade、fluid.mixing 控制平流修正、涡量和空气混合，fluid.scattering、fluid.reconstruction 控制多次散射和细节重建。燃烧参数为 fluid.fuel、fluid.heat、fluid.burn、fluid.cool、fluid.expansion、fluid.oxygen。用 fluid.eddy、fluid.swirl、fluid.radius 控制局部扰动，中心为 fluid.center.0 到 .2，风力为 fluid.wind.0 到 .2。simulation_set 传 axis 调涡轴向量。
- 调外观优先用 fluid.micro、fluid.bounce、fluid.penumbra。fluid.jets_only 关闭内置喷发，请先确保主流体有可见的自定义发射源。
- curve_set 和 keyframe_set 支持 Bezier。handles 为 [x1,y1,x2,y2]，两个 X 从 0 到 1 依次递增，Y 可在 −2 到 3 之间。主镜头用场景帧，普通内容曲线用源帧。每层的变换用 layer_pose 写入。
- 见[图层、参考与渲染](studio.md)了解各类时间映射和输出。

## 白烟冲击波

在 parameter_set 中将 fx.wave 和 fx.vapor 都设为 true。fx.vapor_lift 范围为 0 到 2，0 为贴地，0.76 为常用腾空高度。用 fx.radius、fx.width、fx.intensity 和 fx.duration 调整范围、厚度、亮度和持续帧数。白烟属于 wave 图层，独立于火焰、烟雾及电流。Examples/WhiteSurge.json 和 GroundSurge.json 是单独输出示例。用 preview_sheet 查看前沿、峰值和散开的末段。

## 环形蘑菇云

将 Examples/Crown61.json 复制到工作区后用 project_open 打开，或调用 parameter_set 将 shading.mushroom 设为 true。用 spread、lift 和 curl 调节火环大小、云冠高度和卷动，从 1 附近开始。用 fire、smoke、shading.breakup、shading.billows 及颜色曲线控制燃烧和冷却。示例可用 preview_sheet 查看第 0、9、16、22、27、38、44、60 帧。蘑菇云的轮廓和翻卷由自身的种子与时间控制。切换回普通体积模拟时设为 false。

环形蘑菇云使用 shading.mist_tail 指定额外的渐隐帧数。调用 parameter_set 将它设成 30，会在原时长基础上延长 30 帧，并返回更新后的 frames。重复设为同一值不会叠加，设为 0 可还原。无需额外调用 timeline_set 加长。若原导出区间未覆盖末帧，请手动扩展导出区间。示例见 Examples/Mist91.json。

## 电流

先查询 parameter_list 确认 electric.enabled 可用。启用后用 electric.ring、electric.radial 和 electric.shell 分别控制地面电环、落地电弧和球面游丝。electric.radius 控制落点，electric.height 和 electric.shell_radius 控制球心高度和球体半径。electric.power、electric.width、electric.glow、electric.color、electric.roughness、electric.branches、electric.speed 和 electric.count 控制强度、粗细、辉光、色彩、曲折、分叉、跳动和组数。速度曲线积分控制时间，0 可冻结。按需将 power 在首末帧打 0% 键。关闭其他可见层可获得纯电流。

```json
{"name":"parameter_set","arguments":{"values":{"electric.enabled":true,"electric.ring":1.3,"electric.radial":0.8,"electric.shell":0.65,"electric.color":[50,161,255]}}}
```

1.2 新增云内放电。先确认 parameter_list 包含 electric.cloud、electric.occlusion 和 electric.scatter。只需要云缝短闪时将 ring、radial 和 shell 调到 0，cloud 设为 1.3，通过 height 和 shell_radius 把短弧分布在烟内。occlusion 控制电弧前方的烟火遮挡，scatter 控制放电点照亮附近烟雾的程度。两者分别调节，检查时保持烟雾开启。看联合渲染，分层输出无法单独重现相互遮挡和透光。

要让同一条闪电从白色瞬间切到黑色，先选有电弧的帧，用 parameter_set 将 `electric.white_flash` 和 `electric.black_flash` 均设为 1（范围 0 到 1）。用 curve_set 为两条曲线写入 Hold 键。例如从第 29 帧开始，白闪键为 0→0%、29→100%、31→0%、32→0%，黑闪键为 0→0%、29→0%、31→100%、32→0%。帧号从 0 起算。白闪起始的 Hold 键让这三帧共用电弧路径。先读取并保留其他时段的键，预览第 28 到 32 帧检查前后过渡。

## 粒子穹顶

用 project_create 的 preset 6 新建「超时空球」，默认 85 帧、1000×1000、30 fps。保留现有工程时只改 orb.enabled。先检查 parameter_list。orb.radius 和 orb.height 调整范围与高度比，orb.spin 控制环流速度，负数为反向，orb.density 和 orb.streak 调整光丝密度和长度，orb.core 只改变内核大小，orb.breakup 调整聚束程度，orb.power 调整亮度，orb.rim、orb.tint、orb.hot 分别设置外沿、光丝和内核的 RGB。除开关外均支持曲线。默认时长下以 preview_sheet 检查第 3、10、22、35、52、65、71、77、84 帧。改变总帧数会拉伸内置运动节奏，自定义关键帧保留原帧号。导出前检查 analyze_animation 的空帧和触边结果。
