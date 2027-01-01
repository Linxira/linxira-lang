# 性能基准（bench）

本目录是 Linxira 的**长期性能评测基线**，用于定期评估并推动执行引擎逐档达标。目标阶梯：

1. **Go 档**：`linx run` 在纯计算与常规分配负载上达到原生 Go 的同一档位（不要求更快，但不能数量级落后）。
2. **Java 档**：达到 HotSpot JVM 的同一档位（含 JVM 启动时间）。
3. **C / Rust 档**：接近 C -O2 / Rust -O 的原生性能，同时 GC 暂停满足增量预算。

> 当前自举阶段：RFC 0004 §4 的 **Stage 0（自举前基线）已完成**；**Stage 1（第一次自举编译器尝试）进行中**（`bootstrap/stage1/front.linx` 已覆盖八批 55 个错误码 / 115/115 差分、228 条诊断）；`bootstrap/stage0/tiny_compiler.linx` 只是可行性试验，不是自举编译器。本基线在自举前建立，用于自举前后以及每轮 GC / 后端 / 解释器改动后的回归对照。

## 目录结构

| 路径 | 用途 |
|---|---|
| `cases/*.linx` | Linxira 基准源码（模块名与文件名主干一致，可直接 `linx check` / `linx run` / `linx build --emit=c`） |
| `refs/bench.c` / `bench.rs` / `bench.go` / `Bench.java` / `bench.py` | C / Rust / Go / Java / Python 等价手写参考实现 |
| `run.py` | 统一驱动：自动发现工具链、编译、结果校验、预热与计时、分档判定、JSON 导出（零第三方依赖） |
| `algo/` | **真实算法子套件**：6 道日常算法（`pi_machin`/`pi_spigot`/`sieve`/`quicksort`/`matmul`/`mandelbrot`），`algo/cases/nogc/` 为无 GC `.lin` 对照，`algo/refs/` 为同算法 C / Python 参考，`algo/run.py` 独立驱动并归档 `results/algo_*.json` |
| `results/*.json` | 历次基线记录，按日期命名 |
| `ab-lin-simplification.md` | 编译耗时实测基线与 `.lin` 有界安全模型 A/B 对照实验方案（RFC 0006） |
| `go-syntax-probe.md` | Go 核心子集语法探针（P0）：8 个 Go 写法样例的实测诊断、parser 触点清单与 P1–P6 成本（RFC 0007） |

## 负载设计

四道题均为纯计算，无 I/O 与网络，结果可精确校验（防止编译器把计算优化掉）：

| 负载 | 主要压力 | 预期结果 |
|---|---|---|
| `fib` | `fib(28)` 递归：函数调用、栈帧与分支 | `317811` |
| `lcg` | 2000 万次 `x = (x * 1103515245 + 12345) % 2147483647`：紧循环与整数乘模吞吐；串行依赖阻止循环折叠 | `1508343959` |
| `primes` | 统计 `2..=100000` 素数个数：嵌套循环、取模与分支 | `9592` |
| `alloc` | 10000 轮创建 64 元素 `Vec<i64>` 短命对象：堆分配与 GC 回收压力 | `640000` |

所有实现的输出必须与预期结果一致，否则标记 `MISMATCH`，该次计时不作数。

## 评测方法

- **计时口径**：墙钟时间（`time.perf_counter()`），含进程启动；每个组合先预热 1 次，再取 N 次中位数（默认 N=3）。这样对 C/Rust/Go/Java 的启动开销是保守的，不作有利于 Linxira 的裁剪。
- **被测路径分别计分**：
  - `Linx 解释(<gc>)`：`linx run --gc=<gc>`，覆盖 `mark-sweep` / `generational` / `incremental` / `off`；
  - `Linx→C(<gc>)`：`linx build --emit=c --gc=<gc>` 生成 C，再 `gcc -O2` 编译为原生机器码。
