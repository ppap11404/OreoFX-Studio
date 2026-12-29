# 游戏尺寸优化与 SHP 审片

`sprite_optimize` 以游戏里**实际显示的图像宽度**为准。它沿用当前工程的相机、方向、时间段、世界光照与随机种子。默认保留 RGBA。需要检查红警 SHP 时显式传 `indexed:true`。诊断只在内存里进行，工程的帧数、帧率、速度、曝光、关键帧和输出尺寸都不改变。

## 先试算，再决定

下面是一份可以直接执行的 MCP 批处理。把文件保存到空工作目录，用 `OreoFX-MCP.exe --batch audit.json --root .` 执行。第一张图对比 128 像素下的 RGBA 和半尺寸 SHP，第二张图对比 90 像素下的 RGBA。两次都不写回工程。

```json
[
  {"name":"project_create","arguments":{"example":"TenTwin"}},
  {"name":"timeline_set","arguments":{"size":256}},
  {"name":"sprite_optimize","arguments":{"pixels":128,"indexed":true,"diffusion":30,"strength":0.85,"frames":[4,5,7,8,9,10],"preview":true,"dry_run":true},"out":"indexed.png"},
  {"name":"sprite_optimize","arguments":{"pixels":90,"frames":[4,5,7,8,9,10],"preview":true,"dry_run":true},"out":"rgba.png"}
]
```

审片表按时间从上到下排列。每行左侧给出零起算的帧号。灰色格子只用于观察透明边缘。白色标题标记原图，绿色标题标记调优结果。

| 列 | 含义 |
| --- | --- |
| IN | 当前工程的 RGBA |
| IN PAL | 当前工程量化、仿色后的结果 |
| OUT | 调整后的 RGBA |
| OUT PAL | 调整后再次量化、仿色的结果 |

只审 RGBA 时只有 IN 和 OUT。单格最大显示到 192 像素，检测计算始终使用 `pixels` 指定的尺寸。观察细碎火星是否完整、烟雾边缘是否过硬、单帧亮闪是否拖尾。定量指标只能帮助定位，最终取舍要看连续画面。

检查通过后，交互客户端可带当前 `project_get.revision` 作为 `if_revision`，以相同参数去掉 `dry_run` 正式应用。若只需采用已确认的参数，省略 `frames`、`preview`、`palette` 和 `audit` 就能跳过额外渲染。随后调用 `project_save`，再用 `render_animation` 或 `render_shp` 导出。等待 `render_status` 完成并运行 `export_validate`。**导出时另行指定相同的半尺寸、仿色和色盘选项。** 审片工具不会更改导出器的设置。

## 参数

| 参数 | 作用 |
| --- | --- |
| `pixels` | 必填，24 到 2048。指整张方形画布的目标边长，包含透明留白 |
| `strength` | 默认为 1，范围 0 到 1。设为 0 可以直接评估未经改动的工程 |
| `indexed` | 默认关闭。开启时按 SHP 的二值透明度设计最低显示半径和边缘补偿 |
| `audit` | 默认关闭。开启后用当前正式精度渲染两个版本并返回 `audit` |
| `frames` | 1 到 12 个不重复帧号，须落在当前导出区间内。自动排序。提供后开启审片 |
| `preview` | 设为 true 开启审片并额外返回 PNG 对照表。批处理可通过 `out` 指定文件名 |
| `diffusion` | 仅限 `indexed:true`，默认 30，整数 0 到 100 |
| `palette` | 仅限 `indexed:true`，提供后开启审片。读取工作目录内 768 字节的 6 位 PAL，0 号为透明色 |
| `dry_run` | 设为 true 只返回计划和已请求的审片结果。省略或设为 false 时，成功后把调整作为一步修改写入工程 |

显式 `audit:false` 与要求图片、指定帧或指定色盘的操作冲突时会返回错误。每个版本最多检查 16,777,216 个目标像素，2048 像素时最多 4 帧。未指定帧且开启审片时，12 帧以内检查全部导出帧。更长的片段自动选择首尾帧、发射阶段、中段和消散阶段附近的连续帧。慢速高精度工程建议先选三到五个相邻帧。

## 尺寸与色盘怎样影响结果

