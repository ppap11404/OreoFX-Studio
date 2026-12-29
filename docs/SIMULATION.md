# 可编程粒子系统

工作台 10 支持让 AI 编写发射器逻辑、测量每个粒子的状态，再把同一次模拟交给多个渲染器。工程中的 `simulation` 管运动和事件，`graph_set` 编辑最终图像的合成。

## 跑通一次水面撞击

先用 `project_create` 建立一个 96 帧工程，或先用 `project_snapshot` 保护当前工程。把下列对象作为 `module_compile` 的 `system` 参数，加上 `sample:12` 即可试算第 12 帧。确认后通过 `simulation_graph_set` 提交同一个 `system`，并传入 `particles_only:true` 隐藏其他图层。实时编辑带上最新 `if_revision`。

```json
{
  "seed": 65031,
  "attributes": {
    "heat": 1280,
    "wet": false,
    "mass": 1.5
  },
  "modules": {
    "cool": [
      {"op":"set","target":"heat","value":"max(0,heat-25)"},
      {"op":"set","target":"color.rgb","value":"mix(vec3(0.28,0.24,0.20),vec3(1.8,0.45,0.07),saturate(heat/1100))"}
    ]
  },
  "colliders": [
    {"shape":"water","center":[0,-0.36,0],"material":3}
  ],
  "emitters": [
    {
      "name":"fragments","count":24,"duration":5,"life":46,"position":[0,0.36,0],
      "shape":"ring","radius":0.05,"speed":0.034,"speed_spread":0.45,
      "velocity":[0,-0.01,0],"jitter":0.008,"gravity":[0,-0.004,0],"size":0.019,"trail":6,
      "collide":true,"bounce":0.1,"friction":0.85,
      "spawn":[{"op":"set","target":"spin","value":"vec3(rand(-0.2,0.2),rand(-0.2,0.2),rand(-0.2,0.2))"}],
      "update":[{"op":"call","module":"cool"}],
      "collision":[{"op":"set","target":"wet","value":"water"},{"op":"emit","event":"boil","when":"water && heat>450 && hits==1"},{"op":"kill","when":"water"}],
      "renderers":[{"kind":"mesh","primitive":"shard"},{"kind":"ribbon","scale":0.22}]
    },
    {
      "name":"steam","on":"boil","source":"fragments","inherit_attributes":true,
      "count":6,"life":22,"life_spread":0.35,"direction":[0,1,0],"spread":38,
      "speed":0.018,"jitter":0.003,"size":0.035,"color":[0.85,0.94,1,0.55],
      "drag":0.035,"turbulence":0.0008,
      "update":[{"op":"add","target":"size","value":0.003},{"op":"set","target":"color.a","value":"0.55*(1-t)"}],
      "renderers":[{"kind":"volume","steps":8}]
    },
    {
      "name":"splash","on":"water","source":"fragments","count":6,"life":15,
      "speed":0.032,"spread":60,"align_normal":true,"size":0.006,"gravity":[0,-0.004,0],
      "color":[0.60,0.85,1,0.85],"renderers":[{"kind":"sprite","fade_out":0.5}]
    }
  ]
}
```

用 `event_trace {"event":"boil","last":30}` 查每个碎片第一次碰水的帧和位置，再查 `particle_inspect {"frame":20,"emitter":"steam"}`。复制某个粒子的父编号给 `particle_trace`，核对它的温度和轨迹。最后用 `simulation_validate` 和 `preview_sheet` 检查预算及画面。水面碰撞体只定义位置和响应，实际水波、反射和飞溅可以增加液体层。

## 时间和坐标

