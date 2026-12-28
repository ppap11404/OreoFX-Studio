# Oreo 游戏实机验收

`effect_game_test` 会用已授权的 Windows 单机 `Oreo.exe` 运行自制 APNG，采集游戏最终画面和引擎提供的 GPU 图层。`game_test_info` 可以检查环境、读取报告和原图。没有兼容引擎时工具会说明原因，不会把编辑器预演当成实机结果。

## 先检查环境

在 MCP 中调用 `game_test_info`，参数为 `{}`。`available=true` 表示已找到配置、本地档案和可执行程序，当前未检测到占用。`preflight_only=true` 表示这次检查没有启动游戏。实际支持情况由一次完整试跑确认。只读连接可以查看报告，不能启动测试。

首次部署需要安装者准备一份专用的离线单机 Oreo，具备 Studio 对局协议 v1、视觉抓取、动画插件和 APNG 图集支持。数据目录需要可用的 `ra2.mix`、`ra2md.mix` 及相应本地游戏数据。Studio 发行包不含游戏程序和商业游戏资源。程序、数据、工作区应为三个独立的本地目录，彼此不能嵌套。不要指向日常游玩的安装、联机实例、网络盘或链接目录。

安装者可以在启动的 Studio 或 MCP 程序旁单独放置 `OreoFX-Game.local.json`，并核实本机授权的二进制文件摘要。该文件必须在工作区外，不能随项目或发行包传播。下面的路径和摘要是占位示例。

```json
{
  "exe": "X:/Offline/Solo/Oreo.exe",
  "ra2_dir": "X:/GameData",
  "sha256": "在这里填写核对过的 64 位十六进制 SHA-256"
}
```

也可仅向当前启动进程注入成对的 `OREOFX_OREO_EXE` 与 `OREOFX_RA2_DIR`，可选 `OREOFX_OREO_SHA256`。这两个路径变量优先于本机配置，缺少其中一个会拒绝启动。可以用 `Get-FileHash -LiteralPath <已确认的程序> -Algorithm SHA256` 获取摘要。更新引擎后请重新审核文件和摘要。工作区中的同名配置、MCP 工具参数和方向清单都不能指定要启动的程序、脚本、地图、INI、数据目录或命令行。

## 提交和复核

下例假定工作区内已有 `Splash/Splash.png`，共 74 帧。向 `effect_game_test` 提交以下参数。

```json
{
  "path": "Splash/Splash.png",
  "out": "Splash/WaterTest01",
  "terrain": "water",
  "mount": "cell",
  "divisor": 4,
  "frames": [0, 6, 14, 22, 33, 52, 73],
  "performance": true
}
```

MCP 返回后台任务号。使用 `render_status` 轮询同一任务，必要时用 `render_cancel` 取消。CLI 的 `--call` 和 `--batch` 会等待本次任务结束。`state=completed` 表示取证结束，**是否通过看 `valid` 和 `issues`**。`failed` 或 `cancelled` 表示证据不完整，可能留下诊断日志。重试须选新输出目录。

完成后可以用下列参数调用 `game_test_info`。

| 目标 | 参数 |
| --- | --- |
| 查看整份报告 | `{"path":"Splash/WaterTest01"}` |
| 查看最明显的实机样帧 | `{"path":"Splash/WaterTest01","preview":true}` |
| 指定源帧 | `{"path":"Splash/WaterTest01","view":0,"frame":14,"preview":true}` |
| 查看触发前 | `{"path":"Splash/WaterTest01","phase":"before","preview":true}` |
| 查看消散后 | `{"path":"Splash/WaterTest01","phase":"after","preview":true}` |

报告内的路径相对于报告目录。`preview=true` 返回游戏输出的整张 PNG，回读前会核对截图 SHA-256。`phase=before/after` 与 `frame` 不能同时指定。

## 参数与限制

