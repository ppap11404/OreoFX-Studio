# Oreo FX Studio 10 示例模型

这四件原创道具采用 GPL-3.0-only。可直接从 [examples/Ten/Models](../../examples/Ten/Models) 载入对应 GLB。同名 `.mask.png` 与模型放在一起，工作台会自动读取阵营色和灯光区域。GLB 自带 30 fps 的节点动画，Y 轴朝上，舰首和炮口朝 −Z。

| 名称 | 动画与挂点 | 推荐取景 |
| --- | --- | --- |
| Catenary 放电塔 | `node:Anode`、`node:Cathode`、`node:Corona` 随电极转动。配合 `runner/node:Command` 可向移动中的 Ardent 放电。 | `TenTesla` 的 F8、F9 对照白闪和反相，F13 检查塔身遮挡。 |
| Ardent 双炮坦克 | F0–28。左炮 `node:Muzzle_L` 在 F3 开火，右炮 `node:Muzzle_R` 在 F7 开火，各自在两帧内完成后坐。排气口为 `Vent_L`、`Vent_R`，炮塔顶有 `Command`。 | 八面使用居中的 `size=0.425`。单面用 `size=0.47`、`transform.offset=[0,-0.08,0]`、`yaw=218`、`pan=0.20`，为左下方的喷焰留空间。关闭模型动画循环。 |
| Kestrel 预警塔 | F0–47。F6 下部支柱 `Charge`，F14 高压舱 `Relay`，F21 天线馈源 `Receiver` 与转座 `Bearing` 分离。F26 支架触地，F29 高压舱触地，F31 观察室落地，F36 天线落地。静止的 `Dust` 和 `Impact` 可用于地面扬尘。 | `size=0.65`、`yaw=218`、`offset=-0.045`。使用 `repeat=false`，延长工程时长可继续做余烟。 |
| Breakwater 驱逐舰 | F0–59。轻微升沉、横摇、纵摇与雷达旋转，支持循环。左舷水线 `Impact`，右舷 `Opposite`，舰艏 `Bow`，舰艉 `Wake_L`、`Wake_R`。另有 `Funnel`、`Magazine`、`Landing`、`Bridge`、`Radar` 和两个炮口。 | `size=0.775`、`transform.offset=[0,-0.067,0]`、`yaw=237`、`offset=-0.012`，关闭陆地投影。F0 的左舷水线位于特效坐标约 [−0.164, −0.364, 0.017]。 |

取景均采用 `elevation=30` 和 `zoom=1`。角色动作和 GLB 模型分别载入，以上均用 `role:"model"`。把表中的挂点名称加上 `node:` 前缀。以工作台 MCP 根目录设为仓库根目录为例，可执行以下批处理检查左炮运动。

```json
[
  {"name":"asset_import","arguments":{"path":"examples/Ten/Models/Ardent.glb","role":"model","new_scene":true}},
  {"name":"glb_set","arguments":{"values":{"transform":{"size":0.47,"offset":[0,-0.08,0],"repeat":false},"team":[220,57,42],"clip":0}}},
  {"name":"parameter_set","arguments":{"values":{"yaw":218,"elevation":30,"pan":0.20,"offset":-0.04,"zoom":1}}},
  {"name":"stage_info","arguments":{"target":"node:Muzzle_L","frame":3}},
  {"name":"stage_info","arguments":{"target":"node:Muzzle_L","frame":5}},
  {"name":"preview_directions","arguments":{"directions":8,"frame":3,"width":192,"columns":4},"out":"ardent-views.png"}
]
```

已有特效工程应省略 `new_scene` 并保留原工程长度。若要冻结 GLB 动画，给 `glb_set` 的 `values` 传入 `{"clip":null}`。

## 从白模重新生成

从仓库根目录运行，需 Python 3、Sculta CLI 和 Blender 5.3。下方命令将工作文件写入 `target/ten-models`。只需修改材质、动画或挂点时可以直接使用仓库中的 Sculta 文件。修改 `author.py` 后运行 `python tools/ten-models/author.py`，这会重写三个 Sculta 文件。

```powershell
$work = "target/ten-models"
New-Item -ItemType Directory -Force -Path $work | Out-Null
foreach ($name in "Ardent", "Kestrel", "Breakwater") {
    sculta eval --scene --out "$work/$name.white.glb" --render "$work/$name-white.png" --size 720 --view iso "tools/ten-models/$name.sculta"
    if ($LASTEXITCODE -ne 0) { throw "Sculta failed for $name" }
    blender --background --factory-startup --python-exit-code 17 --python tools/ten-models/finish.py -- $name $work "$work/out" --render
    if ($LASTEXITCODE -ne 0) { throw "Blender failed for $name" }
}
```

Sculta 的坐标为 +Z 朝上、+Y 朝前。所有部件以 `骨架组__表面__部件名` 命名，使用 `--scene` 导出，便于在白模阶段单独编辑。Ardent、Kestrel、Breakwater 分别包含 319、387、303 个独立部件。驱逐舰采用 1∶10 展示比例。

`finish.py` 在各部件内焊接顶点，按骨架组合并，使用法线和 BVH 采样烘焙接触暗部。每个面角的 `COLOR_0` 保存颜色，`TEXCOORD_0` 区分普通表面、阵营色、固定灯与阵营灯。移动部件和挂点保留为独立节点。脚本输出白模旁的 `.blend`、Cycles 预览及 `out` 中的 GLB 与蒙版。普通 glTF 阅读器使用标准材质。阵营换色由工作台或 Oreo 读取蒙版后应用。

## 放电塔的源文件

进入本目录后可单独重建 Catenary。作者脚本 `Catenary/author.py` 生成同目录的造型源码。直接使用现成的脚本和白模导出命令即可复现节点和发光遮罩。

```powershell
New-Item -ItemType Directory -Path RebuiltTower
sculta eval --scene --out RebuiltTower/Catenary.white.glb Catenary/Catenary.sculta
blender --background --factory-startup --python-exit-code 17 --python Catenary/finish.py -- Catenary RebuiltTower RebuiltTower
```
