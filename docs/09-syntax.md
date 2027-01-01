# 09 · 语法样貌 v0（已冻结的写法）

> 状态：**v0 语法已定，可执行验证**。规范文法见 [`grammar/linxira.ebnf`](../grammar/linxira.ebnf)；全部示例由 `compiler/crates/linx-syntax` 的 parser 解析通过（`cargo test`），并可通过 `linx parse` / `linx check` 验证。
>
> 目的：先把"代码长什么样"定死，再讨论语言名字（命名见 [05-open-questions.md](05-open-questions.md) Q11）。`.lin` 与 `.linx` 共用**同一份词法与文法**；扩展名与 `@tier` 只决定"检查什么、允许什么"，不改变语法。
>
> **方向收敛（RFC 0006 / 0007）**：**Go 写法是 `.linx`（带 GC）与 `.lin`（无 GC）双档共享的唯一书写风格**（唯一推荐写法见 [docs/12-go-leaning-template.md](12-go-leaning-template.md)）；Go 作为表面语法子集方向已定（[RFC 0007](../rfcs/0007-go-core-subset.md)，accepted、未实现，按 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md) 的 P1–P6 分阶段推进）；暂不扩张 `.lin` 的借用、生命周期与认证检查；`@tier(proved)` 与证明语法冻结归档（保留对照文件，不扩张、不作主线验收）；禁止 AST 宏、自定义运算符、多套等价写法与项目级 DSL（[docs/13](13-anti-dialect.md)）。`@safe` 与 `unsafe[pre:, post:]` 的当前执法边界见 §3、§4 中的 `[待确认决策]` 标注，未实现项不得视为已认证。

## 1. 一眼看懂

Go 写法（双档通用；完整可运行模板见 `examples/templates/go_app.linx`（`.linx`）与 `examples/templates/go_core.lin`（`.lin`））：

```lin
// .linx 或 .lin —— 同一套 Go 写法
module hello

fn main() {
    let who = "world"
    var count = 0
    for x in [1, 2, 3] {
        count += x
    }
    println("hello, {who}; sum = {count}")
}
```

可选底层档与冻结归档（**非默认路径，本阶段不扩张其检查复杂度**）：

```lin
// .lin：无 GC 档，默认 @tier(checked) —— 受控 unsafe 封装
// [待确认决策] 当前 @safe 仅检查 E-SAFE-ONLY-LIN；此处不写 @safe，
// 与 README 示例一致，避免与 RFC 0001 §4「@safe 模块不含 unsafe」冲突。
module buffer @tier(checked)

pub struct Buffer {
    data: Vec<u8>,
    len: usize,
}

impl Buffer {
    pub fn len(&self) -> usize {
        return self.len
    }

    pub unsafe[pre: idx < self.len, post: result == self.data[idx]]
    fn get_unchecked(&self, idx: usize) -> &u8 {
        return &self.data[idx]
    }
}
```

```lin
// .lin + @tier(proved) —— 数学严谨模式（Verus 路线；冻结归档，仅作历史对照）
module insert_sort @tier(proved)

spec fn sorted(xs: Seq<i32>) -> Prop {
    forall |i: int, j: int| 0 <= i && i < j && j < xs.len() => xs[i] <= xs[j]
}

fn insert_sort(xs: Vec<i32>) -> Vec<i32>
    requires xs.len() <= 1_000_000
    ensures  sorted(result.to_seq())
{
    // ...
}
```

完整巡览：`examples/tour/base.linx`、`examples/tour/checked.lin`、`examples/tour/proved.lin`。

## 2. 词法

