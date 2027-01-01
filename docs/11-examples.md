# 官方示例导读（上篇）

> 面向第一次读本仓库示例的人：不再只给目录表，而是按**学习顺序**把最值得先看的几个示例讲清楚——每篇给出**定位、关键源码、怎么运行、实测输出、读的时候看什么**。
> 所有代码片段与 `examples/` 下文件一致，输出为仓库当前版本实测。
> 下篇预告见文末。

## 怎么读

- **先记住**：`.linx` = GC 档（调用方/胶水层，默认 `base` 层级）；`.lin` = 无 GC 档（被调用方/内核层，默认 `checked` 层级）；**两档日常都写同一套 Go 写法**（[docs/12](12-go-leaning-template.md)），不再把 `.lin` 当作 Rust 式签名风格；层级只决定检查强度：`base` → `checked` → `proved`（**已冻结归档，仅作历史对照，不作主线验收标准**）。
- **规则**：`.linx` 可以 `import` `.lin`，`.lin` 永远不能 `import` `.linx`；`import` 路径必须带扩展名。
- **运行方式**：
  - 已构建 `linx`（`compiler/target/release/linx.exe`）时，直接 `linx run examples/hello.linx`；
  - 还没构建时，在 `compiler/` 下用 `cargo run -- run ../examples/hello.linx`（等价）；
  - 只做检查（规则 + 类型 + `.lin` 借用检查）用 `linx check <文件>`，加 `--format=json` 得到机器可读诊断。

---

## 第 1 站：`examples/hello.linx` —— 五分钟看完一门语言的手感

**定位**：最小完整程序，Go 写法示例，`.linx` 默认 `base`，无生命周期/所有权标注。

```lin
// Go 写法示例：.linx 扩展名 = 带 GC；未写 @tier 时默认 base。
// 目标：无任何生命周期/所有权标注，读起来像 Go。
module hello

fn divide(a: i64, b: i64) -> Result<i64, string> {
    if b == 0 {
        return Err("division by zero")
    }
    return Ok(a / b)
}

fn main() {
    let who = "world"
    println("hello, {who}")

    // let 不可变；var 可变；x := e 是 var x = e 的简写
    let xs = [1, 2, 3, 4, 5]
    var sum = 0
    for x in xs {
        sum += x
    }
    println("sum = {sum}")

    // 错误处理：`?` 只做值传播
    match divide(10, 2) {
        Ok(v) => println("10 / 2 = {v}"),
        Err(e) => println("error: {e}"),
    }
}
```

**运行**：`linx run examples/hello.linx`

**实测输出**：

```text
hello, world
sum = 15
10 / 2 = 5
```

**看点**：

| 写法 | 含义 |
|---|---|
| `module hello` | 模块名必须等于文件名主干；一个文件一个模块 |
| `fn` / `main` | 顶层函数，`main` 是入口；`i64`、`string` 是内建类型 |
| `Result<i64, string>` | 显式错误返回：成功 `Ok(值)`，失败 `Err(原因)`；调用方必须 `match` 或 `?` |
| `let` / `var` | 默认不可变，需要修改才写 `var`（`x := e` 是 `var x = e` 的简写） |
| `"hello, {who}"` | 字符串插值，`{expr}` 求值嵌入，`{expr:?}` 调试格式 |
| `match` | 模式匹配，`Ok(v)` / `Err(e)` 解构负载并绑定变量 |

---

## 第 2 站：`examples/forms/` —— 同一程序的双档对照

**定位**：11 对 `.linx` / `.lin` 文件一一对应，用来证明"同一套基本语法，在两个档位上都能写、行为一致"。

- `gc/fNN_*.linx`：GC 档 `.linx`，默认 `@tier(base)`，在托管堆上运行；
- `nogc/fNN_*.lin`：无 GC 档 `.lin`，默认 `@tier(checked)`，`linx check` 会额外跑借用检查，运行固定 `--gc=off`；
- 每对除模块头（`@safe` / `@tier(checked)`）与注释外**程序完全相同**，`cargo test --test forms` 会成对运行并断言输出一致。

