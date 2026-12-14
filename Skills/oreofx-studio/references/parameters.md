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