| 项目 | 写法 |
|---|---|
| 注释 | `//` 行注释；`///` 文档注释；`/* ... */` 可嵌套块注释 |
| 标识符 | `[A-Za-z_][A-Za-z0-9_]*`；`_` 单独出现是通配模式 |
| 生命周期 | `'a`、`'r`、`'static`（与字符字面量 `'a'` 按"闭引号是否存在"区分） |
| 整数 | `42`、`1_000_000`、`0xff`、`0b1010`、`0o777`，可加后缀 `i8..i128/isize/u8..u128/usize`（如 `0u8`） |
| 浮点 | `1.0`、`1.5e9`，可加 `f32`/`f64`；`0..n` 里的 `..` 不会被当作小数点 |
| 布尔 / 字符 | `true`、`false`；`'x'`、`'\n'` |
| 字符串 | `"..."`，支持 `\n` `\t` `\r` `\0` `\\` `\"` `\'` 转义、`{expr}` 插值与 `{expr:?}`、`{expr:x}` 等格式说明、`{{`/`}}` 转义；插值表达式内可嵌套字符串字面量（写作 `\"...\"`） |
| 分隔 | **不写分号**：语句以换行或 `;` 分隔（`;` 可省略，仅作显式分隔符）；列表尾逗号可选 |

保留字：

```
as break const continue else enum extern false fn for ghost if impl import in
lemma let loop match module mut pre post proof pub requires ensures invariant decreases
return self Self spec spawn scope static struct trait true type unsafe var while
forall exists
```

上下文关键字（只在特定位置生效，不是保留字）：`result`（`ensures` 里的返回值）、`admit / assert / apply / have / by`（`proof` 块内）、`safe / tier / discipline / inline / repr / export_c`（属性名）。

## 3. 文件、模块头、导入

```lin
module <名字> [@tier(...)] [@safe]
import "relative/path/mod.lin" [as alias]
import "std/seq.lin"
```

- 一个文件恰好一个模块；**模块名 = 文件名主干**；同目录不允许 `foo.lin` 与 `foo.linx` 并存。
- **模块属性只写在 `module` 同一行**；换行后的 `@...` 属于下一个条目。
- 属性统一为 `@name` 或 `@name(args)`：
  - 模块头：`@tier(base|checked|proved)`、`@tier(checked, discipline = region)`、`@safe`；
  - 条目：`@inline`、`@repr(C)`、`@export_c("symbol")`、`@admit`。
- `import` 路径**必须带扩展名**；标准库写作 `"std/..."`（如 `"std/seq.lin"`）；裸模块名导入报 `E-IMPORT-NO-EXT`。
- 默认值与合法性（由 `linx check` 强制执行，规则见 RFC 0001–0003）：

| 文件 | 默认 `@tier` | 可写 tier | 纪律 | `@safe` |
|---|---|---|---|---|
| `.linx` | `base` | `base` / `checked` / `proved` | `trace`（隐含，禁止写 `discipline`） | 禁止 |
| `.lin` | `checked` | `checked` / `proved`（`base` → `E-TIER-BASE-NOGC`） | `owned`（默认）/ `region` | 允许 |

- `.lin` 导入 `.linx` → `E-UPWARD-IMPORT`；`.linx` 导入 `.lin` 合法。
- `@safe` 当前仅由 `E-SAFE-ONLY-LIN` 强制「只能写在 `.lin`」；未检查「零 `unsafe` / 依赖闭包」，也不生成 `.lini safe: true`。`[待确认决策]` 纯安全与受控 unsafe 可信封装的拆分（RFC 0006）。
- 同目录不得同时存在 `foo.lin` 与 `foo.linx` 为规范要求，当前 `linx check` 未强制检查。

## 4. 条目（顶层声明）

修饰符顺序固定：**属性 → `pub` → `unsafe[契约]` → `fn`**。

```lin
// 普通函数（.linx 示例）
pub fn describe(num: i64, den: i64) -> string { ... }

// 泛型函数 + 约束
fn largest<T: Ord>(items: &[T]) -> Option<&T> { ... }

// 带契约的 unsafe 函数：没有裸 unsafe
pub unsafe[pre: idx < self.len, post: result == self.data[idx]]
fn get_unchecked(&self, idx: usize) -> &u8 { ... }

// 结构体 / 枚举 / trait / impl
pub struct Point { pub x: i64, pub y: i64 }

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
    fn area(&self) -> i64 { return 0 }
    fn name(&self) -> string { return "shape" }
}

impl<T> Boxed<T> {
    pub fn new(value: T) -> Boxed<T> { return Boxed { value } }
}

// 类型别名 / 常量 / 静态量
type Pair = (i64, i64)
const MAX_ITEMS: usize = 1024
static GREETING: string = "hello"

// 外部 C 边界：条目换行分隔，不写分号；契约必写
extern "C" {
    unsafe[pre: n > 0, post: valid(result, n)]
    fn malloc(n: usize) -> *mut u8

    unsafe[pre: valid(p), post: true]
    fn free(p: *mut u8)
}

// 规格与证明（proved 层；冻结归档，仅作历史对照）
pub spec fn sorted(xs: Seq<i32>) -> Prop { ... }

pub lemma add_comm(a: int, b: int)
    ensures a + b == b + a
{ }

fn find_max(xs: &[i32]) -> i32
    requires xs.len() >= 1
    ensures forall |i: int| 0 <= i && i < xs.len() => result >= xs[i]
{
    // ...
} proof {
    assert true
}
```