- **输出暴露的最小改动**：C 后端暂不支持 `println`，因此 `cases/*.linx` 的 `main` 只计算结果；驱动对解释器传入追加了一行 `println("{r}")` 的临时副本（用于结果校验），对 C 后端产物仅在 `main` 末尾追加一条 `printf`（用于暴露结果并防止死代码消除）。**所有计算代码均由 Linxira 编译器生成，未手写替换。**
- **分档口径**：对每个负载计算 `Linxira 耗时 / 参考语言耗时`，再取四项负载的**几何平均**。这样既避免被单项极端值主导，也反映综合性能。

## 分档判据（几何平均相对倍率）

| 档位 | 判据 | 说明 |
|---|---|---|
| Go 档 | `Linx 解释 ≤ 1.5 × Go` | 第一阶段目标：进入原生编译语言同档 |
| Java 档 | `Linx 解释 ≤ 1.5 × Java`（含 JVM 启动） | 第二阶段目标 |
| C 档 | `Linx 解释 ≤ 1.5 × C -O2`，且 GC 暂停达标 | 第三阶段目标 |
| Rust/C 终档 | `Linx 解释 ≤ 1.2 × C -O2`，GC 暂停满足增量预算 | 长期目标 |

C 后端路径按同样的 C 档标准单独判定，不作为解释器达标理由。

## 运行方式

```bash
# 先构建 release 版 linx（解释器评测以优化构建为准）
cd compiler && cargo +stable-x86_64-pc-windows-gnu build --release --offline -p linx-cli

# 回到仓库根，跑完整基线（默认 3 次中位数，自动带时间戳归档）
python bench/run.py --stage stage0-baseline

# 阶段性验收检测（全量测试 + 示例 check + verify，同样带时间戳归档）
python bench/stage_check.py --stage stage0-baseline

# 快速摸底（不归档）
python bench/run.py --repeats 1 --no-archive

# 单独对比四种 GC 策略（只看分配压力与递归）
python bench/run.py --cases alloc,fib --repeats 3 \
  --interp-gcs=mark-sweep,generational,incremental,off --gc-stats

# 指定只跑部分负载 / 实现
python bench/run.py --cases fib,lcg --c-gcs=off
```

缺失的工具链会被自动跳过；Go 若未在 PATH，会尝试 `C:\Program Files\Go\bin\go.exe` / `/usr/local/go/bin/go`。

## 时间戳与归档追溯

`run.py` 与 `stage_check.py` 每次运行都会自动采集并写入 JSON 归档：

- `timestamp`：ISO 8601 带时区时间戳（精确到秒），例如 `2026-12-26T17:30:00+08:00`；
- `stage`：`--stage` 指定的阶段标签（`stage0` / `perf-slot` / `stage1` 等），区分优化或自举阶段；
- `git`：`commit` 全哈希、`short` 短哈希、分支名、`dirty`（工作区是否含未提交改动）；
- 基准结果还包含 `linx` 可执行文件路径、`gc`、`repeats`、`results`、`ratios`、`tiers`（分档判定）；
- 阶段检测还包含每项检测的 `pass`、`exit_code`、`ms`、命令与输出摘要、`tests_passed`。

归档文件名格式：`bench/results/bench_<YYYYMMDDTHHMMSS+0800>_<stage>_<shortsha>.json` 与 `bench/results/stage_<...>.json`，按时间戳排序即可完整追溯「哪个时期、哪个阶段、哪个提交」的性能与验收状态。

## 定期执行约定

- 每次涉及**解释器求值、环境变量、GC 策略、C 后端代码生成**的改动后执行；
- 无改动时每月执行一次，结果写入 `bench/results/YYYY-MM-DD.json`，并更新下方基线摘要；
- 判据回退（任一负载相对倍率恶化 > 20%）视为性能回归，需定位后再合并。

## 真实算法子套件（bench/algo）

`bench/cases/` 的四道题都落在「标量 `while` 循环」上——正好是字节码 VM 的快通道覆盖的形态，不能代表真实程序。`bench/algo/` 补一组日常工程里真正会写的算法，用来同时衡量**功能覆盖面**与**各执行路径吞吐**：

