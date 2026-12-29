# 模拟缓存与渲染估算

面向编辑器、MCP 和离线批处理。帧号从 0 开始，时间区间包含两端。所有预算均为 MiB。配置只作用于当前渲染器，保存工程不会带走缓存设置。

## 建议流程

1. 先读 `project_get` 和 `parameter_list`，用 `render_estimate` 检查精度、帧段、方向数和显存预算。
2. 一次性预览直接用 `preview_frame` 或 `preview_sheet`。普通顺序播放自动复用 GPU，无需反复调用 `warm`。
3. 准备在 F48 后反复改风向、发射器或燃烧曲线时，先 `pin` 基础模拟的 F47。修改后检查 `cache_status.stats` 的增量。如果插值影响了更早的帧，工具会自动回到更早的有效检查点。
4. 对同一次模拟调颜色、光照和相机角度，或输出 8、16、32 个方向时，保持网格精度相同，让各方向共享同一时间步。
5. 完成试验后用 `unpin` 解锁，再用 `clear` 清理未锁定的数据。若切换过工程，优先按 `id` 解锁。

下面这组调用可存为 UTF-8 JSON，交给 `oreofx-mcp.exe --batch <文件名>`。预览输出到批处理工作区中尚不存在的文件。

```json
[
  {"name":"project_create","arguments":{"preset":0}},
  {"name":"project_get"},
  {"name":"parameter_list"},
  {"name":"simulation_set","arguments":{"grid":128}},
  {"name":"render_estimate","arguments":{"first":24,"last":31,"size":384,"faces":8}},
  {"name":"cache_manage","arguments":{"action":"configure","interval":8,"ram_mib":192}},
  {"name":"cache_manage","arguments":{"action":"pin","frame":23}},
  {"name":"curve_set","arguments":{"parameter":"wind","keys":[{"frame":23,"percent":100},{"frame":32,"percent":180}]}},
  {"name":"preview_sheet","arguments":{"frames":[24,27,31],"width":256,"columns":3},"out":"wind-check.png"},
  {"name":"cache_status","arguments":{"pinned":true}},
  {"name":"cache_manage","arguments":{"action":"unpin","frame":23}}
]
```

## 三个 MCP 工具

### render_estimate

可传 `first`、`last`、`size`、`faces`、`grid`，缺省采用工程设置。只读调用。修改候选精度不会影响工程。

- `output_images` 是实际输出图像数，`rgba_output_mib` 是未压缩 RGBA 总量。后者不等于成品文件大小。
- `solver_steps_cold` 为从头推进时的模拟步数，`solver_steps` 已扣除已知可用的基础层前缀。尚未创建设备时采用冷启动估计。
- `vram_mib` 给出最低需求、未限制时的峰值估计、当前计划和预算。设备按全工程最大并发层数 `peak_independent_solvers` 预留显存，所选片段内的并发层数见 `active_independent_solvers`。`fits` 缺少预算依据时为 `null`。若超限可参考 `suggested_grid`，工具不会擅自降低工程精度。
- `estimated_seconds` 覆盖求解与绘制。首次为经验估计 `heuristic`。运行后按同精度的实际耗时更新，`mixed` 使用求解与绘制的合并样本，`partial` 表示只有部分独立样本，`sampled` 表示本次所需的各类样本齐全。倒放、流场粒子、运动模糊、磁盘读取、输出编码和其他 GPU 任务都会影响实际耗时。

### cache_status

只读调用。查看 `config`、`usage`、`gpu`、`stats`、`timings_ms` 和 `checkpoints`。列表默认 32 条，`start` 从 0 开始，`count` 为 1 至 128。传 `pinned:true` 只看锁定项。

- `gpu.resident` 是当前工程可直接回放的本地帧区间。按时间倒回检查点后，区间起点可能大于 0。`gpu.can_continue` 表示末帧有完整求解状态。忙碌时可能只能读取共享层统计。
- `stats.solved` 只统计真正推进的步骤。`playback_hits` 是直接复用的绘制次数。`gpu_restores`、`ram_restores` 和 `disk_restores` 分别记录三种完整恢复。`last_restore` 是最近一次恢复的本地帧。这些都是当前渲染池的累计值，可比较操作前后差值。
- `usage.vram_estimate_mib` 是按已分配纹理和固定缓冲估算的显存，`vram_planned_mib` 还包含可能创建的完整检查点。驱动开销和短时读回缓冲会造成差异。`ram_bytes` 与 `disk_bytes` 统计归档数据。校验错误或预算不足可查 `stats.last_error`。

### cache_manage

写权限调用，独占当前渲染器。不会修改工程或增加撤销步骤。切换精度会释放原 GPU 上的回放贴图，内存和磁盘中的完整状态仍可复用。

| action | 参数与行为 |
|---|---|
| `configure` | 只修改传入的配置项。调整显存预算会在下一次绘制时重建设备。减小归档预算会回收未锁定的检查点。 |
| `warm` | 将基础流体层计算到 `frame`，保存完整状态，返回 `id`。 |
| `pin` | 将基础流体层计算到 `frame`，锁定完整状态。磁盘可用且预算充足时优先在磁盘持久锁定，其他情况使用内存。 |
| `unpin` | 按检查点 `id` 或当前工程的 `frame` 解锁。两者选一。 |
| `clear` | 清空当前 GPU 回放和未锁定的内存、已启用磁盘检查点。显式传 `include_pinned:true` 才会清除锁定项。 |

