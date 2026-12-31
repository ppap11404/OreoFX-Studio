# 把透明序列交给 Oreo 工坊

1. 先在目标 Mod 的 Forge 查询 `fx` 支持，再确认工作台 `effect_info {"min_interface":"5.1"}` 的 `features` 含 `battlefx_bake`。所有参数路径都从 MCP 工作目录起算。直接操作现有工作台时先取 `project_get {"compact":true}` 并传回 `if_revision`。
2. 优先用编辑中的工程，或 `project:"Shots/A.json"` 读取副本。外部素材用一到八个同步图层。目录内只放带 Alpha、同一画布、连续尾号的静态 PNG，首尾号是全局帧号。用 `anchor:[x,y]` 指定原图落点，`scale` 指定一个原图像素对应多少未缩放游戏像素。不同画布逐层指定。运动配置的 `origin` 只在坐标系匹配时自动采用。
3. 先 `battlefx_plan` 检查时间区间、触发、冲击时刻、地格半径及各预算。以下是同一份可用于计划和烘焙的参数示例。仅给烘焙补 `path:"OutputA"`，该目录不能已存在。

```json
{
  "layers":[
    {"directory":"Dust","name":"Dust","anchor":[384,230],"stage":"ground","weight":0.7},
    {"directory":"Flame","name":"Flame","anchor":[384,640],"weight":2.0,"sensitivity":"flash"}
  ],
  "scale":0.55,"effect":"BurstA","binding":{"event":"signal","name":"BurstA"},
  "fps":30,"ticks_per_second":45,"impact":16,"keep":[14,18],
  "budgets":{"high":{"frames":120,"edge":768,"pixels":23068672,"impact_frames":9}}
}
```

4. `battlefx_bake` 是写任务。MCP 轮询 `render_status` 至 completed，再 `battlefx_check {"path":"OutputA","verify_sources":true}`。检查文件、透明触边、渲染降级、每层格子边长、占用像素与页数。遇到短闪丢失，补 `keep` 或 `impact_frames`。若烟雾太糊，先提高主层 `weight` 或降低该档取样帧数。每次输出用独立目录。
5. 用 `battlefx_frame {"path":"OutputA","frame":16.5,"width":512,"tier":"high"}` 看实际图集重组。核对起爆前、命中、页缝、主体峰值和衰减尾段，复看 low。回读不包括地形、单位遮罩、动态光照或镜头。不要把回读结果描述为实机。
6. 选择一档独立 Mod，在受信任的 OreoStudio 中验证 `fx.validate`、`fx.inspect` 和三个运行质量的 `fx.profile`。可用便携包 `tools/battlefx/verify_forge.py` 复查与本地打包。默认信号只播放表现。若改为动画替换，检查事件名、可见层及时间偏移，不添加第二次伤害。测试开始事件需显式给 `cell` 或 `waypoint`。三档工程独立，替换前先在目标 Mod 副本合并资源清单和事件，防止覆盖原 BattleFX。

### 在支持材质 detail 的工坊保留全部源帧

默认不启用增强。先核实目标工坊支持 `material.detail`，给计划和烘焙同时传 `"detail":{"layers":["Flame"],"mode":"all_frames","rate":3}`。工程单视图可省略 `layers`。仅 high 增强，指定层会以 3 帧为基础步长，高清流保留每张有效图片和已有的首张透明尾帧。若想保持普通版运动采样，只提高精度，改用 `mode:"adaptive"`。保留一到两层主效果，核对 `tiers.high.detail.tiles[].source_frames`、`all_png_bytes` 和预算警告。用 `battlefx_frame` 在同一帧分别传 `detail:true` 和 `detail:false` 比较高清与回退。硬上限为 96 个增强页、96 Mi 额外像素、120 MiB 全部 PNG。超限先减少增强层或降低 `edge`。工坊拒绝增强时，保存错误并回到省略 `detail` 的基本配方。

随包 `MCP/examples/battlefx.json` 和 `MCP/examples/battlefx-hd.json` 可分别从空工作区开始。参数细节、限制及验证命令见 `docs/BATTLEFX.md`。
