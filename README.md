# Linxira（工作名，未最终确定）— 一门"双档、保障可调"的现代编程语言

> 工作名 **Linxira**；核心演算 **LinxCore**；命令行暂用 `linx`。名字未最终确定（Q11），机制先定。
>
> 一套语法、一个核心 IR，覆盖从"Go 一样简洁"到"Lean 一样可做数学证明"的谱系；**文件扩展名编码生命周期**；**双档单向依赖**；**工具链即语言的一部分**（LSP 同期交付、尽早自举、`.lin` 可进内核/裸机）。

## 三个关键设计

1. **扩展名编码生命周期（档位）**：`.linx` = GC 档（带 GC，调用方/编排层）；`.lin` = 无 GC 档（无运行时，被调用方/内核层）。
2. **模块头编码保障层级**：`@tier(base | checked | proved)`；非法组合由编译器拒绝（`.lin` 不能是 `base`）。
3. **双档单向依赖**：`.linx` 可 `import` `.lin`；`.lin` **永不** `import` `.linx`（`E-UPWARD-IMPORT`）。共享类型系统、单一 ABI、跨档值只走"过境三选一"：

| 过境方式 | 形式 | 规则 |
|---|---|---|
| ① copy | `Copy` 类型 | 平凡复制 |
| ② move | `owned` 仿射值 | 所有权转移；GC 对象不可直接 move，须先 `to_owned()` |
| ③ borrow view | `&'a T` / `&'a mut T` / `&'a [T]` | 零拷贝；`'a` 在 `.lin` 签名声明；`.lin` 不得存储超过 `'a` |

## 扩展名 × 层级 × 画像

| 扩展名 | 档位 | 默认层级 | 可写层级 | 纪律 | 画像 |
|---|---|---|---|---|---|
| `.linx` | GC 档，调用方 | `base` | `base` · `checked` · `proved` | `trace`（隐含） | **Go 态**（默认）、加固 Go 态、Dafny 态 |
| `.lin` | 无 GC 档，被调用方 | `checked` | `checked` · `proved`（写 `base` 报错） | `owned`（默认）· `region` | **Rust 态**（默认）、**Lean / Verus 态** |

```lin
// app.linx —— GC 档，默认 base
module app
import "report.linx"
fn main() { println(report::describe(6, 8)) }
```

```lin
// report.linx —— GC 档；可导入 .lin（单向）
module report
import "codec.lin"
pub fn describe(num: i64, den: i64) -> string {
    match codec::encode_ratio(num, den) { Ok(b) => return "{b:?}", Err(e) => return "{e}" }
}
```

```lin
// codec.lin —— 无 GC 档，默认 checked；safe 可传递认证；不可导入 .linx
module codec safe
import "math_core.lin"
pub fn encode_ratio(num: i64, den: i64) -> Result<Vec<u8>, string> { ... }
```

```lin
// math_core.lin —— 无 GC 档 + @tier(proved)
module math_core @tier(proved)
pub fn gcd(a: i64, b: i64) -> i64
    requires a > 0 && b > 0
    ensures  gcd_rel(a, b, result)
{ ... }
```

硬规则（见 [RFC 0002](rfcs/0002-extension-lifecycle.md)、[RFC 0003](rfcs/0003-two-tier-architecture.md)）：

- 导入必须带扩展名；模块名 = 文件名主干；每文件一个模块；同目录不允许同名 `.lin`/`.linx`。
- `.lin` 写 `@tier(base)` 报错；`.lin` 导入 `.linx` 报错；模块头 `effect gc` 已取消；`safe` 只允许 `.lin`。
- `.lin` 的依赖闭包只含 `.lin`，因此永远不链接 GC 运行时；构建图含 `.linx` 才链接 GC 运行时；`linx build --no-gc` 遇到 `.linx` 直接失败。
- `.linx` 与 `.lin` 共享类型系统与单一 ABI（直接调用、无胶水/封送）；基线 GC 非移动，保证借用视图地址稳定。

## 保障与信任

