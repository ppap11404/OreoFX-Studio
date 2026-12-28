# 动画和输出

多层时序、按层导出、循环、OpenVDB 与队列参见[分层与自动化](studio.md)。

- timeline_set 使用从 0 开始的帧号，first 和 last 均包含。249 帧全程设为 frames 249、first 0、last 248。扩展时间轴后，检查实际烟雾的存续，按需要增加持续发射或二次喷发。
- preview_sheet 的 frames 数组最多 32 项，按升序去重。单帧、拼图和方向预览默认保留透明，传 `background:[25,31,43]` 可避免查看器忽略 Alpha 后把光晕误判为色块。width 为单格宽度，64 到 1024，8 的倍数。draft 使用 128³，改变模拟精度也会改变形态。最终扫描不传 draft，默认取工程输出尺寸。alpha 小于 4 视为空。ground_tiles 按半尺寸落地、每格宽 60 像素计算，代表画面横向跨度。
- mesh_import 读取 OBJ、GLB 和 ABC。第二次起用 append=true 保留之前的网格，最多 8 个。mesh_select 与第 0 槽交换，之后重新读取 project_get。每次编辑当前槽。Solid 阻挡，Emit 发射，Both 同时生效。任一启用的发射源 replace=true 会关闭默认喷发。
- mesh_transform 不带 frame 修改基础位姿，带 frame 写入关键帧。offset 和 rotation 都按 XYZ 三元数组填写，角度单位为度。使用 power=0 结束发射。mesh_animation 选择 clip、speed、start、looping。ABC 需要本机 Blender。GLB 读取节点变换动画。
- rotation_set 的 yaw 设置首方向角，view 选择预览方向，reverse 反转顺序。0° 向上，90° 向右。光源固定在世界空间，保持 shading.sun 不变。render_directions 传 8、16 或 32，输出按 D00、D01 排序，附方向清单。
- Oreo 使用直通 Alpha，render_animation 的 format 设 apng 或 sequence。render_layers 分别输出火焰、烟、粒子和波环，禁用的波环为空。启用 electric.enabled 时另有 electric 独立层。启用 orb.enabled 时另有 orb 独立层。分层渲染有体积光照差异，独立层叠加可能与联合渲染不同。
- 用户需要经典 SHP 时用 render_shp。默认 half=true、diffusion=30。0 为硬阈值，100 为全范围扩散。palette 可传 768 字节的 6 位 PAL 文件。省略则按整个片段生成一个色盘。透明索引固定为 0，配套交付 FX.shp 和 FX.pal。