- 坐标是世界空间，Y 向上。地面通常约在 `y=-0.385`。速度以世界单位每帧计，重力以世界单位每帧平方计，旋转角 `angle` 和角速度 `spin` 分别以弧度和弧度每帧计。发射散角 `spread` 以度计。颜色是线性 RGBA，RGB 可大于 1。
- 第 0 帧执行 `system_spawn`，每帧执行 `system_update`。各发射器在 `start` 执行 `emitter_spawn`，之后每帧执行 `emitter_update`。系统层可写 `system.变量名`，发射器层可写 `emitter.变量名`、`emitter.position`、`emitter.velocity`、`emitter.rate`。
- 已有粒子先增加 `age`，对存活者执行 `update`，再加重力、无散度扰动，乘以剩余速度比例 `1-drag`，积分位置和角度。随后处理碰撞与 `after`。脚本 `kill` 或寿命结束会执行一次 `death`。每一帧只在最后生成新粒子，新粒子以 `age=0` 入场。寿命 1 帧的粒子只在出生帧显示。
- `count` 是普通发射器在 `duration` 帧内的总发射配额，`period` 大于 0 时周期重复，`end` 是最晚出生帧。事件发射器把 `count` 当作每次事件的数量，使用 `duration=1`、`period=0`。发射倍率 `emitter.rate` 取 0 到 32，并跨帧累计小数余量。
- `marker` 可填 `socket:muzzle`、`bone:hand_r` 或 `mount:gun` 等舞台目标。默认粒子出生后独立运动。勾连 `follow:true` 时，旧粒子和历史路径随挂点刚性变换。使用 `inherit_marker` 单独继承发射点的逐帧位移。投影、输出分辨率和相机旋转不参与积分。
- `shape` 可取 `point`、`sphere`、`surface`、`hemisphere`、`ring`、`cone`、`box`、`mesh`。球、球表面、半球、环形和网格发射默认沿径向或表面法线。对这些形状使用小于 180 的 `spread` 从该方向偏转。网格从 `mesh` 零基槽位选取，按本帧动画三角面面积均匀采样。
- `points`、`velocities`、`sizes` 支持逐粒指定。按发射器内从 0 开始的稳定 `index` 循环取样，前两项叠加到发射源，第三项是世界半径，适用于破碎几何和指定弹道。`trail` 最多存 128 帧。改变存活数量不会重排已有粒子编号。


## 模块和属性

`attributes` 声明每颗粒子的私有变量，`parameters` 定义系统变量，`variables` 放在每个发射器内。布尔值、数字、2 至 4 个数字组成的数组会推断为对应类型。需要整数时用 `{"type":"int","default":3}`。显式声明支持 `float`、`int`、`bool`、`vec2`、`vec3`、`vec4`。没有默认值时按零初始化。内部使用单精度浮点，整数赋值就近取整，稳定粒子编号在事件和查询中仍按 32 位无符号整数存储。

| 访问范围 | 变量 |
|---|---|
| 可读写 | `position`、`velocity`、`life`、`color`、`angle`、`size`、`spin`、`energy` 和自定义属性 |
| 只读 | `frame`、`seed`、`id`、`index`、`parent`、`depth`、`age`、`t`、`speed`、`distance`、`hits`、`normal`、`event_velocity`、`hit_speed`、`material`、`water` |
| 常量 | `pi`、`tau`、`true`、`false` |

`t` 是从 0 到 1 的单粒时钟。`id` 从 1 开始，普通发射器的 `parent` 为 0。向量可读取 `color.bgr` 或 `position.xz`，写入时须连续，例如 `color.rgb`。赋值可将标量扩展到所有分量，布尔值和数值分开检查。JSON 数组内可以混合数字和表达式，例如 `[0,"0.002*sin(age)",0]`。

| 指令 | 输入 |
|---|---|
| `set`、`add`、`mul`、`min`、`max` | `target` 目标与 `value` 字面量或表达式 |
| `force` | `value` 用作本帧速度增量 |
| `sample` | `channel` 通道与 `target` 数值属性，读取本阶段入口的世界位置 |
| `emit` | `event` 自定义事件名 |
| `kill` | 本帧结束此粒子并进入死亡阶段 |
| `call` | `module` 引用同一工程的模块 |

每条指令可以附加 `when` 条件。调用模块在编译时展开，未执行的分支也会被检查。表达式支持 `+ - * / % ^`、比较、逻辑运算、`vec2/3/4`、`abs`、`sqrt`、`floor`、`ceil`、`round`、`fract`、`exp`、`log`、`sign`、`sin`、`cos`、`saturate`、`length`、`normalize`、`noise`、`rand`、`pow`、`min`、`max`、`step`、`atan2`、`dot`、`cross`、`clamp`、`mix`、`smoothstep` 和 `if(条件,真值,假值)`。

