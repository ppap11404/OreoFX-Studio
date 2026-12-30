# 分层制作与自动化

## 先选工程

调用 session_info、project_get、workspace_list、parameter_list。确认工作目录、只读权限、当前工程与导出区间。v10.1 的完整服务提供 168 个工具，只读服务提供 69 个。若服务只列出旧版工具，检查实际可执行文件路径和版本，重连新版进程后再编辑。也可用便携包内的 OreoFX-MCP.exe --batch 执行同一组操作。

已有工程先另存。新建查 preset_list，project_create 的 preset 和 example 二选一。example 可选 EmberDrift（多源爆燃）、CrownStorm（雷暴蘑菇云）、ChronoGate（超时空穹顶）、Vortex（离子漩涡）。新建或打开后再取 project_get、layer_list 和 parameter_list。编辑子效果用 parameter_list 传 layer，粒子、发射源与 VDB 用 layer_get 查 id。

## 分层

- id 0 提供主相机、网格和主流场。保持选中的 id，不按数组下标猜。调用 layer_add 后读取返回的 id。layer_duplicate 返回新 id。layer_reorder 的 index 以额外图层底部为 0。编辑前查看 locked、solo、enabled。
- kind 可用 volume、smoke、fire、vapor、wave、electric、orb、jet、particles、swirl、flow、trail。volume 传 preset 0 到 6。jet 与主效果混合，在普通烟火模式下启用。最多另加 24 条轨道，其中独立流体最多 3 条，jet 最多 12 条，VDB 最多 4 条。
- layer_update 的 strip 仅传有意修改的字段。start、end 指定含首尾时间段，end 为 null 会延伸到工程末帧。trim 为源偏移，speed 为倍率，rate 为从入点开始的百分比曲线，另有 reverse、repeat、fade_in、fade_out。blend 可用 Normal、Add、Screen、Multiply、Erase。
- layer_pose 不传 frame 修改默认变换，传 frame 使用全局输出帧打键。工具自动计算局部帧并返回 local。position 为 XYZ 位移，Y 向上。rotation 用度数，scale 是整体比例，opacity 为 0 到 1，tint 为三通道整数，gain 调亮度。共享喷口跟随主流体时钟。
- effect 参数曲线用源帧。keyframe_set 可给 handles 填 [0.2,0,0.7,1]。curve_transform 传 parameter、selection、target、factor、delta、copy。target 是所选第一键的新帧，delta 是增减的百分点。需要保持所有时间关系时，timeline_set 一起传 frames 和 stretch=true。
- 粒子层的 values 可改 shape、count、life、flow、occlusion、trail 等。用 layer_get 查看当前数据后再改。particle_texture 传 id 和工作区内 PNG、GIF、APNG 或连续 PNG 目录，贴图内嵌后可另存工程。flow 层可随主流体移动，独立导出时会保留速度场。
- 编辑曝光和镜头用 post_set。graph_set 可传模板 Stack、Energy、Flash、Dissolve 或 Stencil，enabled=false 旁路。调整自定义连线时先从 project_get 取得原图，保留未涉及的节点与 ID。模板会重建节点。

## 对照和选种子

1. reference_analyze 接受 path。编号 PNG 的单个文件可加 sequence=true，SHP 可传 palette，纯底可传 matte。宽、高、重心和覆盖率可用 reference_export 输出成 JSON 或 CSV。
2. reference_compare 选 mode 为 pair、overlay 或 difference，sync 为 stretch、time 或 index。只对齐尺寸就只改 scale，按需开启 center。只要求范围和帧数时不要改 colors 或 intensity。
3. reference_match 的 scope 用 frame 或 clip，可传 keys、strength、signal 和 target。先取参考的峰值及消散帧做叠加，再决定改动。拟合结果可在曲线里继续改。按帧匹配测量值无法保证完全一致的形状或烟流。
4. preview_variants 传 frame、width 和 round，第一格是原来的效果。固定 round 和工程，再传 draft=false 复核成片精度。variant_apply 传返回的具体 seed。锁定图层的种子保持原值。

## 烘焙和交付

- simulation_set 的 grid 是输出档，draft_grid 为 0 时跟随输出。有效网格为 128、192、256、320、384。预览助手的 draft=true 通常使用 128³，preview_variants 的草稿档取工程设置。使用最终精度检查触边。
- timeline_set 可用 backwards 倒放，loop_blend 设首尾衔接帧数，apng_loop=true 让输出文件无限播放。这两个循环选项互相独立。周期粒子可直接设 apng_loop，无需额外重叠。
- render_animation 传 layer 可导出单条轨道。render_tracks 传 ids 数组，render_layers 传 layer 拆分某个效果的火、烟等通道。擦除层单独导出时取得其遮罩。render_queue 传 projects 和新目录 path。vdb_import 读体积，render_vdb 按 layer、first、last 导出选中源的本地体素。VDB 转换需要本机 Blender 具备 OpenVDB 与 NumPy。
- 渲染会返回 job。轮询 render_status，只有 completed 表示成功。队列还需逐项检查 results。失败或取消时查看 error 和现有文件。不要在任务完成前关闭独立服务。路径使用专用工作目录内的新名称，保存副本后检查 PNG 尺寸、透明通道、顺序和可见首尾。
