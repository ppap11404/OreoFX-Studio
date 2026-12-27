# OpenVDB 体积交换

VDB 文件保存随空间变化的烟雾和燃烧数据。适合在 Oreo FX Studio 与 Blender 等支持 OpenVDB 的程序之间传递已烘焙的体积场。导出画面中的辉光、背景、粒子、闪电和相机设置仍保存在 Studio 工程或最终的 RGBA 图像中。

## 本地环境

文件转换调用 Blender 附带的 Python、OpenVDB 和 NumPy。已经在 Windows x64 的 Blender 5.3、OpenVDB 13 上验证。不需要额外启动 Blender 界面。导入成功后，体积序列会逐帧压缩并嵌入 JSON 工程，之后打开、编辑、渲染都不需要原 VDB 文件或 Blender。

- 打开 **制作 → OpenVDB 环境**，点「检测读写」。Studio 会在独立临时目录写入一份微型体积并核对六个通道的回读数据。
- 未找到可用环境时，点「选择 Blender…」并指定带有 OpenVDB 和 NumPy 的 blender.exe。选择保存在本机用户目录中的 `OreoFX-Studio/blender.json`，同时供 ABC 网格转换使用。「恢复自动」只清除此项选择。
- 可在 Studio 旁放置 `blender/blender.exe` 与它的完整安装目录，也能使用系统 Program Files 下的 Blender Foundation 安装。
- 自定义目录请把环境变量 `OREOFX_BLENDER` 设置为 blender.exe 的完整路径，重启 Studio 后生效。
- 如果已有其他兼容环境，可以设置 `OREOFX_VDB_PYTHON` 指向 Python 可执行文件。它必须能在隔离模式下导入 NumPy 和 openvdb 或 pyopenvdb。此项优先于 `OREOFX_BLENDER`。

## 导入与定位

用 **制作 → 导入 VDB 序列** 选择一帧或多帧。多帧文件按编号排序，默认插入到第 0 帧。需要对齐已有特效时，先勾选「从播放头插入」。导入使用工程设置中的正式网格精度。

导出时选中主流体、独立流体或已有的 VDB 图层，打开右上角 **导出 → VDB 体积**，设好帧段，再点「烘焙选中层 VDB」。文件按时间轴帧号命名，例如 `volume_00007.vdb`。共享发射源随主流体一起烘焙。输出保留本地空间体积，相机旋转、合成和画面后期留在工程中。

编辑器会在所选父目录下自动取一个新目录名。通过 MCP 烘焙时，请指定尚未存在的输出目录。全部帧写入成功后，正式目录才会出现。取消或失败时，Studio 只清理本次写出的临时帧，可以用原路径重试。若该路径已被其他程序占用，请换一个名称。

单帧或连续帧都可以导入。导入序列时请一次选择完整帧段。Studio 计算所有帧的世界空间联合包围盒，等比缩放到体积域的 88%，保留帧间的移动和尺度变化。原生 Studio 导出的文件带域信息，按原来的范围和位置读回。改变预览网格精度时使用三线性插值。

默认按 Blender 的 Z 轴朝上读取。源软件若使用 Y 轴朝上，请选择 Y 向上。导出以 Z 向上写入，Studio 内部的坐标 `(X,Y,Z)` 对应文件中的 `(X,−Z,Y)`。默认场景覆盖每轴 −1 至 1，采样点位于体素中心。

支持线性网格变换，包括平移、缩放、旋转和剪切。多个通道可以使用不同的线性变换。文件的压缩与解压交给已安装的 OpenVDB 库处理。

| 体积通道 | 类型 | 用途 |
|---|---|---|
| `density` | FloatGrid | 烟雾密度，导入也识别 smoke、soot、fog |
| `temperature` | FloatGrid | 相对温度，导入也识别 temp、heat |
| `flame` | FloatGrid | 近期燃烧强度，导入也识别 flames、fire、emission |
| `fuel` | FloatGrid | 剩余燃料 |
| `oreofx_marker` | FloatGrid | Studio 内部物质标记 |
| `oreofx_path` | Vec3SGrid | 近期运动轨迹，全部为零时为空网格 |

导入外部标量场时优先使用上述通道名。找不到主通道时，允许使用唯一的标量雾体积。只有火焰或温度的文件会自动补足可见介质。外部温度通道的峰值超过 100 时，按开尔文估计并用 `(T−300)/1000` 换算。不同软件对温度和雾密度的定义有差异，需要根据画面调整。

## 精度与限制

- 导出使用 Studio 烘焙的两组 RGBA8 渲染缓存，密度、温度、燃料和标记已还原为线性浮点值。相同网格下重新读入 Studio 原生文件，可恢复这两组缓存的原始字节。导入外部高精度数据时会量化到渲染缓存的范围。
- 不保存压力或求解器的完整速度场。`oreofx_path` 记录短期运动轨迹，用来保持烟火细节。导入后可以播放和重渲染体积序列，无法从 VDB 接续原求解器的模拟。
- 每个剪辑的压缩数据经 Base64 编码后上限为 128 MiB。长序列优先选择 128³，超限时缩短帧段或降低精度。使用 MCP 时还受工作区的文件和工程大小限制。
- 单个输入文件上限为 1 GiB，每个通道的有效包围盒体素预算为 512³，单边最长 8192，最多 128 个通道。非线性视锥网格、距离场、点云和仅有速度向量的文件请先在源软件转换成规则的雾体积。
- 外部程序读取时如果只看见灰色体积，请在体积材质里分别选择 density、flame 和 temperature 作为密度、发光与温度的输入。不同软件的体积着色器不一定呈现相同颜色。

## 验证

开发目录提供 `tests/vdb_blender.py`。对导出的某一帧执行以下命令可以验证 Blender 体积数据块、通道类型及体素变换。

```powershell
& "D:\blender\blender.exe" --background --factory-startup --disable-autoexec --python-exit-code 1 --python tests/vdb_blender.py -- "D:\renders\frame_0001.vdb"
```
