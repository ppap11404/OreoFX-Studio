# 工作台 10.1 的制作流程

接口 5.1 的完整服务有 168 个工具，只读服务 69 个。先查 `session_info`、`project_get {"compact":true}`、`parameter_list`、`effect_info {"min_interface":"5.0"}`。再按目标使用 `stage_info` 或 `liquid_info`。区分实时会话和独立工作区。任务单仅补充当前用户授权的素材要求。切换前用 `project_snapshot`，操作时带 `if_revision`。已有工程只做所需修改。`effect_create` 和 `new_scene:true` 会重建当前工程。

## GLB 查看与动作

1. 目标为外观检查时调 `asset_import {"path":"Unit.glb","role":"model","new_scene":true}`。已有特效或人物时省略 `new_scene`。同名 `Unit.mask.png` 自动载入。模型可以含蒙皮。查看/装配、角色和物理解算分别使用 `role:model`、`role:actor` 和 `mesh_import`。`role:auto` 会将带蒙皮的 GLB 放在角色槽，仅带动画的 GLB 会套用到当前角色。
2. `glb_inspect {"frame":0,"start":0,"count":128}` 取层级、节点编号、原尺寸、材质与动画。为避免重名，优先使用 `node:编号`。先 `glb_set {"values":{"clip":1},"match_length":true}` 再看动画，只有当前片段决定总时长才用 `match_length`。`clip:null` 回到静止姿态。核对 `asset_import` 返回的 `timeline` 和 `model.clips[].sample_rate`。连续烘焙的 GLB 按采样率恢复，不规则关键帧的 `sample_rate` 为空，默认按 30 fps 预览。带现有特效的工程用 `match_length:false` 保留时长和帧率。
3. 用 `glb_compare` 同帧对照 `modes:["lit","albedo","normals","wire"]`，另可用 material、roughness、mask、emission。`teams` 传 2 至 4 个 RGB 验阵营色。`glb_set.values.team` 指定 RGB，`ramp` 可指定 16 色，`hidden`、`solo` 指定节点 ID。若有红色警戒模型的阵营色专项要求，可结合本地的 GLB 阵营色制作流程处理原始纹理和同名蒙版。
4. `motion_library` 查询 35 个动作。`motion_apply {"clip":"Walk_forwards","in_place":true,"match_length":false}` 保留当前特效时钟。要单独创建人偶可传 `new_scene:true`。已有角色的自动重定向以目标骨架为准。`motion_apply` 的 `path` 接受外部 GLB 动作，`index` 选角色内置动画。先查可用骨名。检查手、脚、循环缝和人物是否离开中心。应用新片段会重置先前编辑。
5. `motion_edit` 传 `values.keyframes`、`values.locks`、`edits`。骨骼角度为局部 XYZ 度数，IK 目标为模型空间，脚锁用 `side:"l"` 或 `"r"` 和 `from/to` 帧段。一般从 0 算帧，外部 `MotionDesk/commands1` 指令从 1 算帧。可导入 `MotionDesk/1` JSON。以下是一次动作编辑的入参。

```json
{"values":{"keyframes":{"Head":{"0":[0,0,0],"9":[0,12,0],"28":[0,0,0]}}},"edits":[{"bone":"spine_03","frame":0,"end":9,"degrees":[0,0,9],"wave":true}]}
```

## 模型跟随动作，特效跟随模型

- 先准备特效，用 `motion_apply` 添加动作。用 `asset_import` 将道具导入模型槽。用 `glb_set` 设置 `attach_bone`、`pivot`、`rotation`、`transform` 和 `sockets`。`pivot` 为源网格中的握持点，`rotation` 和 `keys` 使用 XYZ 欧拉角度。`sockets` 的结构是 `{"tip":[节点编号,[节点局部x,y,z]]}`。模型和骨架仅各一槽，多个部件用带节点层级的同一 GLB。
- `stage_update` 的 `mount.target` 选 `model`、`bone:hand_r`、`node:0` 或 `socket:tip`。`mount.start/end` 控制点火帧段，`pivot` 是特效图左上为零的归一化挂点，`size` 为比例。`front:false` 按深度遮挡，`front:true` 强制前景。`follow_yaw:true` 使用节点 +Z 的水平转角，`heading` 补角，`local:true` 按挂点自身轴偏移。工作台原有 muzzle 模板默认沿 −Z。重新绑定时保留原 `framing` 可避免重取特效镜头。
- 按 `stage_info` 比较多个帧的 `pose.markers`，尤其是开火、抬手和回落。`scene_light` 可读本地等距柱状 HDR、PNG、JPEG 或 studio、grass、snow、water、night、desert。固定世界方向光，调整 `light.spill` 控制染色。`preview_directions` 验八向偏移与遮挡。投影合成用挂点深度。`stage_update.output` 可切换 composite、models、effects，最后恢复用户指定的成品模式。

