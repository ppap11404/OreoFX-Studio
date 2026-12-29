# 物体传送与溶解

在 `scene_object` 的 `phase` 中写一条显现曲线，可以让车辆逐渐传送、让带骨骼的角色从地面向上重建，或让电弧沿机械表面扫过。附加对象各自有一条曲线。想试第一组样片，可在空白工作区将下面的 JSON 保存为 `phase.json`，然后运行 `OreoFX-MCP.exe --batch phase.json --root .`。示例使用内置人物，无需外部文件。

```json
[
  {"name":"scene_object","arguments":{"id":"scout","mannequin":true,"clip":"rest","new_scene":true,"values":{"transform":{"size":0.58}},"phase":{"keys":{"0":1,"7":1,"24":0,"33":0,"52":1},"axis":[0,1,0],"color":[68,236,255],"noise":0.2,"frequency":11,"width":0.065,"emission":2.3},"keys":{"24":{"translation":[-0.14,0,0]},"33":{"translation":[0.14,0,0]}}}},
  {"name":"stage_update","arguments":{"shadow":true}},
  {"name":"stage_info","arguments":{"frame":15,"markers":false}},
  {"name":"scene_pass","arguments":{"frame":15,"pass":"emission","width":320},"out":"edge.png"},
  {"name":"scene_pass","arguments":{"frame":28,"pass":"mask","width":320},"out":"gap.png"},
  {"name":"preview_sheet","arguments":{"frames":[7,12,17,21,28,38,44,52],"columns":4,"width":224,"background":[30,35,45]},"out":"phase.png"},
  {"name":"project_save","arguments":{"path":"jump.json"}}
]
```

F7 起从头部向下消失，F24 到 F33 整体隐去。模型在隐形时间内移动到另一侧，F33 后从脚底向上出现。与角色骨骼绑定的粒子仍可飞出，按需单独限制发射时间。要用车辆，可把 `mannequin` 和 `clip` 改为 `"path":"Ardent.glb","role":"model"`，将 `Examples/Ten/Models` 下的 GLB 和同名遮罩一并复制进工作区。车辆默认会播放后坐动作。只想观察溶解时，可在 `values` 里加入 `"clip":null`，单独保留物体的位移键。

## 参数

| 字段 | 用法 |
| --- | --- |
| `keys` | 首次设置时必填。帧号从 0 到 20479，支持 1 到 4096 个键。0 隐藏整个物体，1 完整显示。键之间线性插值，区间外保持首末值。 |
| `axis` | 绑定姿态局部空间的非零方向向量。默认 [0,1,0]。进度增长时由低向高显现，反转向量可切换方向。 |
| `noise` | 0 到 1，默认 0.15。0 对应平整截面，增大可让边界产生锯齿和小片残影。 |
| `frequency` | 0.01 到 128，默认 9。沿物体最长边的基础噪声频率。视角和动作不会改变纹理排列。 |
| `width` | 发光边缘宽度占指定方向总跨度的比例，0 到 1，默认 0.045。小尺寸精灵可尝试 0.08。 |
| `color`、`emission` | 默认青色 [68,236,255]，亮度 2。颜色为 8 位 RGB，亮度范围 0 到 32。宽度或亮度设为 0 可关闭亮边。 |

已有对象可用 `{"id":"scout","phase":{"width":0.09}}` 修改单项。传入 `keys` 时整条曲线替换。传入 `"phase":{}` 恢复原材质，省略字段可保留现有设置。`stage_info` 只指定 `frame` 后返回 `objects.scout.phase` 和 `phase_progress`。进度描述沿轴移动的切面，屏幕上可见面积取决于物体形状和视角。调整前可先指定 `dry_run:true`。

## 检查与输出

- 切面依据实例绑定姿态下可见几何体的局部包围盒计算。同一静态模型的正放和倒放若使用对称时间键，切面会经过相同位置。三层噪声被绑定到顶点的原始位置。物体平移、旋转或骨骼变形时，噪声随表面移动。相机和日光可以独立设置。
- 用 `scene_pass` 的 `models` 查看着色和阴影，用 `emission` 观察亮边，用 `mask`、`depth`、`id` 检查残留几何体。只导出特效时若需要遮挡，设置 `stage_update {"output":"effects","holdout":true}`。保留模型亮边的交付使用 `composite` 或 `models`。角色骨骼辅助线在过渡中自动隐藏。
- 这是表面材质，保留对象、挂点、变换轨道与碰撞体。切口不会生成新的截面。若附加道具也需要消失，分别给各对象设置曲线。
- 工程 JSON 和图像输出保留效果。标准 GLB 导出保留模型和动画，未烘焙此材质。`glb_export` 的 `mode:"scene"` 结果会在 `phase_omitted` 中列出省略材质的对象。