| 对 | 覆盖的基本形式 |
|---|---|
| `f01_values` | `let`/`var`、遮蔽、`const`/`static`/`type` 别名、整数/浮点/布尔/字符、位运算、比较/逻辑、`as` 转换、元组模式 |
| `f02_control` | `if`/`else if`/`else`、`while`、`for-in` 范围与数组、C 风格 `for`、`break`/`continue`、无限循环 |
| `f03_functions` | 函数、尾表达式返回、递归、互递归、参数与返回值 |
| `f04_structs_enums` | `struct`、字段简写构造、关联函数、`&self`/`&mut self` 方法、`enum` 三种变体、`match` + 守卫、`if let` |
| `f05_collections_strings` | 数组字面量/重复/索引/切片/赋值、`Vec` 构造与 `push/sort/pop/first/contains`、字符串插值与常用方法 |
| `f06_generics_closures` | 泛型函数、泛型结构体 + 泛型 `impl`、关联函数、闭包（捕获、零参）、函数类型 |
| `f07_option_result` | `Option`/`Result` 构造与模式、`?` 传播、`is_some/is_none/is_ok/is_err/unwrap_or`、`for` 迭代 `Option` |
| `f08_refs_slices` | `&T`/`&mut T`/`&[T]`、切片索引与就地写入、生命周期 `'a`、`unsafe[pre:, post:]` 块 |
| `f09_traits` | `trait` 声明、为多个类型 `impl Trait for Type`、按接收者类型分派方法 |
| `f10_patterns` | 枚举/字面量/元组/结构体模式、`match` 守卫、解构 `let`、元组数组 |
| `f11_control_ext` | `loop` + `break`/`continue`、`while let`、字符串转义与扩展方法、序列 `get/insert/remove/swap/...` |

### 2.1 展开一对：`f01_values`（值、绑定与运算符）

```lin
module f01_values

const LIMIT: i64 = 100
static NAME: string = "linxira"
type Score = i64

fn main() {
    let a: i64 = 7
    var b = 3
    b += 2

    let sum = a + b
    let prod = a * b
    let quot = prod / b
    let rem = prod % b
    let masked = (prod & 0x0f) as u8
    let shifted = 1 << 4
    let flag = a > b && b != 0 || false
    let neg = -a
    let ch = 'L'
    let pi = 3.5
    let half = pi / 2.0

    println("sum={sum} prod={prod} quot={quot} rem={rem} masked={masked} shifted={shifted} flag={flag} neg={neg}")
    println("ch={ch} half={half} limit={LIMIT} name={NAME}")

    let score: Score = 42
    println("score={score}")

    let (x, y) = (1, 2)
    println("tuple={x},{y}")

    let shadow = 1
    let shadow = shadow + 1
    println("shadow={shadow}")
}
```

**运行**（两个文件输出完全相同）：

```bash
linx run examples/forms/gc/f01_values.linx
linx run examples/forms/nogc/f01_values.lin
```

**实测输出**：

```text
sum=12 prod=35 quot=7 rem=0 masked=3 shifted=16 flag=true neg=-7
ch=L half=1.75 limit=100 name=linxira
score=42
tuple=1,2
shadow=2
```

**看点**：`type Score = i64` 是透明别名；`(prod & 0x0f) as u8` 必须显式转换；`true`/`false`、`&&`/`||` 是布尔运算；`let (x, y) = (1, 2)` 解构元组；同名 `let` 重新绑定即遮蔽（shadowing）。无 GC 版 `f01_values.lin` 的唯一区别是模块头 `module f01_values @safe`。

### 2.2 展开一对：`f05_collections_strings`（数组、Vec 与字符串）

```lin
module f05_collections_strings

fn main() {
    let fixed = [10, 20, 30, 40]
    var sum = 0
    for x in fixed {
        sum += x
    }
    let slice = fixed[1..3]
    var ssum = 0
    for x in slice {
        ssum += x
    }

    var zeros = [0; 3]
    zeros[1] = 7

    var v: Vec<i64> = Vec::new()
    v.push(5)
    v.push(1)
    v.push(9)
    v.push(3)
    v.sort()
    let popped = v.pop()

    let text = "  Linxira,Lang  "
    let trimmed = text.trim()
    let parts = "a,b,c".split(",")
    let joined = parts.join("-")
    let upper = "abc".to_uppercase()
    let lower = "ABC".to_lowercase()
    let has = "hello".contains("ell")
    let starts = "linxira".starts_with("lin")
    let ends = "linxira".ends_with("ra")
    let repeated = "ab".repeat(3)
    let parsed = "42".parse_i64().unwrap_or(0)
    let bad = "oops".parse_i64().unwrap_or(-1)

    println("sum={sum} ssum={ssum} zeros={zeros:?}")
    println("v={v:?} first={v.first().unwrap_or(0)} popped={popped.unwrap_or(0)} has3={v.contains(3)}")
    println("trim={trimmed} joined={joined} upper={upper} lower={lower}")
    println("has={has} starts={starts} ends={ends} rep={repeated} parsed={parsed} bad={bad}")
}
```

**运行**：`linx run examples/forms/gc/f05_collections_strings.linx`（或 `.lin` 版）

**实测输出**：