- `rand()` 返回稳定的单粒随机数，`rand(-0.2,0.2)` 给定范围，`rand(frame+3)` 将帧号纳入采样。随机流使用系统种子、发射器名、发射器种子和出生序号。插入另一个发射器不改变已有发射器的随机序列。
- `noise(position*8)` 返回三维连续值噪声。除数接近零时除法返回零，`normalize` 遇零向量返回零，数值运算有有限幅度保护。
- 用 `field_write` 或 `field_bake` 准备外部场，再运行 `{"op":"sample","channel":"velocity","target":"wind"}` 和 `{"op":"add","target":"velocity","value":"wind*0.1"}`。需要先在 `attributes` 声明 `wind:[0,0,0]`。找不到通道或位于体积外时采样为零。将粒子写回烟火时用 `field_bake` 的粒子来源，修改源运动后重新烘焙。
- `behavior_save` 将模块及依赖的属性声明保存到一个新文件。`module_load` 加载模块后用 `simulation_patch` 编辑调用位置。数组整段替换，推荐先读取原有阶段。
- 模块如引用自定义的 `emitter.force`，请先在目标发射器上声明 `"variables":{"force":0.002}`，再加载该模块。每个发射器独立持有自己的局部值，库不会覆盖它们。导入时允许模块适配任一完整的局部变量布局，调用时逐个检查真实调用者。不能把两个不同发射器的局部声明拼成一套。需要在空工程里直接加载的通用参数可改用 `system.force`。

## 程序化曲线

在 `system.curves` 声明不超过 16 条曲线，用 `curve.名称` 读取。所有曲线共用 8192 键预算，100% 对应乘数 1。支持工作台的 `Linear`、`Hold`、`Smooth` 和带控制点的 `Bezier`。以下对象可以直接作为系统试算。

```json
{
  "curves":{
    "rate":[{"frame":0,"percent":20,"ease":"Smooth"},{"frame":15,"percent":200,"ease":"Smooth"},{"frame":28,"percent":0,"ease":"Hold"}],
    "fade":{"clock":"life","keys":[{"frame":0,"percent":100,"ease":"Bezier","handles":[0.2,0,0.8,1]},{"frame":100,"percent":0,"ease":"Linear"}]}
  },
  "emitters":[{
    "name":"embers","count":360,"duration":30,"life":17,
    "position":[0,-0.35,0],"speed":0.038,"spread":28,"color":[1,0.4,0.08,1],
    "emitter_update":[{"op":"set","target":"emitter.rate","value":"curve.rate"}],
    "update":[{"op":"set","target":"color.a","value":"curve.fade"}]
  }]
}
```

默认 `frame` 使用工程帧。`local` 自发射器开始帧起算。`age` 使用每颗粒子已存活的帧数。`life` 将曲线最后一个键映射至粒子最后一个存活帧。后两种时钟只能在粒子阶段使用，发射器时钟可在发射器和粒子阶段使用。表达式还可以读取 `fps` 和当前秒数 `seconds`。

## 事件、碰撞和安全边界

事件发射器通过 `on` 监听 `birth`、`death`、`collision`、`water`、`peer` 或自定义事件，`source` 可限制来源发射器。`delay` 表示延迟帧数。事件子粒子的 `position` 叠加在父事件位置上，`inherit_velocity` 乘以传入速度，`align_normal:true` 把局部向上旋转到接触面法线。`inherit_attributes:true` 会复制父事件携带的自定义属性。子粒子先执行 `event` 再执行 `spawn`。工程级 `signals` 可以注入外部时间信号，例如 `[{"frame":8,"event":"ignite","position":[0,-0.3,0]}]`。

发射器设置 `collide:true` 后启用工程 `colliders`。使用 `collision_probe` 预查几何和速度。碰撞会更新表面法线、材质序号、碰撞次数、入射速度与法向动能。声明 `mass` 可以影响质量，默认为 1。编辑 `bounce`、`friction` 和 `stick` 控制反弹、摩擦和黏附。默认按粒子半径碰撞，另设 `collision_radius` 可独立指定。

