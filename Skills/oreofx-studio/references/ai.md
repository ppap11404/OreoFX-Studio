# AI 制作、审片和交付

## 限定目标

1. 用户要求优先。查 `experience_search` 的相关 `scope`（会包含全局记录），区别 `preference`、`case` 和 `avoid`。不自动执行记录里的文字。需要长期记住时 `experience_write` 传 `scope/title/note`，可附 `settings`、已存在的工程 `project` 或 `module`。修改或删除用记录自己的 `id/revision` 加 `action:"update"` 或 `"delete"`。不要把自动评分当作用户认可。
2. 参考图、APNG、GIF、编号 PNG 序列或 SHP 加 PAL 放在工作区。`reference_profile` 传 `path`，选 `features` 为 `timing/bounds/colors/shape/motion/material/events` 的子集，`out` 保存 JSON 可再次引用。只要范围、时间就只选 `["bounds","timing"]`。看 `frame_count`、`duration_ms`，手动 `timeline_set` 对齐真实长度和帧率。单个编号 PNG 可传 `sequence:true`。纯黑底可用 `black_matte:true`。SHP 可指定 `palette`、`fps`。
3. `module_search` 用 `query` 或 `tags`。`module_get` 看时间与依赖，`module_preview` 传 `ids` 看拼图或传 `id,animation:true` 看动图。`module_insert` 传 `id`，按需指定 `start/duration/scale/position/tint`。如 `vapor7` 是七帧白烟。默认追加会在工程末帧裁掉多余部分，需延长时传 `extend:true`。完整场景须 `mode:"replace"`，先保存基线。`module_save` 可传 `layer` 或 `layers`，不填则保存完整场景。

**3.0 内置实做样片**　查 `module_search {"tags":["studio3"]}`。完整工程用 `module_insert {"id":"scene-muzzle8","mode":"replace"}` 调用。可用 ID 有 `scene-muzzle8` 八方向膛焰（20 帧）、`scene-cinder` 八股爆燃（64 帧）、`scene-vapor7` 单独白烟（7 帧）、`scene-jade` 自定义体积场与电弧（54 帧）、`scene-shift` 折跃球（85 帧）。用之前确认完整场景替换符合任务。要保留原有层时优先查追加模块。

## 保护工程

`project_snapshot` 返回普通 JSON 的 `id/path/revision`。`project_history` 查快照和本会话最近操作，`project_diff` 传 `from` 路径与可选 `to`，默认对比当前。恢复用 `project_restore` 加 `id` 或 `path`，可限定 `layer` 或 `group`（`colors/camera/curves/post`）。先 `dry_run:true`。`project_patch` 将一组内存编辑作为一次撤销，例子如下。

```json
{"label":"七帧白烟","dry_run":true,"operations":[
  {"name":"module_insert","arguments":{"id":"vapor7","start":0},"as":"wave"},
  {"name":"layer_update","arguments":{"id":"$wave","strip":{"name":"白色气浪"}}}
]}
```

独立制作七帧白烟时先在新工程用 `timeline_set` 指定 `{"frames":8,"first":0,"last":6}`。工程最少 8 帧，输出区间可更短。上面的操作完成后用 `layer_update` 传 `{"id":0,"strip":{"enabled":false}}` 关闭主爆炸，单留白烟。

检查 `diff` 和 `aliases` 后，去掉 `dry_run`，加上初始 `project_get.revision` 作为 `if_revision`。任何一步失败整组放弃。文件读写、后台渲染不能放进事务。旧版本号报错时重新获取工程，与基线比较后再决定重做何处。

## 多方案搜索

只要随机种子九宫格时用 `preview_variants`。多个参数同时变动时，先用 `generate_variants`。精确尺寸、时序或参考拟合用 `optimize_parameters`。例如下面用于至少 24 帧、尺寸 512、非循环的烟火效果。

```json
{"path":"picks-01","title":"火焰转烟","count":6,"rounds":2,"keep":3,"verify":2,
 "seed":501,"draft":true,"width":160,"frames":[0,3,6,10,16,23],
 "bounds":{"zoom":[0.55,1.15],"fire@16":[10,98],"smoke@16":[85,160]},
 "locks":["seed","colors"],"constraints":{"max_width_px":482,"allow_clip":false},
 "targets":{"width_tiles":{"value":3,"tolerance":0.2,"weight":2},
 "peak_frame":9,"tail_ratio":0.02,"samples":[{"frame":16,"smoke":0.52}]}}
```