```text
sum=100 ssum=50 zeros=[0, 7, 0]
v=[1, 3, 5] first=1 popped=9 has3=true
trim=Linxira,Lang joined=a-b-c upper=ABC lower=abc
has=true starts=true ends=true rep=ababab parsed=42 bad=-1
```

**看点**：`[0; 3]` 是重复初始化；`fixed[1..3]` 是半开区间切片（元素 20、30）；`v.sort()` 之后 `pop()` 掉最大值；`parse_i64()` 返回 `Result`，用 `unwrap_or` 给出失败兜底；`{v:?}` 打印 `Vec` 的调试形式。

---

## 第 3 站：三种画像，各看一个文件

三种保障层级的完整语法巡览在 `examples/tour/`：

| 文件 | 画像 | 演示点 |
|---|---|---|
| `tour/base.linx` | `.linx` · `base` | struct/enum/trait/impl、泛型、match、`?`、闭包、`scope` + `spawn` + `Chan` |
| `tour/checked.lin` | `.lin` · `checked` | `@repr(C)`/`@inline`、`&self`/`&mut self`、`unsafe[pre:, post:]`、生命周期 `'a`、`extern "C"` |
| `tour/proved.lin` | `.lin` · `proved` | `spec fn`、`forall`/`exists`、`requires`/`ensures`、`ghost` 参数与局部、`lemma`、`proof` 块与 `admit` |

`tour/base.linx` 里一段 trait + 枚举 + 模式匹配值得先看：

```lin
enum Shape {
    Dot,
    Circle(i64),
    Rect { w: i64, h: i64 },
}

pub trait Area {
    fn area(&self) -> i64
    fn name(&self) -> string
}

impl Area for Shape {
    fn area(&self) -> i64 {
        return match self {
            Shape::Dot => 0,
            Shape::Circle(r) => 3 * r * r,
            Shape::Rect { w, h } => w * h,
        }
    }
    // ...
}
```

### 3.1 `checked` 画像：`examples/ownership.lin`

```lin
module ownership @safe

fn fill(xs: &mut [i64], v: i64) {
    var i = 0
    while i < xs.len() {
        xs[i] = v
        i += 1
    }
}

fn take(text: string) -> i64 {
    return text.len() as i64
}

fn borrow_len(text: &string) -> i64 {
    return text.len() as i64
}

fn main() {
    var data = [0, 0, 0]
    fill(&mut data, 7)
    println("data={data:?}")

    let s = "linxira"
    let n = borrow_len(&s)
    println("borrow={n}")
    // 移动：s 的所有权交给 take，此后不再使用 s
    let m = take(s)
    println("moved={m}")

    {
        let r = &mut data
        r[0] = 9
        println("scoped={r:?}")
    }
    // 块结束，借用已释放，可以继续修改 data
    data[1] = 8
    println("after={data:?}")
}
```

**运行**：`linx check examples/ownership.lin && linx run examples/ownership.lin`

**实测输出**：

```text
data=[7, 7, 7]
borrow=7
moved=7
scoped=[9, 7, 7]
after=[9, 8, 7]
```

**看点**：`take(s)` 把 `s` 移动进去，之后再写 `s` 会报 `E-MOVE-USE`；`&s` 是共享借用，`&mut data` 是可变借用，借用期间冲突会报 `E-BORROW-CONFLICT`；内层块 `{}` 结束时借用释放，所以最后一行又能改 `data[1]`。**`@safe` 的实际执法边界**：当前 `linx check` 仅检查 `.linx` 写 `@safe` 报 `E-SAFE-ONLY-LIN`，不检查「零 `unsafe` / 只依赖 `@safe` 模块」；`[待确认决策]` 拆分「纯安全（零 `unsafe`）」与「内部含受控 `unsafe` 的可信封装」（见 RFC 0006）。

`checked` 画像的另一面是 `unsafe` 的代价：`examples/buffer.lin` 与 `tour/checked.lin` 中，绕过边界的操作必须写成 `unsafe[pre: 条件, post: 结果]`（函数或块），没有裸 `unsafe { }`。注意 `examples/buffer.lin:3` 仍写 `@safe` 且含 `unsafe`，属于 RFC 0001 §4 与当前实现冲突的历史示例；`[待确认决策]` 之后再统一。当前 `pre`/`post` 仅解析保存，`check`/`run`/`build` 不执行静态检查或运行期断言。

### 3.2 `proved` 画像：`examples/proved_*.lin`（冻结归档，仅作历史对照）

> 方向收敛后 `@tier(proved)` 冻结出活跃主线：`linx verify` 与下列对照文件保留可运行，但不再扩张证明语法或作为主线验收标准（RFC 0006）。