| 参数 | 行为 |
| --- | --- |
| `path` | 工作区相对路径。接受 RGBA8 动画 PNG、APNG、方向导出目录或 `directions.json`。单张静态图片或整段全透明动画会被拒绝。每段最多 128 MiB、每边 2048、360 帧，总解码像素不超过两亿。 |
| `out` | 新目录，父目录需存在。已有文件和目录不会覆盖。 |
| `frames` | 最多 10 个不同的零基源帧编号。默认首帧、透明度总量最大帧和尾帧。始终另取触发前、结束后。 |
| `views` | 从 8、16 或 32 方向 APNG 清单中选最多 8 个方向，如 `[0,3,7]`。默认仅第 0 方向。方向编号和帧号分别对应导出文件索引、文件内帧号。各方向独立运行。 |
| `terrain` | `water` 为温带水面，默认。`grass` 为温带地面，`night` 用温带地面降低环境光，`snow` 用雪地。 |
| `mount` | `cell` 在中心格 [48,48] 触发。`unit` 在中心舰船或坦克上调用挂接接口，同时检查归属图中的目标与遮盖区域。 |
| `divisor` | 1 到 8 的整数，须整除宽高。只改变游戏的 `PictureSize`，不改动源 APNG。默认对长边至少 1536 或 768 的整除素材分别尝试 8 或 4，其余尝试 2，再回退至 1。768 方图配 4 得到 192 游戏像素，当前 2 倍镜头下为 384 屏幕像素。 |
| `repeats`、`interval` | 仅格点测试支持 1 到 3 次触发。额外实例位于相邻的 [49,47] 和 [47,49]。间隔为模拟步数，默认 0。第一个和最后一个触发相差须小于总帧数。自动补采一张各实例均较明显的画面。 |
| `performance` | 默认开启。另开一局循环触发，关闭视觉抓取后测量游戏呈现间隔和模拟时间。设为 `false` 可只取图。 |


## 怎样读报告

- `report.json` 记录引擎、地图、源文件摘要，方向、参数、逐帧证据、结论与原因。`D00/run-00` 等目录保存每局请求、引擎回执和隐藏绝对路径后的日志。`D00/performance` 保存独立性能局的记录。
- 每局固定种子。第 12 步采集触发前画面，脚本在这一步结束时触发，源帧 0 对应第 13 步，每个模拟步推进一张。源片末帧之后再采一张消散后的画面。每局最多 4 张视觉抓取，多组测试会重新启动同一程序，并核对基准步状态哈希与镜头。各组都用各自的触发前截图计算变化。
- `frame-0015.png` 是游戏给出的最终画面。`-visual.json` 是原始引擎清单。保存并检查了 `-objects.png`、`-bodies.png`、`-ground.png`、`-world.png`、`-water.png` 的文件摘要。引擎清单中可能还列出其他调试通道，工具只归档验收用到的图层。
- `pixels` 是 GPU 归属图中实际属于特效的像素。`changed_vs_before` 只统计其中最终画面相对触发前任一 RGB 通道至少变化 3 级的像素。`luma` 用 0 到 255 的 Rec.709 权重计算。`signed_delta` 是最终画面相对触发前的带符号亮度变化，`absolute_delta` 是亮度变化绝对值的均值。`world_minus_ground` 比较同一时刻的世界合成层与地面层。水面和场上物体也可能变化。
- `projected_px` 来自已知格位和实机镜头。单个实例的 `offset_px_estimate` 根据源片非零透明度范围和实际可见边框估算挂点偏差。它会受到裁切、采样及遮挡影响。`footprint.iou` 是源片透明度大于零的轮廓投影与 GPU 归属图的交并比。接近 1 说明轮廓相符，不能据此证明颜色完全相同。
- `over_target` 统计特效盖住目标身体的像素。`simultaneous` 是同一帧可见的不同特效实例数。连发时，`footprint.predicted_overlap` 统计多个源轮廓重叠的预计区域，`changed_in_predicted_overlap` 为该区域内确由特效占据且画面变化的像素。GPU 最上层归属不能还原每一层的混合贡献。单机固定目标测试不能证明移动跟随、其他武器挂点或联网同步。
- `strongest` 按 `changed_vs_before` 最大的采样帧选择。`peak_pixels` 按实际覆盖面积最大值计算，两者可能来自不同帧。`duration_ms` 为原 APNG 延时之和，测试播放遵循游戏模拟步。独立性能局中的 `present_fps` 为 1000 除以引擎实测平均呈现间隔（毫秒）。它会受硬件、驱动及其他负载影响，与原 APNG 帧率、模拟步频是三个不同的量。