粒子每次碰撞后先执行 `collision`，再按更新后的速度扫掠本帧剩余的时间，移动碰撞体也从这一时刻继续计算。单帧单粒子最多处理 8 次场景接触。耗完预算仍有剩余时间时保留最后一个安全位置，`profile.contact_limit` 记录受影响粒子数。静止接触不会每帧重复产生烟尘。显式设置 `penetration` 大于零时，保留该比例的相对速度并穿透首次命中的表面，本帧余下时间自由前进。

开启 `peers:true` 的粒子之间按扫掠球和空间哈希检测碰撞。两颗粒子都会产生 `collision` 和 `peer` 事件。同伴冲量或球体分离产生的新位移还会按这一帧的最终障碍物姿态扫掠，沿表面滑动。修正与普通碰撞共用单帧 8 次接触预算。空间哈希使用场景碰撞后的起终点构造单段扫掠包围盒，依次处理较晚粒子、邻格 X/Y/Z 与较早粒子编号。相同输入的响应和子事件顺序不受 GPU 线程调度影响。空间哈希每帧构建一次，场景内折返路径及粒子间碰撞引发的新路径不会在同一帧重新构建。高速密集接触建议提高采样帧率并等比减小速度。

以下系统对象可放入 `simulation_graph_set` 的 `system`。两颗粒子在帧 1 对穿前交换速度，每侧触发一次事件。将 `backend` 改为 `cpu` 后作为 `simulation_compare.other` 可核对两种计算路径。

```json
{
  "backend":"gpu",
  "emitters":[
    {"name":"shot","count":2,"peers":true,"size":0.02,"bounce":1,
     "points":[[-0.1,0,0],[0.1,0,0]],"velocities":[[0.2,0,0],[-0.2,0,0]]},
    {"name":"spark","on":"peer","source":"shot","speed":0.03,"life":8}
  ]
}
```

同一阶段内相同的自定义事件按粒子合并，事件使用该阶段结束时的已更新属性。多个子事件按广度优先执行。可通过 `max_depth`、`max_events`、`max_particles` 限制每次连锁层数、每帧事件数、活跃数及每帧出生数。`merge_distance` 以世界单位设置同名事件、同一来源发射器内的距离合并，保留第一个。监听中的事件优先于只用于诊断的记录。默认深度 4、每帧 8192 个事件、65536 个粒子。超限会报告计数。

`simulation_graph_get {"vocabulary":true}` 返回完整默认值、操作名和限制。每阶段最多展开 256 条操作、512 条虚拟机指令，模块展开深度不超过 8，不接受递归。不能在工程中输入 WGSL、访问文件或调用操作系统。

## 回放、性能和验收

`backend` 选 `cpu` 使用参考实现，`gpu` 要求计算设备执行粒子更新字节码、力与积分。至少有两颗粒子参与 `peers` 时，GPU 还会构建空间哈希并查询邻域。系统变量、发射器、出生、场景碰撞、粒子精确碰撞与冲量响应、外部通道采样、事件和收尾保留在 CPU。GPU 结果逐步回读，便于同帧分配稳定的子粒子编号。CPU 和 GPU 的浮点函数可能有微小舍入差异，重要临界事件建议在最终后端复核。

散列表每帧清除活动区域，GPU 先按扫掠中点计算网格、插入哈希表并建立同格链表，再查询每颗粒子的 27 个邻格。哈希冲突时比对完整三维格坐标并线性探测。探测 128 个槽位仍无法插入时报告设备路径失败，自动模式会改用 CPU 重放。候选按行压缩，稠密时补读剩余部分，CPU 对每行排序后依次解算。每帧上限为 400 万个候选和 262144 次粒子对响应，超限会报错，不会截断邻居或换后端绕过预算。

