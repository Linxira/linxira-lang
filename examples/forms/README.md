# 双档基本语言形式（`forms/`）

同一套基本语言特性在**两个档位**各写一遍，成对验证：

- `gc/fNN_*.linx`：`.linx` 有 GC 档，默认 `@tier(base)`，在托管堆 + mark-sweep 上运行；
- `nogc/fNN_*.lin`：`.lin` 无 GC 档，默认 `@tier(checked)`，运行固定关闭回收（`--gc=off`），并在 `linx check` 时接受最小所有权/借用检查。

每对文件除模块头属性（部分 `.lin` 文件写 `@safe` 或 `@tier(checked)`，其余省略）与注释外**程序一致、输出一致**；`cargo test` 会成对运行并断言输出相同（`linx-eval/tests/forms.rs`）。

| 对 | 覆盖的基本形式 |
|---|---|
| `f01_values` | `let`/`var`、遮蔽、`const`/`static`/`type` 别名、整数/浮点/布尔/字符、位运算、比较/逻辑、`as` 转换、元组模式 |
| `f02_control` | `if`/`else if`/`else`、`while`、`for-in` 范围与数组、C 风格 `for`、`break`/`continue`、无限循环 |
| `f03_functions` | 函数、尾表达式返回、递归、互递归、参数与返回值 |
| `f04_structs_enums` | `struct`、字段简写构造、关联函数、`&self`/`&mut self` 方法、`enum` 三种变体、`match` + 守卫、`if let` |
| `f05_collections_strings` | 数组字面量/重复/索引/切片/赋值、`Vec` 构造与 `push/sort/pop/first/contains`、字符串插值、`trim/split/join/大小写/contains/starts_with/ends_with/repeat/parse_i64` |
| `f06_generics_closures` | 泛型函数、泛型结构体 + 泛型 `impl`、关联函数、闭包（捕获、零参）、闭包作参数、函数类型 |
| `f07_option_result` | `Option`/`Result` 构造与模式、`?` 传播、`is_some/is_none/is_ok/is_err/unwrap_or`、`for` 迭代 `Option` |
| `f08_refs_slices` | `&T`/`&mut T`/`&[T]`、切片索引与就地写入、生命周期 `'a`、`unsafe[pre:, post:]` 块 |
| `f09_traits` | `trait` 声明、为多个类型 `impl Trait for Type`、按接收者类型分派方法 |
| `f10_patterns` | 枚举/字面量/元组/结构体模式、`match` 守卫、解构 `let`、元组数组 |
| `f11_control_ext` | `loop` + `break`/`continue`、`while let` 解构 `Option`、字符串转义与 `find/slice/replace/char_at/chars/lines/split_whitespace/trim_start/trim_end`、序列 `get/insert/remove/swap/truncate/resize/extend/fill` |

## 运行

```bash
cd compiler
cargo run -- run ../examples/forms/gc/f05_collections_strings.linx
cargo run -- run --gc-stats ../examples/forms/nogc/f05_collections_strings.lin   # policy=off
cargo run -- run ../examples/forms/gc/f11_control_ext.linx
cargo test --test forms   # 成对运行 11 对并比对期望输出
```

## 边界

- `.lin` 目前执行的是**基本语言子集**：`linx check` 做规则 + 类型检查（含跨模块签名解析）+ 最小所有权/借用检查（移动/借用冲突/可变性/循环内移动、NLL 近似最后使用点释放、结构体字段级部分移动、生命周期参数声明/绑定检查与返回借用逃逸/来源传播；不做完整区域约束求解）；`.lin` 运行固定 `--gc=off`，`--gc=mark-sweep`/`--gc=generational` 会被 `E-RUN-GC-POLICY` 拒绝。
- `loop` 暂不支持 `break expr` 与循环标签；模式暂不支持或模式 `A | B` 与 `@` 绑定；字符串插值内嵌格式说明已支持、Unicode `\u{}` 转义待补。
- `proved` 最小 LIA 验证已落地 `linx verify`（`examples/proved_arith.lin` 全部义务已证明）；`tour/proved.lin`、`insert_sort.lin`、`mixed/math_core.lin` 的量词/序列/规格函数仍报 `E-PROVE-UNSUPPORTED`，不伪装为已证明。