| 负载 | 文件 | 考察点 |
|---|---|---|
| 算 π（浮点） | `algo/cases/pi_machin.linx` | Machin 公式，200 万项 arctan 级数；浮点热循环 |
| 算 π 小数 | `algo/cases/pi_spigot.linx` | Rabinowitz–Wagon spigot，600 位十进制；整数 `Vec` 下标读写 |
| 素数筛 | `algo/cases/sieve.linx` | 埃拉托斯特尼筛 `1e6`；数组下标 + 嵌套 `while` + 分支 |
| 原地快排 | `algo/cases/quicksort.linx` | 20 万 LCG 整数；递归 + 交换 + 下标 |
| 矩阵乘 | `algo/cases/matmul.linx` | 150×150 扁平 `Vec<i64>` 三重循环 |
| Mandelbrot | `algo/cases/mandelbrot.linx` | 240×240 复数逃逸迭代；浮点分支 |

- 参考实现同源同算法：`algo/refs/refs.c`（`gcc -O2`）与 `algo/refs/refs.py`（CPython）。
- 无 GC 档对照在 `algo/cases/nogc/`：`pi_machin.lin`、`sieve.lin`、`quicksort.lin`（`@tier(checked)`；快排用 `&mut Vec<i64>` 递归借用，验证 checked 借用规则可写真实算法）。
- 驱动会先用 `linx build --emit=c` 尝试生成并 `gcc -O2` 编译每道题，不支持的构造记为 `UNSUPPORTED` 并写入归档的 `unsupported` 字段——**覆盖缺口与耗时同样重要**。

```bash
python bench/algo/run.py                       # 3 次中位数，归档 bench/results/algo_*.json
python bench/algo/run.py --repeats 1 --no-archive
python bench/algo/run.py --cases sieve,matmul --gc-stats
python bench/algo/run.py --interp-gcs mark-sweep --no-c-backend
```

判读口径：解释器路径同时给出 vs C 与 vs Python 倍率；`Linx→C` 按 C 档标准（≤1.5× C）单列，不拿来替解释器达标。

### 实测发现（2026-12-27，linx `add6a80`，release）

- **解释器（AST/VM 双路径）**：6 道算法解释执行全部正确，但几何平均 **173.43× C / 15.31× Python**（`mark-sweep`；`off` 为 173.23× C，几乎无差）。原因是热路径 VM（`vm.rs`）只接受标量 `i64`/`bool`/简单字符串字面量、局部槽位、`while`、算术比较、同模块直接调用；浮点字面量、`Vec`/数组、下标、`for`、结构体/枚举、闭包任一出现，**整个函数**回退 AST 解释器。这六道题无一命中 VM：`pi_machin`/`mandelbrot` 因浮点，`pi_spigot`/`sieve`/`quicksort`/`matmul` 因 `Vec` 构造或下标。对照 `bench/cases` 四道纯标量题（VM 命中，22.99× C ≈ 1.8× Python）：**真实算法在解释器上的落点是 Python 之下 6.8–22.5 倍**。
- **GC 不是瓶颈**：`--gc-stats` 显示 6 道题 `collections=0`、`allocs` 0–3（`Vec<i64>`/`Vec<f64>` 的元素是内联 `Value`，整只 Vec 只占 1 个堆对象）。`.linx` 的 `mark-sweep`/`off` 与无 GC 的 `.lin` 版本耗时同级（无 GC 版几何平均 197.05× C / 16.99× Python，差异在机器噪声与 checked 路径内）。继续调 GC 策略对这类负载没有收益。
- **`Linx→C` 原生路径**：3 道可编译题（`sieve`/`quicksort`/`matmul`）几何平均 **1.31× C**（单题 1.07–1.82×，C 参考耗时里进程启动占比大），与手写 C 同档；**另外 3 道被覆盖缺口挡住**：`f64` 不支持（`pi_machin`、`mandelbrot`），复合赋值 `/=` 不支持（`pi_spigot` 只差这一处）。
- **无 GC `.lin`（checked 档）**：`pi_machin.lin`、`sieve.lin`、含递归 `&mut Vec<i64>` 借用的 `quicksort.lin` 全部通过 `linx check` 与借用检查并给出正确结果——双档语义在真实算法上成立。
- **顺带暴露的功能缺口**（均以 `linx run` 实测）：
  - `let i = 3.7 as i64` 类型检查通过，但运行期 `i` 仍是 `3.7`（`i + 1 == 4.7`）——解释器的 `as` 只实现了整数位宽掩码，浮点→整数截断是空操作；
  - `f64` 无 `sqrt`/`floor`/`ceil`/`abs` 等方法，`abs(x)` 也未定义，浮点只有 `to_string`；
  - `Map<i64, i64>` / `Set<i64>` 能通过 `linx check`，但 `Map::new()` / `Set::new()` 运行时报 `E-RUNTIME 未定义的函数`（类型层接受、运行时缺失）。