`warm` 和 `pin` 默认等待求解完成。长任务可传 `background:true`，MCP 会立即返回任务号。可从同一服务器的另一连接用 `render_status` 查看进度、`render_cancel` 取消。未指定帧号时取播放头。对于变速、倒放或裁剪的分层工程，传入基础流体层自身的本地帧号。解析球壳、解析蘑菇云等不需要流体预计算。子流体层通过正常播放自动创建检查点。

| configure 字段 | 默认值 | 作用 |
|---|---:|---|
| `interval` | 16 | 每推进指定步数保存一次，范围 1 至 20480。默认保存 F15、F31 等。 |
| `vram_mib` | 0 | 0 自动，手动总预算 364 至 262144。Windows 尝试查询匹配适配器的 DXGI 预算，给系统和其他资源留出余量。 |
| `ram_mib` | 512 | 内存归档上限 0 至 32768。默认只归档显式预热或锁定的帧。0 关闭内存归档。 |
| `auto_ram` | false | 开启后自动把间隔检查点读回内存。跨网格切换频繁时可开启。 |
| `disk_mib` | 0 | 0 关闭磁盘归档，最大 262144。启用后间隔检查点也会自动写入磁盘。 |

## 精度与空间

回放贴图只负责调色和绘制。续算检查点完整保留半精度速度、烟火与燃料、运动历史与反应强度。恢复时重建当前帧的回放贴图，再推进下一步。不会用压缩的回放贴图近似代替速度场。

| 网格 | 一个完整状态 | 磁盘至少预留 |
|---|---:|---:|
| 128³ | 48 MiB | 49 MiB |
| 192³ | 162 MiB | 163 MiB |
| 256³ | 384 MiB | 385 MiB |
| 320³ | 750 MiB | 751 MiB |
| 384³ | 1296 MiB | 1297 MiB |

磁盘归档适合长时间线、跨进程恢复和反复试算。高精度状态读写可能比短片段重算更慢。建议先用短帧段测量，按实际命中率调整间隔。

## 复用与清理边界

- 每一步都把实际生效的模拟参数、发射源、驱动曲线、网格几何与姿态纳入连续指纹。改变发射强度会影响后续状态，单纯切换相机、颜色、光照和渲染尺寸可直接重新绘制。
- 检查点按网格精度、适配器、驱动和求解着色器区分。用 128³ 预演后输出 256³ 会重新求解。切回 128³ 时可以命中同一渲染池的归档。
- 磁盘仅写入当前工作区的 `.oreofx-cache-v6`。再次启动后重新 `configure` 非零 `disk_mib` 才会加载该目录。关闭磁盘缓存仅分离目录，已有数据和磁盘锁仍保留。如需释放磁盘空间，请在分离前先清理。
- 同一缓存目录一次只允许一个写入方。程序拒绝链接和无归属标记目录。清理只处理文件名、尺寸及归属头全部匹配的检查点，不递归删除目录或其他工作区文件。
- 读取时校验完整性，校验失败自动尝试更早的检查点或从头求解。取消中断不会把部分上传的速度场作为有效状态。

## 预算和批量复用

`render_budget` 将可用的网格和画布组合放在同一份估算中。`vram_mib` 给出显存上限，`output_mib` 对应未压缩图像，`seconds` 为预计解算和绘制时间。`preference` 选 `balanced`、`simulation` 或 `sprite`。先传 `dry_run:true` 检查 `feasible` 和 `chosen`。无可行组合时原工程保持不变。需要固定画布时把 `min_size`、`max_size` 设为相同值。默认仅考虑现有尺寸和精度以下的方案，只有明确给出更高的上界才会提升。

```json
{"vram_mib":8192,"seconds":18,"output_mib":192,"min_grid":128,"max_grid":256,"min_size":384,"max_size":768,"preference":"simulation","dry_run":true}
```

保持时长、朝向数、种子、灯光与角色姿态。已烘焙火水交换的工程会固定解算网格。时间为估计，受着色器初次编译、设备占用、编码器和缓存命中率影响。先用一组代表帧校准再决定批量生产规模。

`queue_plan` 提前查看任务分组与可复用前缀。`render_queue` 的 `optimize:true` 将共享求解过程的任务排到一起，复用模拟和重打光缓存，结果按各自路径交付。续算检查点将空间体素按 8³ 分块，略去全空块，并保留有数据块的原始值。压缩量依活动体积而变。磁盘目录为 `.oreofx-cache-v6`。检查点、工程 JSON 和最终图像用途不同，交付时无需复制此目录。

## 运行时显存压力

GPU 上传临时数据时也需要空闲显存。上传失败后，工作台会先释放可重建的 GPU 检查点、等待队列排空，在不改变当前网格的前提下重试一次。观察 `cache_status` 的 `stats.last_error`、`evictions` 和 `gpu.checkpoint_capacity`。如果仍然不足，当前操作会报告失败。可以先暂停同时进行的高精度任务，释放空间后按原设置重试。VDB 按深度分块搬运，避免再临时申请一整份体积网格。

512³ 的每份 GPU 检查点约为 3072 MiB。在自动显存预算下，只有在本求解器的固定资源、回放帧和检查点容量合计不超出剩余预算一半时，才会追加这种可选检查点。这给另一个独立 MCP、编辑器或桌面留出余量。基础求解器仍以完整分辨率运行。手动设定 `vram_mib` 时仍受实际设备预算上限制约。可通过 `cache_status.gpu.checkpoint_capacity` 核实当前容量，容量为零时仍可通过重算回退，或按需给 RAM 和磁盘检查点分配空间。

如果回读映射临时失败，只重试同一份已完成的拷贝。遇到设备失效或反复回读失败时，这一帧会报错，后续任务会重建求解器。不能依赖失败任务的未完成文件。