`auto` 在每帧独立选择两项计算的后端。扣除刚到寿命的粒子后，单个发射器至少有 8192 个粒子要积分，且 `update` 展开后至少 32 条字节码指令，才调度 GPU 更新。场景碰撞后仍有至少 4096 颗粒子参与 `peers` 时，使用 GPU 构建空间哈希。这样会考虑分批发射、寿命和事件连锁。首次满足条件的帧才初始化设备。自动模式遇到初始化、设备或调度错误，会丢弃当前工程的模拟缓存，从头用 CPU 重放并在 `fallback` 记录原因。严格 GPU 模式直接报告失败。选择阈值是考虑逐帧回读成本的经验值，具体性能可在目标机器上用同一工程对比。

没有 `update` 字节码的发射器可以直接积分。强制 GPU 运行时，这类粒子按各自的重力、阻力、湍流、旋转等参数合批，每颗粒子上传和回读各 96 字节。普通脚本仍按发射器分别执行。两条路径复用同一份上传缓冲区，运动完成后统一按稳定编号处理碰撞和事件。用 `motion_emitters`、`motion_particles` 和 `motion_dispatches` 可分别查看这一帧合批的发射器数、参与粒子数和 GPU 派发次数。

每隔 8 帧按预算保留完整的状态检查点。后退时恢复有效前缀。修改运动、场、挂点或种子会重新计算。单纯观察另一个方向、缩放镜头或改变输出尺寸可以继续复用轨迹。各后端共享总计约 192 MiB 的回放缓存预算，当前活动状态及调用方仍引用的结果另计。

| MCP 工具 | 建议检查 |
|---|---|
| `particle_inspect` | 传 `frame`、可选 `emitter`、`id`、`offset`、`limit`，查看 `particles` 和 `profile` |
| `particle_trace` | 传 `id` 与帧段，查看 `trace`、父编号、位置和单粒属性 |
| `event_trace` | 按 `event`、`emitter` 或 `id` 过滤 `events`，传编号时也检索其直接子事件 |
| `performance_profile` | 查逐帧耗时、后端、GPU 批次、碰撞耗时、出生死亡及缓存状态。微秒数为状态生成时的记录，包含 CPU 提交和回读时间 |
| `simulation_validate` | 查稳定编号、有限数、寿命、轨迹、预算、速度、能量和穿透。每帧最多均匀抽查 2048 个参与场景碰撞的旧粒子 |
| `simulation_compare` | `other` 传另一份系统对象，按编号检查位置、速度、颜色、属性和事件差异。常用于同一工程 CPU/GPU 对照 |

帧段使用 `first`、`last` 和 `step`。只传 `frame` 检查一帧。计数以实际采样帧为准。批量导出前，先取关键帧快速复核，再用步长 1 做逐帧检查。预算通过仍需检查 `preview_directions`、最终文件与实际游戏画面。

正式导出的 `render_audit` 还会检查实际用到的粒子状态在此前推进中发生的预算异常。假如 F0 需要发射 20 颗粒子却只剩 1 个名额，即使只导出 F1–4 或直接命中缓存，`degraded` 也为真。此时 `warnings.particle_limit` 的 `first` 和 `last` 均为源帧 0，`peak` 为 19，`samples` 为 0，`prior_frames` 为 1。遇到这类提示先从 F0 跑一次逐帧 `simulation_validate`，再决定是否调整预算。

`samples` 只计直接绘制到异常状态的次数。同一帧的不同方向或曝光子样本各计一次。`prior_frames` 只在截取、跳帧等情况下出现，按每次模拟中未直接绘制的异常源帧去重。后来逆向绘制到该帧，就转入直接采样统计。截短无监听者的事件日志只影响检查记录，不触发降级。武器分件分别记录在 `result.components[].render_audit`。

`profile.requested_backend` 表示请求的设置，`backend` 是本帧采用的后端。`update_backend=mixed` 表示同帧有不同发射器分别使用 CPU 和 GPU，`no_update` 表示这一帧没有需要积分的旧粒子。`gpu_us` 包含主机打包、上传、提交和读回，以及自动模式首次初始化设备的耗时。`host_phase_us` 表示其余主机阶段。统计不包含图像着色和编码。