- **Stage 1 自举前端**：`bootstrap/stage1/front.linx` 对这 6 个 `.linx` 与 3 个 `.lin` 全部零诊断（在其当前覆盖子集内），说明语言前缀在自举侧没有落后于运行时。

## 基线记录

<!-- BASELINE_START -->
### 2026-12-26（linx `bde3911`，release 构建，3 次中位数，单位 ms）

环境：Windows x86_64；gcc 16.1.0 (MSYS2)、rustc 1.99.1、Go、Java 25.0.3、Python 3.13.14。原始数据见 `results/2026-12-26.json`。

| 负载 | C -O2 | Rust -O | Go | Java | Python | Linx→C(mark-sweep) | Linx 解释(mark-sweep) |
|---|---:|---:|---:|---:|---:|---:|---:|
| fib | 22.24 | 31.24 | 24.88 | 95.63 | 201.48 | **15.60** | 3137.84 |
| lcg | 93.59 | 125.67 | 112.28 | 180.40 | 2151.77 | **92.40** | 26166.35 |
| primes | 46.80 | 91.09 | 75.44 | 149.73 | 369.67 | 49.05 | 2818.47 |
| alloc | 23.37 | 51.83 | 44.46 | 98.17 | 288.26 | 35.05 | 626.19 |
| **几何平均相对 C** | 1.00x | 1.69x | 1.42x | 3.25x | 11.93x | **1.02x** | **89.31x** |

分档判定：

| 路径 | Go 档 (≤1.5x Go) | Java 档 (≤1.5x Java) | C 档 (≤1.5x C) | 结论 |
|---|---|---|---|---|
| `Linx→C(mark-sweep)` | 0.72x Go ✅ | 0.31x Java ✅ | 1.02x C ✅ | **已达 C / Rust 档** |
| `Linx 解释(mark-sweep)` | 62.71x Go ❌ | 27.49x Java ❌ | 89.31x C ❌ | 未达 Go 档 |

**关键结论**：C 后端路径已进入 C/Rust 档位；解释器路径仍落后约两个数量级，且 `mark-sweep` 并不比 `off` 慢（`off` 几何平均 108.56x C，反而更慢）。瓶颈主要在解释器求值架构：`Env` 使用 `Vec<Arc<Mutex<HashMap<String, Binding>>>>`，每次变量读写都要加锁并做字符串哈希，每次函数调用 `child()` 分配新作用域；`eval_expr` 直接遍历 AST 且无固定槽位/字节码/类型特化。

### 补充：GC 策略对照（`alloc` + `fib`，3 次中位数，ms）

| 策略 | alloc | fib | alloc 的 GC 统计（`--gc-stats`） |
|---|---:|---:|---|
| `mark-sweep` | 770.96 | 3204.67 | 434 次 major，collected=9981，live=19 |
| `generational` | 726.85 | 3375.50 | 434 minor + 4 major，promoted=434 |
| `incremental` | 648.20 | 3036.57 | 28644 slices，max_pause_us=64，collected=9981 |
| `off` | 814.81 | 3581.06 | 0 次回收，live=10000，bytes=1,840,000 |

