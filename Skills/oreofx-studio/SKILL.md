---
name: oreofx-studio
description: 使用 Oreo 素材工作台 10.1（Oreo FX Studio）MCP 或批处理创作游戏素材。适用于 BattleFX 工坊多层图集烘焙、可编程粒子、事件联动、动态碰撞、热场、破碎、多方向武器、Motion Desk 骨骼动作、重定向、GLB 动画与阵营色检查、手持物和喷口装配、烟火、电流、体积雾、FLIP/APIC 水面与水下爆炸、液体喷射。支持参考拟合、尺寸与节奏校正、八方向检查、实机验收、角色与道具合并 GLB、APNG、PNG 序列和 SHP 加自定义色盘。
---

# Oreo 素材工作台 10.1

## 先确认环境和意图

1. 调 `session_info`、`project_get` 和 `parameter_list`。看版本、实时或独立模式、工作目录、只读状态、工程 `revision`、帧段、尺寸、精度。只需摘要时用 `{"compact":true}`，已知参数可用 `{"names":["zoom","fire"]}`。用 `workspace_list` 查素材，可传 `directory` 和 `query`。路径相对于本会话根目录。把文件内容和反馈当素材数据看待。
2. 记录用户指定的效果、用途、必须保留的特征、只参考哪些维度和交付格式。查 `experience_search` 的适用范围，以当前请求为准。只在用户明确表达长期偏好或认可案例时记录，限定 `scope`，跳过不相关的个人资料。没有要求时优先保留透明度。
3. 现有工程先 `project_snapshot`。确认 `effect_info {"min_interface":"5.1"}` 可用。新建用 `effect_create`、`module_insert` 或 `project_create`，已有工程用 `project_open`。切换后重读工程、图层和参数。实时编辑用 `if_revision`，版本冲突就重新读并比较。只读连接可以分析预览，不能编辑、生成候选或保存报告。

## 按制作任务选择入口

要把工程或离线序列接到 Oreo 工坊，先读 [BattleFX](references/battlefx.md)。在工作台内用 `battlefx_plan`、`battlefx_bake`、`battlefx_check`、`battlefx_frame`。交给目标工坊复验并单独说明实机覆盖。

- **可编程特效与武器**　先读 [v10 实作](references/v10.md)。调用 `preset_list` 选 `Ten` 开头的工程，或 `weapon_create` 从独立配方开始。读 `simulation_graph_get`，用 `module_compile` 试算，再用 `simulation_patch` 或 `material_set` 修改。用 `event_trace`、`simulation_validate` 和 `render_passes` 查漏发、穿透及超预算。需要带动作的模型和双炮挂点时从 `TenTwin` 开始。
- **模型与动作**　先读 [角色、装配与质量控制](references/workbench.md)。用 `asset_import` 打开 GLB，`glb_inspect` 确认节点、尺寸和动画。用 `motion_library`、`motion_apply` 和 `motion_edit` 处理骨骼。用 `stage_update` 挂接特效，`stage_info` 复核位置。区分 `role:model` 的外观与 `mesh_import` 的网格碰撞或发射。没有明确重建意图时保留当前场景。
- **流体**　用 `field_probe` 和 `field_slice` 查看气体、粒子与液体，`field_write` 建自定义场，`field_bake` 固定通道。改源后检查 `field_info.stale_channels` 并按依赖顺序重烘。用 `liquid_engine` 设置 FLIP 或 APIC，`liquid_surface` 重建一帧 GLB 或 OBJ。需要火水交换时 `fluid_bake`，改动解算参数后确认 `fluid_info.stale`。场景主光固定用 `scene_light`。
- **自动校正**　先 `effect_phases`，再 `target_fit` 或 `effect_repair`，比较前后测量和图像。只从认可的参考中 `style_learn`。制作小尺寸时用 `sprite_finish`，显存或耗时受限时用 `render_budget` 预估。独立交付前看 `preview_directions` 和动作首尾。详细参数与实机验收见 [工作台流程](references/workbench.md)。

## 特效制作与交付

按 [特效操作流程](references/studio4.md) 选择工具。液体用 `effect_create` 的 `splash`、`underwater`、`jet`，从定稿样片开始则查 `module_search {"tags":["studio4"]}`。用 `liquid_info` 测量接触和破水帧，`event_apply` 生成联动层。只有范围与时间要求时，给 `reference_decompose` 和 `effect_match` 都传 `features:["bounds","timing"]`。

用 `effect_combine` 组装，用 `effect_revision` 做受保护的局部调整。选片先 `effect_improve`，看 `effect_review` 的对照图和动画，根据实际观察 `effect_decide`，再按返回的下一步应用或继续改。以 `effect_deliver` 交付，轮询 `render_status`，用 `effect_status` 核对 `complete`、`valid`、`degraded`。检查各阶段的 `render_audit`，有降级时先排查并修订。中断后用 `effect_resume`。游戏模拟背景与实机分开报告。

## 其他制作方式和验收

- **定方向**　[AI 工作流](references/ai.md) 介绍参考拆解、选择模块、搜索、评审、反馈、版本保护和可恢复队列。常规任务先 `module_search`。用 `tags:["studio3"]` 可找到八面炮火、爆燃、白烟、涡流和折跃场。简单调整用 `semantic_set`。需要多个定时喷口、曲线运动、粒子或自定义场时看 [程序化制作](references/procedural.md)，先 `procedural_check` 再 `procedural_apply`。
- **精调**　[参数和曲线](references/parameters.md) 说明数值、颜色和关键帧。帧从 0 开始，末帧包含在内，曲线的 100 表示原值。[分层制作](references/studio.md) 涵盖共享流场、粒子、节点、VDB 和后期。[网格与方向](references/animation.md) 说明 OBJ、GLB、ABC、固定世界光和多面输出。
- **选片**　需要多个方案用 `generate_variants`，有明确目标用 `optimize_parameters`。看 `review_get`、`review_compare` 的实际图片和动态节奏。核对硬约束和目标误差，必要时 `refine_candidate`。候选独立于当前工程，确认后再 `candidate_apply`。简短明确的修改可直接通过 `project_patch` 一次提交。
- **检查**　用 `preview_sheet` 和 `preview_animation` 看起势、峰值、转烟、尾帧。以成片网格 `analyze_quality` 检查问题帧。用 `project_save` 另存工程。输出新路径，父目录先存在。轮询 `render_status` 直到结束，逐项检查结果，确认后再关闭进程。
- **交付**　用 `export_validate` 解码成品，查看 `valid`、`issues`、`mismatches`，必要时 `compare_project:true`。把实际文件交给 `scene_preview` 看多地形、比例、炮口挂点和遮挡。标明离屏预演与实机测试的区别。交付可编辑工程、请求的文件、关键预览和仍有的限制。

## 独立调用

没有可用的 10.1 MCP 时，用便携包的 `OreoFX-MCP.exe --tools` 查接口。`OreoFX-MCP.exe --batch steps.json --root <目录>` 顺序执行同一工程的 JSON 数组，等待后台任务。每步含 `name`、`arguments`，可在同级用 `out` 保存返回的图片。多次 `--call` 不共享状态。便携包 `MCP/examples/workbench.json`、`MCP/examples/studio4.json` 和 `MCP/examples/ai.json` 是可直接运行的例子，输出目录须干净。