自动判断会检查触发成功、地形、触发前后、目标、可见实例、颜色变化与视口裁切。对于峰值透明度至少 8 且透明度总量达到全片最高值 1% 的采样帧，缺少特效像素会被标记。预计覆盖至少 128 个像素时，轮廓交并比低于 0.40 也会被标记。单实例且透明度总量达到全片最高值 10% 时，估算的挂点偏差超过 12 屏幕像素需要复核。整组必须至少有一个采样帧能确认特效改变了画面。极细碎、全透明或中空素材可能需要调整采样帧，或人工复核预期遮挡。没有固定帧率及审美合格线。

## 水面三套批处理

源码附有 [Test-OreoFXWater.ps1](../tools/oreo-game-test/Test-OreoFXWater.ps1)。将 `Splash/Splash.png`、`Underwater/Underwater.png` 和 `Stream/Stream.png` 放在同一工作区，分别为 74、85、89 帧。以下命令从仓库根目录运行，参数换为已批准的本机路径。

```powershell
& .\tools\oreo-game-test\Test-OreoFXWater.ps1 -Workspace 'X:\Tests\Water' -Mcp 'X:\Studio\OreoFX-MCP.exe'
```

脚本依次采样第 0、6、14、22、33、52 和最后一帧。各条输出写入本素材目录下新的 `Game-随机编号` 子目录。帧数变动可用 `-LastFrames @(73,84,88)` 指定三个新的零基尾帧，或用 `-Clips @('Splash') -LastFrames @(73)` 只验一条。`-SkipPerformance` 可跳过额外的性能局。脚本在工作区创建独立的临时批处理计划，结束时删除该计划。报告和截图会保留。

## 隔离和故障处理

引擎固定从已配置的 `Oreo.exe` 路径启动。为满足 Oreo 的 Studio 对局保护，每次工作目录都在该测试实例的 `StudioOutput/Play-OreoFX-*` 下。仅写入自建地图、静音 INI、渲染用本地模组、固定脚本及本次提交的 APNG。音效、语音、音乐音量在启动前均为零。不会改动原始 `spawn.ini`、用户游戏配置、系统音量或防火墙。

本机检测到同一程序已运行时拒绝启动。Studio 还用操作系统命名锁协调多个本地进程。每次启动独立限时 150 秒。取消、断开连接或超时只结束本次创建的子进程，退出后清理本次工作目录。若程序不支持该协议、回执缺失、实机图层哈希不符或脚本异常，请检查对应 `run-XX/engine.log` 和回执。没有可复核数据的任务不会标记为通过。

## 动态单位和实机返修

`motion` 可设为 `static`、`move`、`wake`、`turret`。移动、尾流和炮塔测试使用受控单位。`wake` 使用水面，`turret` 使用陆地。报告保留每个采样帧的位置、旋转或位移证据。`mount:"cell"` 可通过 `repeats` 和 `interval` 在相同位置错开最多三次触发，查看叠加后的可读性。`performance:true` 另做性能采集。`terrain` 可选 water、grass、snow、night。图集很大时先减小抽样数量和测试尺寸。

自有单位可传 `unit_glb` 和 `model_size`，模型要包含 `body` 节点。可选同名阵营色蒙版。工具会用第二种模型尺寸验证实际几何变化，检查报告中的 `model_proof`。单位跟踪在游戏中使用单位挂点。炮管末端、手指或单独节点的对齐需再检查工作台的 `stage_info` 和八面预览。以下示范要求工作区里已有模型和动画。

```json
{
  "path":"Spray.png","out":"MoveCheck",
  "unit_glb":"Unit.glb","model_size":512,"motion":"move",
  "terrain":"grass","frames":[12,47],"performance":false
}
```

`effect_game_tune` 对当前单面工程做 1 至 4 轮真实启动、采样和修订。`min_delta` 设置期望画面变化，`width_cells` 可限制目标宽度。保留表现最好的可复核工程和 APNG，原工程不变。`valid` 表示证据满足验证条件，`met` 表示是否达到目标，`winner` 指向胜出的尝试。检查 `report`、起始和最终截图后再采用。游戏内亮度差和宽度无法判断构图、美感、闪烁是否合适。

```json
{"out":"SnowCheck","terrain":"snow","frames":[9,21],"size":256,"min_delta":22,"attempts":4}
```