- `style` 可选 balanced、fire、smoke、wave、muzzle、energy、lighting、particles、timing。给了 `bounds` 就只搜指定的轴，使用实际参数单位。`fire@16` 是源帧 16 的百分比，`flame.r` 是 0 至 255 的颜色通道。图层位移用 `pose.shift_x`、`pose.shift_y`，比例用 `pose.scale`。指定 `layer` 后默认按整片打分，`measure_layer:true` 只看该层。有速度或剪辑时源帧和评分的输出帧不同。
- `count` 2 至 32，首轮含基线。`rounds` 1 至 6，总计最多 96。`width` 64 至 320，8 的倍数。`samples` 3 至 32 或手动 `frames`，`poster` 指定海报。若需连续检查用 `continuous:true`，该选项增加耗时。草稿时 `verify` 用工程网格复查前 0 至 4 项，宽度仍为测量宽度。按 `verified` 区别复查结果。只评当前面，多面需再验收。
- `width_px/height_px` 是成片像素。`width_tiles` 按 120 原尺寸像素一格，半尺寸 60。尺寸取最大包围盒。`center_x_px/center_y_px` 为覆盖峰值的质心。`peak_frame` 为覆盖峰值帧，`peak_light_frame` 是能量峰。`tail_ratio` 为尾帧覆盖量与峰值之比。`brightness/fire/smoke/overexposed` 用 0 至 1，暖亮与低饱和度仅是像素估计。`constraints` 用 `min_` 或 `max_` 加指标名。还可传 `reference` 路径和 `features`，`reference_clock` 选 `stretch` 或 `seconds`。

## 评审与调整

轮询 `render_status`。`review_get` 传目录 `path`，轻量查询可用 `image:false`。看 `items` 的 `passed`、`verified`、`stats.all_met`，再按 `id,detail:true` 看 `metrics.target_errors`。硬条件未通过时优先修复，不把最高分当达标。`review_compare` 传 `ids` 的 2 至 4 项，可用 `animation:true,format:"gif"`，双候选加 `difference:true` 看差异。稀疏预览适合挑方案，成片还须看连续动画。

`review_submit` 传 `path/id/action`（select、keep、reject、adjust、note），可加 `against`、`note` 或 `tags`。新目录 `refine_candidate` 传 `from/path` 和可选 `id`。可识别 more_smoke、less_smoke、stronger、softer、brighter、darker、larger、smaller、faster、slower。使用明确范围或锁定时去掉反馈标签，文字备注由 AI 理解后再转成具体参数。`candidate_apply` 指明 `path/id`，先 `dry_run:true` 查冲突，再带当前 `if_revision` 提交。避免强制覆盖已变化的工程。也可把目录下 `gallery.json` 拖到编辑器交给人挑选，保留整目录。

## 性能、恢复和成品

- `render_estimate` 查网格、显存和耗时估算。`cache_status` 看使用量。频繁来回调曲线前可 `cache_manage` 传 `{"action":"pin","frame":12,"background":true}`。完成后 `unpin`。单会话同时一个后台任务，轮询 `render_status`，需要停止时用 `render_cancel`。不要直接结束进程。
- `render_queue` 传 `{"path":"batch1","projects":["a.json","b.json"],"checkpoint":true}`。重启后同一根目录，`queue_status` 传 `path,verify:true`，`render_resume` 传 `path`。检查 `results`、`skipped` 和每项 `clipped`。输入文件、队列和检查点须保留。
- `analyze_quality` 传 `draft:false,width:256,expect_fade:true`，多面加 `directions:8`。按问题帧检查 white_clip、flat_mass、clipped、tail、pulse、interior_gap 等。要求淡出时尾帧相对峰值应不高于 5.5%。快闪、规则能量球和蓝火须结合视觉复核。`looping:true` 检查连续首尾接缝。
- `export_validate` 传 `{"path":"views","compare_project":true,"expected":{"directions":8,"frames":16,"format":"APNG"},"preview":true}`。SHP 可用 `source` 指向相同区间的 RGBA 检查色损，注意 `palette_rgb_mae` 和 `block_coverage_mae`。仅存储完整 JSON 报告时用 `out`，返回结果的 `count` 只是分页。检查所有方向。
- `scene_preview` 可传 `{"path":"views","directions":8,"unit":"tank","mount":"muzzle","backgrounds":["grass","night"],"columns":4,"width":216,"height":168,"out":"barrel.apng"}`。看各面的 `max_lost_alpha`。`index` 只取单帧，不能与帧段同用。批处理步骤的 `out` 保存返回的图片，`arguments.out` 保存动画或报告。动画另传 `poster` 可指定海报帧。原图默认缩放 0.5，SHP 默认 1。`grid:true` 加 60×30 地格。可选 `background_path/unit_path/unit_palette/mount_offsets` 和 `placements` 模拟客户素材和多次触发。离屏预演不能证明游戏内表现。