- 函数：`fn 名<泛型>(参数) -> 返回 { 函数体 } [proof { ... }]`；无返回值可省 `->`。
- 参数：`名: 类型`；可带 `ghost`（仅 proved 层有意义，运行时擦除）。方法接收者：`self`、`&self`、`&mut self`、`&'a self`、`&'a mut self`、`mut self`。
- 泛型：`<T: Bound + Bound2>`、`<'a, T>`；`trait` 可写父约束 `trait A: B + C`。
- 规格子句：`requires` / `ensures` / `invariant` / `decreases`，写在签名后或 `while` 条件后，每个子句一个表达式。
- `unsafe[pre: P, post: Q]` 两子句可只写其一。**当前实现仅解析并保存契约 AST**，`check`/`run`/`build` 不执行 `pre`/`post` 静态检查或运行期断言，`linx audit` 未实现，因此不宣称空契约会被标红或计入信任账本。`[待确认决策]` 是否恢复调试断言与审计（RFC 0006）。
- 效果行（可选）：返回类型后写 `! io` / `! E`，效果多态用 `+` 连接（如 `! E + alloc`）。`.lin` 的效果行永远不含 `gc`（结构性保证）。
- 函数体是块；块的值是最后一个不带 `return` 的尾表达式，也可显式 `return`。

## 5. 语句

```lin
let x = 1               // 不可变绑定
var y: i64 = 0          // 可变绑定
z := 2                  // var z = 2 的简写
y += z                  // 复合赋值：= += -= *= /= %= &= |= ^= <<= >>=

if cond { ... } else if other { ... } else { ... }
if let Some(v) = maybe { ... } else { ... }

match value {
    0 => "zero",
    n if n % 2 == 0 => "even",
    Shape::Circle(r) => "circle {r}",
    Shape::Rect { w, h } => "rect {w}x{h}",
    _ => "other",
}

for x in xs { ... }                     // 迭代
for i in 0..n { ... }                   // 范围迭代
for i := 0; i < n; i += 1 { ... }       // C 风格三段式

while cond invariant P decreases d {    // 循环（可带规格子句）
    ...
}
while let Some(x) = iter.next() {      // 模式匹配循环：不匹配即退出
    ...
}
loop {                                 // 无限循环，靠 break 退出
    if done { break }
}

scope { spawn worker(1, ch) }           // 结构化并发
```

- **可变绑定只有 `var`，没有 `let mut`**（`&mut` 只用于借用类型/表达式）。
- 块是表达式；`if` / `if let` / `match` / `loop` 是表达式；`while` / `while let` / `for` 只在语句位置。
- `loop { ... }` 反复执行块直到 `break`（`continue` 跳过本轮）；当前 `break` 不携带值（`break expr`、循环标签留待后续）。
- `?` 是后缀表达式，只做值传播。
- 语句末尾的 `;` 可写可不写；同一行多语句用 `;` 分隔。

## 6. 表达式

优先级从低到高：

```
=>  <=>  ..  ..=     （蕴含、等价、范围）
||
&&
==  !=  <  <=  >  >=
|
^
&
<<  >>
+  -
*  /  %
as 类型
一元：!  -  &  &mut  *
后缀：f(...)   x.m(...)   x.field   x.0   x[i]   x?
```

要点：