四种策略相差仅约 ±12%，关闭 GC 反而最慢；`fib` 完全不产生堆对象，四种策略差异同样在噪声范围内。这说明「GC 模式慢」的主因不是标记/清扫算法，而是：

1. 解释器本身（`Env` 锁 + 字符串哈希、AST 逐节点解释、`alloc_obj` 的临时根登记）占了绝大部分时间；
2. GC 触发偏频繁：`MIN_THRESHOLD` 为 4KB 且自适应阈值为 `2 × bytes_live`，短命对象场景下存活量极小，阈值长期贴着下限，10000 次分配触发 434 轮回收；
3. 增量 GC 暂停预算过严（`max_pause_us=64`），产生 28644 次切片调度，吞吐反而被分片开销拖累。

后续优化优先级：**先做解释器槽位化/字节化以跨过 Go 档**，同时把 GC 最小阈值与增量暂停预算按吞吐目标重新标定；这两项互不冲突，可并行验证。

### 2026-12-26 · 阶段 `perf-vm`（linx `77dfe90`，3 次中位数，单位 ms）

归档：`results/bench_2026-12-26T182327_0800_perf-vm_77dfe90049ea.json`；阶段检测：`results/stage_2026-12-26T182540_0800_perf-vm_77dfe90049ea.json`（162 tests 全绿）。

改动：`linx-eval` 新增静态槽位字节码 VM（`src/vm.rs`），可编译函数在执行期用整数槽位数组替代 `Env` 的锁与名字哈希；`Safepoint` 仅在 GC 到期时登记根，根登记只保留指向托管堆的值；不支持的构造回退 AST 解释器。

| 负载 | C -O2 | Go | Java | Python | Linx→C(m-s) | 解释(m-s) 基线 → perf-vm | 解释(off) 基线 → perf-vm |
|---|---:|---:|---:|---:|---:|---:|---:|
| fib | 17.33 | 28.70 | 95.86 | 199.04 | 18.96 | 3106.21 → **218.38** | 3258.91 → **214.05** |
| lcg | 100.45 | 112.94 | 152.93 | 1961.47 | 110.10 | 23441.34 → **2637.54** | 26933.39 → **2774.31** |
| primes | 22.91 | 30.30 | 96.49 | 243.26 | 26.17 | 3015.66 → **447.26** | 3187.84 → **506.81** |
| alloc | 18.15 | 30.94 | 97.46 | 214.30 | 27.25 | 671.42 → 784.49 | 748.89 → **634.59** |
| **几何平均相对 C** | 1.00x | 1.43x | 3.71x | 12.95x | **1.20x** | **100.57x → 22.99x** | **109.81x → 22.66x** |

- 带 GC 与无 GC 两条路径均提速约 **4.4–4.8 倍**；`fib` 提速 14.2×、`lcg` 8.9×、`primes` 6.7×；`alloc` 仍主要受 `Vec` 方法调用与堆分配开销制约。
- 分档判定：`Linx 解释(mark-sweep)` 16.06×Go / 6.19×Java（未达 Go 档，已优于 Python 的 12.95×C）；`Linx→C(mark-sweep)` 0.84×Go / 0.32×Java / 1.20×C（**C 档达标**）。
- 已证伪的两条微调路线（未入库）：仅把 `Env` 的 HashMap 换成槽位数组、仅给整数二元运算加快路径，均因每次变量访问的锁与名字哈希仍在而无收益（~110×C）。架构级改造（静态槽位字节码）才是有效路径。
- 下一阶段目标：继续压缩解释器的指令分派与 `Vec` 方法热路径以逼近 Java 档；Go/C 档由原生后端与 C 后端承担，自举 Stage 1 在此稳定执行模型之上启动。
### 2026-12-27 · 真实算法基线 `algo-baseline`（linx `726c663`，release，3 次中位数，单位 ms）

