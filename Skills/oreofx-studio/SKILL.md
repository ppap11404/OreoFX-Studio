---
name: oreofx-studio
description: 使用 Oreo FX Studio 的 MCP 或 CLI 编辑体积烟火、电流、电弧、曲线和网格动画，检查红警比例及固定光照多方向效果，导出 APNG、PNG 序列或 SHP 与 PAL。适用于 Oreo FX 工程和程序化特效制作。
---

# Oreo FX Studio

先用 `session_info` 确认当前是实时还是独立工程及读写权限。使用 `project_get` 读现状，用 `workspace_list` 查看工作目录内可用素材。在编辑器中按用户意图保留已有修改。只读时可以查看预览与分析。

- 新建用 `preset_list` 和 `project_create`，已有 JSON 用 `project_open`。实时连接的修改通过编辑器撤销栈生效，后台进程退出会丢失未保存状态。
- 用 `parameter_list` 核对当前值、范围与预设默认值。将相关参数集中到一次 `parameter_set`。调色与曲线细节见 [参数](references/parameters.md)。
- 使用 `preview_sheet` 观察起始、峰值、转烟与消散。确认峰值和空帧后按需调整，重新渲染核对。透明参考图用 `compare_reference`。仅需匹配尺寸时，用 `auto_fit` 调整缩放，选择轮廓清楚的可见帧。图像左侧是参考或修改前，右侧是结果。
- 涉及网格、动画、方向或红警素材时见 [动画与导出](references/animation.md)。最终检查使用目标精度，查看 `analyze_animation` 的触边与末帧。多方向另查 `preview_directions`。
- 用 `project_save` 保存新副本。导出目标使用新的相对路径，父目录必须存在。后台渲染返回 job 后轮询 `render_status`，直到 completed、failed 或 cancelled。检查结果和 clipped 字段，交付用户需要的文件和检查结论。

没有 MCP 时可使用便携包内的 `OreoFX-MCP.exe --tools` 获取接口，并将多步操作写入同一 `--batch` JSON 数组。每步包含 name 和 arguments，预览步骤用 out 指定 PNG 文件名。独立的多次 `--call` 不会共享状态。