```json
[
  {"name":"glb_set","arguments":{"values":{"attach_bone":"hand_r","transform":{"size":0.14},"rotation":[0,12,25]}}},
  {"name":"stage_update","arguments":{"mount":{"target":"model","pivot":[0.5,0.4],"size":0.24},"shadow":true}},
  {"name":"stage_info","arguments":{"frame":8}},
  {"name":"preview_directions","arguments":{"directions":8,"frame":8,"width":240,"columns":4},"out":"Check.png"}
]
```

## 液体与火烟

- `effect_create` 选 splash、underwater、jet。`liquid_engine {"detail":true,"material":"water","values":{"engine":"flip","grid":96,"iterations":22}}`。活跃节点 GPU 投影可用 flip 或 apic，网格边长 24 至 128，迭代 2 至 48 的偶数。材料有 water、foam、oil、acid、gel、lava。先用 `liquid_info` 检查破面、顶点和落水帧。
- `liquid_surface {"path":"Spray.glb","frame":13,"resolution":96}` 取一帧三维液体表面，OBJ 也可。`bubbles:true` 重建气泡。在已有动作上装配时将此文件以 model 导入。完整样例见发行包 `MCP/examples/workbench.json`。
- `fluid_bake {"start_fire":true,"options":{"passes":2,"steam":1.45,"impulse":1.25}}` 使水体接收热量和冲力并反馈蒸发与降温。正向、主层 1 倍速，最多 512 帧和 3 轮。查 `fluid_info` 看热区、蒸发和 `stale`。解算改变时重新烘焙或明确清除。`effect_create` 的 explosion 使用多尺度燃烧，查询 `fluid.chemistry`、`fluid.diffusion`、`fluid.soot` 和 `fluid.refinement`。

## 测量与交付

- `effect_phases` 分别测量亮度、覆盖和消散。用 `target_fit {"targets":{"width_cells":3.2,"apex":18,"impact":41,"fade":65},"samples":74,"iterations":5,"locks":["seed","sun"],"dry_run":true}` 试算。默认游戏尺寸为输出一半，地格 60×30。看 `final` 和实际误差，改进后再应用。`effect_repair` 可限定 issues、locks、layers 和 preserve，失败不改原图。对已认可的参考才使用 `style_learn`。用 `style_catalog`、`style_distance` 和 `style_apply` 混合最多 8 个风格。效果仍需看图判断。
- `render_budget` 先 dry_run 估算 VRAM、时间和未压缩体积。`queue_plan` 检查复用，`render_queue` 可传 `optimize:true`。`sprite_finish` 支持 game、pixel、smoke、spark、clean。对照小尺寸深浅背景、轮廓与末帧。
- `motion_export` 输出完整角色动作 GLB、BVH、Motion Desk 工程或 Biped 转换套件。生成 BIP 需要 3ds Max。`glb_export` 的 source 保留原始字节，model 烘焙当前片段、可见性、插槽，assembly 保留道具到骨骼的装配。单模型可选 `mask:true` 另存蒙版。组合体单独保留各自蒙版。烟火及后期用 APNG 单独交付。
- `effect_deliver` 输出后轮询 `render_status`，再 `effect_status` 带 `verify:true`。检查 valid、complete、verified_hashes、comparison 和多方向各视图。回读 GLB 检查父子关系与动画。使用授权的离线静音引擎前读 `game_test_info`。`effect_game_test` 支持单位移动 move、水上 wake、陆上 turret、位置叠加和带 body 节点的 unit_glb。`effect_game_tune` 支持单面实机测量与迭代，核对 met、winner 和截图。区分模拟背景和真实游戏测试。