```bash
linx verify examples/proved_arith.lin
linx verify examples/proved_quant.lin
linx verify examples/proved_loop.lin
```

**实测输出**（三个示例分别全部证明、零信任条目）：

```text
examples/proved_arith.lin: tier=proved proved=7 admitted=0 failed=0 unsupported=0
examples/proved_quant.lin: tier=proved proved=5 admitted=0 failed=0 unsupported=0
examples/proved_loop.lin:  tier=proved proved=8 admitted=0 failed=0 unsupported=0
```

**看点**：`proved` 的 `requires` / `ensures` / `assert` / `have` 是证明义务，`admit` 是唯一承认"未证明"的逃生口（计入 `admitted` 信任账本）。当前 `linx verify` 覆盖无量词线性整数算术（LIA）以及最小量词实例化/序列/循环不变式归纳，能证明的才报 `proved`，超出范围报 `E-PROVE-UNSUPPORTED`，不伪装成已证明。

---

## 第 4 站：`examples/mixed/` —— 双档混合工程怎么组织

**定位**：演示"`.linx` 只向下依赖 `.lin`"在真实工程结构中的样子。

```
app.linx ──▶ report.linx ──▶ codec.lin ──▶ math_core.lin
 (.linx)       (.linx)        (.lin)          (.lin)
  GC 档 ──────────────────────▶ 无 GC 档（单向；.lin 不可 import .linx）
```

| 文件 | 画像 | 职责 |
|---|---|---|
| `math_core.lin` | `.lin` · `proved` | 核心算法 `gcd`，带 `requires`/`ensures` 与 `proof` 块 |
| `codec.lin` | `.lin` · `checked` · `@safe` | 数据编码；返回 owned `Vec<u8>`，接收 `&mut [u8]` 借用视图 |
| `report.linx` | `.linx` · `base` | 胶水层；分别演示"move 过境"与"借用视图过境" |
| `app.linx` | `.linx` · `base` | 入口；导入 `.lin` 与 `.linx` |

**入口代码**：

```lin
module app

import "codec.lin"
import "report.linx"

fn main() {
    let pairs = [(6, 8), (10, 4), (7, 13)]
    for (n, d) in pairs {
        println(report::describe(n, d))       // move 过境
        println(report::describe_into(n, d))  // borrow view 过境
    }
}
```

**运行**：`linx run examples/mixed/app.linx`

**实测输出**：

```text
ratio 6/8 = [3, 4]
ratio = [0, 0, 0]
ratio 10/4 = [5, 2]
ratio = [0, 0, 0, 0]
ratio 7/13 = [7, 13]
ratio = [0, 0, 0, 0]
```

**两种跨档过境**（跨档只允许 copy / move / borrow view 三选一）：

- **move 过境**（`report::describe`）：`codec::encode_ratio` 返回 owned `Vec<u8>`，所有权整体交给 GC 档，由 GC 档负责释放；
- **borrow view 过境**（`report::describe_into`）：GC 档的 `var buf = [0u8; 32]` 以 `&mut [u8]` 零拷贝借给 `.lin` 的 `format_ratio`，借用仅限本次调用，调用后 GC 档读 `buf[0..n]`。
  - 注意当前解释器的已知边界：对切片视图的批量写入（`out[0..n].copy_from_slice(...)`、`v[1..3].fill(...)`）暂未回写到原数组，所以第二类实测输出全是 `[0, 0, 0]`；逐元素下标写入（`buf[i] = 5`）和 `&mut [i64]` 借用的逐元素写入（见 `ownership.lin` 的 `fill`）是正常的。该示例当前证明的是过境形式与类型/借用检查，不是字节拷贝结果。

**单向依赖的反面**：在 `codec.lin` 里写 `import "report.linx"` 会立刻得到 `E-UPWARD-IMPORT`：无 GC 档不能依赖 GC 档。想验证可以临时改一下 `linx check`，看完改回。

---

## 下篇预告（尚未编写）

- `examples/ringbuf.linx` 与 `examples/gc_stress.linx`：结构化并发（`scope`/`spawn`/有界 `Chan` 背压）与 GC 统计（`--gc-stats`、`--gc=generational`、`--gc=off`）
- `examples/proved_arith.lin` / `proved_quant.lin` / `proved_loop.lin`：逐条义务讲解
- `examples/interop/crc32.lin`：`extern "C"` 与 `@export_c` 的 FFI 边界
- `examples/std/seq.lin` 与 `insert_sort.lin`：标准库占位与排序规格
- `bootstrap/stage0/tiny_compiler.linx` 与 `bench/`：自举可行性试验与性能基线

> 想看某个示例优先被写进下篇，直接提；本篇之后会有 `docs/11-examples.md` 的续篇或扩写。