归档：`results/algo_2026-12-27T172137_0800_algo-baseline_726c663c7605.json`（子套件说明与发现见上节）；运行时的本地同树提交为 `726c663`，经 `gh api` 推送后的远端节点为 `5ed59ed`（API 规范化了提交时间戳，树内容一致）。

| 负载 | C -O2 | Python | Linx→C | Linx 解释(mark-sweep) | Linx 解释(off) | Linx 无GC(.lin) |
|---|---:|---:|---:|---:|---:|---:|
| pi_machin | 40.63 | 435.74 | 不支持(`f64`) | 7487.00 | 7112.76 | 7414.15 |
| pi_spigot | 28.11 | 365.09 | 不支持(`/=`) | 2485.10 | 2841.72 | — |
| sieve | 29.05 | 338.43 | 52.83 | 5044.98 | 4111.78 | 4381.29 |
| quicksort | 43.27 | 540.23 | 49.89 | 12147.08 | 13316.82 | 12029.02 |
| matmul | 36.31 | 447.53 | 38.90 | 8128.55 | 7329.39 | — |
| mandelbrot | 43.04 | 363.57 | 不支持(`f64`) | 6586.16 | 7474.10 | — |

- 几何平均相对 C：Python **11.32×**；`Linx→C` **1.31×**（支持的 3 题，单题 1.07–1.82×，C 档达标）；解释器 `mark-sweep` **173.43×**、`off` **173.23×**；无 GC `.lin` **197.05×**（3 题）。
- 几何平均相对 Python：解释器 `mark-sweep` **15.31×**；`Linx→C` **0.11×**。
- 与 `perf-vm` 四道纯标量题（解释器 22.99× C ≈ 1.8× Python）对照：真实算法的解释器落点差一个数量级，瓶颈是 VM 覆盖而非 GC（`collections=0`）。

### 2026-12-27 · 阶段 `perf-float`（linx `5856b01`，release，3 次中位数，单位 ms）

归档：`results/algo_2026-12-27T174657_0800_perf-float_5856b016951e.json`。改动：补齐 `f64` 语言能力（方法 `abs/sqrt/sin/cos/tan/.../pow`、`min/max`、`to_string` 与全局 `sqrt/floor/ceil/round/trunc/abs`）、`as` 数值转换按 Rust 语义做截断/饱和、解释器 VM 增加浮点快通道（`PushFloat`/`CastTo`/浮点算术与比较）、C 后端支持 `double`/`math.h`/`/=` `%=`。

| 负载 | C -O2 | Python | Linx→C | Linx 解释(mark-sweep) | Linx 解释(off) | Linx 无GC(.lin) |
|---|---:|---:|---:|---:|---:|---:|
| pi_machin | 28.62 | 562.94 | **25.18** | **1030.09**（-7.3×） | 950.67 | 1057.70 |
| pi_spigot | 48.13 | 453.42 | 49.35 | 2806.57 | 3086.23 | — |
| sieve | 30.42 | 372.52 | 32.51 | 5578.04 | 4923.21 | 4912.09 |
| quicksort | 38.58 | 485.67 | 47.64 | 12548.40 | 10654.88 | 13371.63 |
| matmul | 29.94 | 403.32 | 36.40 | 7046.39 | 8110.19 | — |
| mandelbrot | 24.66 | 438.34 | **29.31** | **752.27**（-8.8×） | 914.50 | — |