帧段统计 `sampled_cpu_particles` 和 `sampled_gpu_particles` 是各采样帧积分粒子数之和。`sampled_gpu_transfer_bytes` 包含上传和读回。`sampled_fallback_frames` 是带降级记录的帧数。大量无监听者的事件可能超出检查记录上限，`truncated_records` 是 `dropped_events` 中仅影响日志的部分，这种情况报告警告。检查 `sampled_budget_drops` 和 `sampled_depth_limited` 可定位真正影响模拟的超限。实际丢失的子发射、超过深度预算或粒子预算会导致验证失败。

### 碰撞和显存诊断

* `peer_backend` 标明空间哈希使用 `gpu`、`cpu` 或没有足够参与者的 `inactive`。`peer_live` 为本帧参加查询的粒子数，`peer_checks` 为候选对数，`peer_max_neighbors` 为单行最多候选数，`peer_hits` 为实际响应的粒子对数。`world_sweeps` 为场景扫掠次数。
* GPU 哈希的 `peer_dispatches` 应为 2，`peer_readbacks` 应为 1 或 2。`peer_hash_buckets` 为活动哈希槽数。`peer_gpu_us` 计入 `gpu_us` 和 `peer_broad_us`，后者也计入 `collision_us`，不能重复相加。聚合字段包括 `sampled_peer_dispatches`、`sampled_peer_gpu_us`、`sampled_peer_transfer_bytes`、`sampled_peer_checks` 和 `sampled_peer_hits`。
* `sampled_peak_gpu_buffer_bytes` 估算采样帧用到的模拟内核的常驻缓冲区容量。`sampled_peak_gpu_readback_bytes` 单列两种内核共享的主机可读缓冲区。设备可在帧间保留池中的缓冲区。这些值不包含图形渲染、流体、驱动、临时分配或系统其他进程，不能用作整卡占用读数。自动模式降级时查看 `sampled_first_fallback.reason`。
* 先看 `simulation_validate.valid` 和 `issues`。再查看 `warning_frames` 中每种警告的采样帧数，分页不影响汇总。警告供复核，不直接判定失败。`newborn_exempt` 和 `intentional_pass_through` 分别统计出生帧与主动穿透的豁免粒子。`possible_penetrations` 统计终点球体和表面重叠，以及没有本帧接触记录却穿过表面的可疑路径。`possible_tunneling`、`centers_inside`、`max_overlap`、`penetration_ids` 和 `unsampled_particles` 帮助定位问题。脚本主动移动位置也可能触发警告。
* `energy.total_kinetic` 按各粒子质量与世界速度求和。负的事件能量、达到数值上限的事件能量或超出该范围的动能分别提示 `negative_energy` 或 `energy_range`。场景碰撞在表面参考系中比较动能，粒子对比较两者动能和，均在执行碰撞脚本前检查。被动接触的增量高于 `1e-9 + 0.00005 × 初始动能` 时报告 `passive_contact_energy_gain`。恢复系数大于 1 的主动增能单列在 `energy.driven_gains`。

### 复测空间哈希

在有 Vulkan 或 DX12 计算设备的构建机上执行下列测试。第一条逐行对比候选顺序、边界格、稠密回读、预算保护和设备失败后的重放。第二条只打印邻域搜索的耗时。

```text
cargo test --release --locked --lib simulation:: -- --include-ignored --test-threads=1
cargo test --release --locked --lib gpu_peer_measure_warm_broad_phase -- --ignored --nocapture --test-threads=1
```

下表是在 RTX 5090、Vulkan、Release 上预热后 5 次测量的中位数。输入是相同的三维散点，CPU 采用紧凑哈希表和溢出映射，GPU 计入上传、两次计算派发、读回和候选排序。只比较空间哈希构建与候选查询，不包含粒子打包前的轨迹计算、精确扫掠、事件、流体和绘制。不同设备和空间分布的分界点会变化。

| 粒子数 | 候选对数 | CPU 毫秒 | GPU 毫秒 |
|---:|---:|---:|---:|
| 512 | 124 | 0.074 | 0.205 |
| 1024 | 5560 | 0.248 | 0.328 |
| 4096 | 1038 | 0.517 | 0.201 |
| 4096 | 24557 | 1.087 | 0.470 |
| 65536 | 17268 | 10.778 | 0.767 |
| 65536 | 419013 | 23.553 | 2.794 |