- **同一标注，三种含义**：`unsafe[pre: idx < self.len, post: result == self.data[idx]]` 在 base/checked 是调试断言或假定，在 proved 是证明义务；不存在裸 `unsafe`。
- **safe 模块传递认证**：`module m safe` 通过校验后 `.lini` 写入 `safe: true` 与依赖哈希。
- **信任账本**：`linx audit --trust` 列出空契约 unsafe、`admit`、未验证的 proved 契约、FFI、内核/求解器版本。

## 工具链、自举、内核档

- **LSP 同期交付**：`linx lsp` 与 CLI/CI 共用同一查询引擎（容错解析、salsa 风格增量、快照、取消），从 M1 起有诊断/跳转/hover（hover 显示生效层级及其来源）；规则错误码对应 quick fix；proved 层有义务视图（[docs/07-tooling-lsp.md](docs/07-tooling-lsp.md)）。
- **尽早自举**：Stage 0 宿主（Rust）→ Stage 1 用冻结的 **Bootstrap 子集**重写前端（M3）→ Stage 2 固定点（M4，`linx self-check`）。编译器用 `.linx`（base，GC）写，运行时用 `.lin`（checked）写——双档与单向依赖在自己的实现里被使用。
- **内核档**：`.lin` + 只用 `core`（+ 可选 `alloc`）+ 无 GC/无运行时/无 libc/无第三方包 + `--target=*-none` + `--panic=abort` + 显式分配器能力；产物自包含是硬目标。诚实说明差距：`core` 审计、稳定 ABI 承诺、后端裸机支持与社区流程需要长期工作（[docs/08-bootstrap-and-kernel.md](docs/08-bootstrap-and-kernel.md)）。

## 文档地图

| 文档 | 内容 |
|---|---|
| [docs/00-vision.md](docs/00-vision.md) | 愿景、七条原则、非目标、可检验的成功判据、命名 |
| [docs/01-research-landscape.md](docs/01-research-landscape.md) | 先例：可切换内存管理、safe/unsafe、验证、效果系统、编译速度、渐进验证、互操作、双档/IDE/自举/内核 |
| [docs/02-language-design.md](docs/02-language-design.md) | 双档、扩展名、层级细节、契约、并发、语法、效果、接口、命令 |
| [docs/03-core-ir.md](docs/03-core-ir.md) | LinxCore 核心演算、三层共用核心、编译管线、形式化计划、可信基 |
| [docs/04-roadmap.md](docs/04-roadmap.md) | 路线图 M0–M5（含 LSP、自举、内核档）、实验度量、风险 |
| [docs/05-open-questions.md](docs/05-open-questions.md) | 开放问题 Q1–Q13 |
| [docs/06-interop.md](docs/06-interop.md) | 多语言组合：C ABI 基线、Wasm 目标、边界契约、渐进采用、操作方式 |
| [docs/07-tooling-lsp.md](docs/07-tooling-lsp.md) | LSP 架构、查询图、功能矩阵、quick fix、证明层集成、性能预算 |
| [docs/08-bootstrap-and-kernel.md](docs/08-bootstrap-and-kernel.md) | 三阶段自举、B 子集、内核档硬指标、Linux 内核路径与差距清单 |
| [rfcs/0001-rigor-tiers.md](rfcs/0001-rigor-tiers.md) | 层级、契约、safe 模块、信任账本 |
| [rfcs/0002-extension-lifecycle.md](rfcs/0002-extension-lifecycle.md) | 扩展名与默认层级、导入带扩展名、构建链接、FFI |
| [rfcs/0003-two-tier-architecture.md](rfcs/0003-two-tier-architecture.md) | **双档单向依赖、共享类型系统、单一 ABI、过境三选一** |
| [examples/](examples/) | `.linx`/`.lin` 分层、`mixed/`（单向依赖）、`interop/`（C ABI） |

## 当前状态

**M0：调研与设计。** 已完成 00–08 文档、RFC 0001–0003、设计样例；编译器尚未实现。

## 下一步

- 最小规则检查（扩展名/模块名/`@tier`/import 方向/`effect gc` 拒绝）+ `linx lsp` 最小版
- B 子集写成 RFC 0004 并冻结；搭建 `compiler/` Rust workspace（`linx-syntax`、`linx-db`、`linx-engine`、`linx-core`、`linx-runtime`、`linx-lsp`、`linx-cli`）
- 详见 roadmap 「立项后第一周建议」