- **路径**：`codec::encode_ratio`、`Self::new`；跨模块枚举变体写作 `mod::Enum::Variant`（构造与模式均支持）；泛型实参用 turbofish：`Chan::<i64>::new(16)`（`let ch: Chan<i64> = Chan::new(16)` 更常见）。
- **字面量**：数组 `[1, 2, 3]`、重复 `[0u8; 32]`；元组 `(a, b)`、单元 `()`；结构体字面量 `Point { x: 1, y: 2 }` 或字段简写 `Point { x, y }`。
- **范围**：`0..n`（左闭右开）、`a..=b`（闭区间）；用于 `for` 与切片 `buf[0..n]`。**不支持开放范围** `a..` / `..b`（v0 限制）。
- **闭包**：`|x: i64| x * 2`、`|| 42`；参数类型可省略由上下文推断。
- **量词**（spec/契约位置）：`forall |i: int, j: int| expr`、`exists |d: int| expr`；蕴含用 `=>`，等价用 `<=>`。
- **并发**：`scope { ... }` 块内可 `spawn expr`；`Chan<T>` 提供 `send/close`，`for v in ch` 消费。
- **unsafe 块**：`unsafe[pre: P] { ... }`（必须带契约；无裸 `unsafe { }`）。
- **字符串插值**：`"ratio {num}/{den} = {bytes:?}"`；`{...}` 内允许表达式（如 `{buf[0..n]}`），字符串字面量在插值内写作 `\"...\"`（运行时先还原外层转义再解析表达式）。字符串支持 `len/is_empty/trim/trim_start/trim_end/to_lowercase/to_uppercase/split/split_whitespace/lines/chars/as_bytes/find/replace/slice/char_at/contains/starts_with/ends_with/repeat/parse_i64/parse_f64/to_string`。
- **序列（数组 / Vec）内建方法**：`len/capacity/is_empty/push/pop/first/last/get/contains/clone/to_vec/join/sort/reverse/clear/copy_from_slice/insert/remove/swap/truncate/resize/extend/fill`。
- **浮点方法与数值内建**：`f64` 支持 `abs/sqrt/floor/ceil/round/trunc/fract/signum/sin/cos/tan/asin/acos/atan/atan2/exp/ln/log2/log10/pow/min/max/hypot/is_nan/is_infinite/is_finite/to_string`；全局内建 `abs/sqrt/floor/ceil/round/trunc/min/max`（`abs` 保持参数类型，其余返回 `f64`）。`as` 数值转换：整数宽窄按截断/符号扩展、整数↔浮点、浮点→整数向零截断并饱和（对齐 Rust `as`）。完整示例见 `examples/float_math.linx`。
- **映射与集合（`Map<K, V>` / `Set<T>`）**：`Map::new()` / `Set::new()` 构造，插入有序。`Map` 内建方法：`insert(key, value)`（键已存在则覆盖）、`get(key)` → `Option<V>`、`remove(key)`、`contains(key)` / `contains_key(key)` → `bool`、`len`、`is_empty`、`clear`、`keys` → `Vec<K>`、`values` → `Vec<V>`；`Set` 内建方法：`insert(value)`（自动去重）、`contains(value)` → `bool`、`remove(value)`、`len`、`is_empty`、`clear`、`to_vec` → `Vec<T>`。键/元素按值相等比较（`i64`、`string`、`bool`、`char` 及组合类型均可）。完整示例见 `examples/map_set.linx`。
- **结构体字面量限制**：`if` / `while` / `match` / `for` 的条件位置禁止把 `{` 解析为结构体字面量（与 Rust 相同；`if cond { ... }` 里的 `{` 一定是块）。
- **空参数调用与具名参数**：不支持具名实参。`Chan::new(16)` 而不是 `Chan::new(cap = 16)`。

## 7. 类型