- `sampling:"native"` 按工程输出尺寸直接取样。索引输出对应 `render_shp` 的 `half:false`。
- `sampling:"shp_half"` 使用 SHP 导出器的 2×2 透明度加权采样，对应 `render_shp` 的 `half:true`。项目输出 256 时应传 `pixels:128`。
- 其他尺寸使用 `premultiplied_triangle`，先预乘透明度再缩放。适合估计游戏里经过缩放的观感。与具体引擎的缩放滤镜可能有差别。
- `palette_scope:"all_export_frames"` 为两版各自从完整导出区间生成一个 255 色调色板。`sampled_frames_only` 只从所选帧生成色盘，正式全片的颜色可能变化。`custom_pal` 表示两版共用指定 PAL。RGBA 输出标记为 `rgba`。
- `estimated:true` 表示抽帧或采用了非原生尺寸。长动画需要精确回查时，可先导出整片，再用生成的 `FX.pal` 配合 `strength:0` 和 `frames` 检查关注的区段。导出区间和调色保持一致，以免改变淡出时间。
- SHP 复用原生仿色算法、蘑菇云尾雾补偿和 6 位色盘。30% 是扩散量，原始透明度仍决定像素覆盖率。近透明的孤立粒子可能在仿色时完全消失。

## 判断依据

`audit.original` 和 `audit.optimized` 分别报告两版。没有可用分母时比率返回 `null`。指标都以所选帧为限。

| 指标 | 阅读方式 |
| --- | --- |
| `rgba_alpha_px`、`output_alpha_px` | 透明度总和折算为不透明像素数。SHP 输出对应非零索引数。逐帧值在 `frames` 中 |
| `coverage_ratio`、`edge_coverage_ratio` | 输出与对应 RGBA 的覆盖面积比。后者仅计算原始透明度为 8 到 247 的像素。过低时检查尾雾和细线 |
| `block4_relative_error` | 每个 4×4 小块内覆盖面积差的绝对值之和，除以 RGBA 总覆盖面积。能区分局部信息消失与位置轻微变化 |
| `used_palette_entries`、`palette_mae_8bit` | 用到的非透明色数，以及保留像素的 RGB 平均绝对通道误差，按色盘分量乘 4 解码 |
| `fine_bright_pixels`、`fine_bright_survival` | 亮而细的源像素数与同位置未消失的比例。可包含火星、闪光、高光或亮线边缘。比较两版时也要看样本数 |
| `adjacent_pairs`、`rgba_temporal_iou` | 连续帧对数和 RGBA 透明度交并比。只计算帧号相差 1 的两帧。低重合也可能来自预期的爆发、消失或移动 |
| `dither_flicker_rate` | 近似稳定的半透明区域中，前后两帧索引发生有无切换的比例。要求两帧透明度都在 8 到 247 且差不超过 8。结合 `steady_edge_pixels` 判断样本量 |
| `clipped_frames`、`lost_frames` | 目标边缘有可见像素的帧，以及原有覆盖但量化后全透明的帧。检查是否属于预期淡出 |

`audit.output_area_ratio` 比较调优后与调优前的最终覆盖面积。`audit.motion` 追踪连续帧中相同编号的可编程粒子，统计屏幕中心点位移的第 95 百分位。遮挡前的投影还可能包含被模型挡住的粒子。使用运动模糊或循环混合时，取权重最大的时间样本。没有可匹配粒子时，运动建议返回 `null`。仅有体积或液体的工程可结合透明度交并比判断变化速度。

`suggested_samples_per_frame` 是依据投影位移给出的 1 到 4 倍时间采样参考。`same_duration_frames` 和 `same_duration_fps` 给出保持播放时长的对应值，`retime_within_limits` 检查帧数和帧率上限。若决定提高采样，应同步缩放发射时序、寿命、每帧速度和重力并重新模拟。只提高帧率会加速播放。需要保留白闪和黑色残像时，优先在原速下比较。

## 实际调整

- 细粒、丝带、光束的最低半径根据目标尺寸、正式输出尺寸和实际超采样倍数换算。索引模式还会给恒定尺寸的发光小精灵补偿显示比例，并根据发射数限制上限，保留碰撞半径和轨迹。
- 火焰过密的小分支与高频烟雾细节按目标像素限制，局部体积根据投影直径限制噪声频率和层数。跳过锁定和停用的图层。
- 调整最终超采样、细节保留、低透明度补偿和轻微时域稳定。保留原有低对比度风格和负向透明度修正。发现短寿命闪光或反相光束时，`flash_guard:true` 表示不会额外提高时域稳定强度。
- 优化不修改工程时间线、动力学、相机或世界光照。若切换目标尺寸，建议从同一份 `project_snapshot` 分别尝试，避免继承此前为其他分辨率设定的显示下限。