- 覆盖：6/6 题全部正确，**`Linx→C` 6/6 题全部支持**（上一轮 3 题 `不支持`：`f64` / `/=`），单题 0.88–1.23× C。
- 几何平均相对 C：`Linx→C` **1.09×**（上一轮 1.31×）；解释器 `mark-sweep` **98.24×**（上一轮 173.43×）、`off` **99.26×**；无 GC `.lin` **127.41×**（上一轮 197.05×）。
- 几何平均相对 Python：解释器 `mark-sweep` **7.13×**（上一轮 15.31×）；`Linx→C` **0.08×**。
- 耗时变化集中在浮点题：`pi_machin` 解释器 7487 → 1030 ms（7.3×）、`mandelbrot` 6586 → 752 ms（8.8×）；其余 4 题为整数/容器负载，在测量波动范围内（0.89–1.15×），未见回归。
- 结论：浮点不再是功能缺口，也不是性能异常点；解释器与 C/Rust 档仍差约两个数量级，下一步优先级回到 **VM 覆盖面扩展**（`Vec` 下标/`for`/结构体/枚举/闭包）与 C 后端泛型容器，而非继续打磨浮点。


### 2026-12-27 · 阶段 `perf-vm-coverage`（linx `5539855`，release，3 次中位数，单位 ms）

归档：`results/algo_2026-12-27T185453_0800_perf-vm-coverage_5539855ad283.json`。改动：字节码 VM 覆盖面扩展（`Vec`/数组/字符串下标读写与切片、`Vec::new`/`Map::new`/`Set::new`/内建路径调用、`for-in` 与 C 风格 `for`、结构体字段读写、短路 `&&`/`||`、位运算、`loop`/`return`/`break`/`continue`、`as` 转换）；同时修复**语句形式循环遗留 unit 值**导致的嵌套循环操作数栈泄漏（嵌套循环下每次下标/调用点的 GC 根扫描退化为 O(n^2)），并加入 debug 构建下的字节码栈平衡校验器防回归。

| 负载 | C -O2 | Python | Linx→C | Linx 解释(mark-sweep) | Linx 解释(off) | Linx 无GC(.lin) |
|---|---:|---:|---:|---:|---:|---:|
| pi_machin | 46.92 | 598.56 | 43.10 | 1186.63 | 1211.18 | 1239.42 |
| pi_spigot | 48.17 | 460.95 | **37.12** | **512.03**（提速 5.5×） | 649.19 | — |
| sieve | 26.67 | 379.02 | 39.61 | **1145.68**（提速 4.9×） | 1034.55 | 1032.74 |
| quicksort | 43.10 | 583.45 | 48.59 | **2035.89**（提速 6.2×） | 2072.99 | 2046.48 |
| matmul | 35.96 | 572.35 | 35.09 | **1369.14**（提速 5.1×） | 1437.64 | — |
| mandelbrot | 41.28 | 411.32 | 30.70 | 992.16 | 1068.64 | — |

- 覆盖：6/6 题全部正确且 6/6 热函数进入字节码 VM（此前仅浮点题命中）；4 道整数/容器题耗时下降约 **5–6 倍**：`pi_spigot` 2806.57 → 512.03、`sieve` 5578.04 → 1145.68、`quicksort` 12548.40 → 2035.89、`matmul` 7046.39 → 1369.14。
- 几何平均相对 C：`Linx→C` **0.98×**；解释器 `mark-sweep` **28.17×**（`perf-float` 98.24×，**提速 3.5×**）、`off` **29.59×**；无 GC `.lin` **36.49×**（上一轮 127.41×）。
- 几何平均相对 Python：解释器 `mark-sweep` **2.26×**（上一轮 7.13×）、`off` **2.38×**；`Linx→C` **0.08×**。
- 浮点题（`pi_machin`/`mandelbrot`）绝对值略高于上一轮，但同轮 `C -O2` 参考也慢了 1.6–1.7×（机器噪声/频率波动）；按相对 C 归一化 `pi_machin` 36.0× → 25.3×、`mandelbrot` 30.5× → 24.0×，无回退。GC 仍非瓶颈（`mark-sweep` 与 `off` 基本同级）。
- 结论：解释器落点从「低于 Python 约 7 倍」推进到「高于 Python 约 2 倍、C 约 28 倍」，已跨过 Python 同档；下一步可继续压缩 VM 分派开销、减少 `Safepoint`/根登记频率，或将剩余 VM 回退面（字符串插值、闭包、`match`、数组/元组字面量）纳入字节码。
<!-- BASELINE_END -->