| 类别 | 写法 |
|---|---|
| 整数 / 浮点 / 布尔 / 字符 / 单元 | `i8 i16 i32 i64 i128 isize`、`u8 u16 u32 u64 u128 usize`、`f32 f64`、`bool`、`char`、`()` |
| 字符串与集合（内建名义类型） | `string`、`Vec<T>`、`Option<T>`、`Result<T, E>`、`Chan<T>` |
| 引用 / 指针 | `&T`、`&mut T`、`&'a T`、`&'a mut T`、`&[T]`、`&mut [T]`、`*const T`、`*mut T`（裸指针仅 checked/proved 的 unsafe 能力内合法） |
| 数组 / 切片 / 元组 | `[T; N]`、`[T]`（仅作切片/引用目标）、`(A, B)` |
| 函数类型 | `fn(A, B) -> C`、`fn(A) -> B ! E` |
| 永不返回 | `!` |
| 规格专用（仅 spec/契约/ghost） | `int`（数学整数）、`Seq<T>`、`Prop` |
| 泛型 / 路径 | `Name<A, B>`、`module::Name<T>`、`Self` |

- 裸指针只在 `unsafe[...]` 契约/函数体/块内出现；FFI 边界类型必须满足 `@repr(C)` 白名单（RFC 0002）。
- lifetimes 默认省略并推断；需要时才写 `'a`，如 `fn first<'a, T>(xs: &'a [T]) -> Option<&'a T>`。

## 8. 模式

`_`、绑定名、字面量（含负数）、元组 `(a, b)`、变体 `Some(v)` / `Ok(v)` / `Shape::Circle(r)` / `mod::Shape::Circle(r)`、结构体 `Packet { id, payload: _ }`。`match` 分支可带守卫 `n if n % 2 == 0 => ...`；v0 不支持或模式 `A | B`、`mut` 模式与 `@` 绑定。

## 9. 与早期草案相比锁定的写法

| 早期草案 | v0 定稿 | 原因 |
|---|---|---|
| `module codec safe` | `module codec @safe` | 属性统一 `@name` |
| `@[inline]`、`@[repr(C)]`、`@[export_c("x")]` | `@inline`、`@repr(C)`、`@export_c("x")` | 同上，去掉方括号 |
| `unsafe[...] pub fn f` 与 `pub unsafe[...] fn f` 混用 | 只允许 `pub unsafe[...] fn f` | 修饰符顺序固定 |
| `let mut out` + `var i` 混用 | 只用 `let`（不可变）/ `var`（可变）/ `x := e` | 一种可变绑定写法 |
| 文档称"无独立 `while` 关键字"，示例却用 `while` | 支持 `while cond ... { }`（可带 `invariant`/`decreases`），另有 for-in 与 C 风格 `for` | 语法与规则一致；`while` 是带规格循环的自然形式 |
| `import logic.seq`（裸名导入） | `import "std/seq.lin"`，所有 import 带扩展名 | 与 RFC 0002 一致 |
| `Chan<int>::new(cap = 16)` | `let ch: Chan<i64> = Chan::new(16)`（turbofish 可用） | 去掉具名参数；`int` 仅用于规格 |
| `extern` 条目带 `;` | 换行分隔，不写分号 | 语言无分号 |
| 示例用 `...` 占位 | 全部替换为可解析代码（空 `proof {}` / 注释说明） | 示例必须能被 parser 验证 |
| 示例文件名 `base_*.linx` 等，模块名与文件主干不一致 | `examples/hello.linx`、`ringbuf.linx`、`buffer.lin`、`insert_sort.lin`、`tour/{base,checked,proved}` | 执行"模块名 = 文件主干"规则 |

## 10. 语法相关的未决问题（不阻塞 v0）

- 循环标签与 `break expr`（带值跳出循环）、或模式 `A | B`、`mut` 绑定模式、切片模式 `[a, b]`、`..rest`。
- 开放范围 `a..`、`..b`、`..=b`。
- 具名/默认参数是否作为可选语法（当前明确不支持）。
- `where` 子句、关联类型（`trait Iter { type Item }`）、`dyn Trait` / `impl Trait`。
- 效果行在表面语法的必写程度（当前可省略；`.lini` 中完整记录）。
- 宏/元编程（当前语法没有宏；`println` 是普通函数；RFC 0006 明确禁止可改写语法的 AST 宏与 DSL 方言化）。
- 结构体字面量中的 `..base`（函数式更新）。
- Unicode 转义（`\u{...}`）与原始字符串字面量（当前支持常用 ASCII 转义与嵌套插值字符串）。
