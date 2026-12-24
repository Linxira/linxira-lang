# RFC 0002 · 扩展名驱动的生命周期与 GC 边界（兼：多语言互操作边界）

- **状态**：draft
- **日期**：2026-12-24
- **影响**：语法（文件/导入/模块头）/ 构建 / 接口文件 / 工具链 / FFI
- **关系**：修订 RFC 0001 的 §2、§3、§4、§7、§8（凡与本文冲突之处以本文为准）

## 动机

RFC 0001 把"内存纪律"和"保障层级"都放在模块头 `@tier(...)` 里。实际使用中这有两个问题：

1. **生命周期看不见**：一个 `.lan` 文件到底带不带 GC，要打开文件读模块头才知道；目录列表、CI、构建系统、代码审查都看不见。
2. **多语言组合不友好**：现代软件是多种语言组合；`.lin`（无 GC、无运行时）作为互操作内核、`.linx`（GC、胶水层）作为应用层，二者边界应当在文件系统层面就显式、可枚举、可策略化。

因此把**生命周期编码进扩展名**，模块头只保留**保障层级**：

| 信息 | 位置 |
|---|---|
| 内存纪律（有无 GC） | 扩展名：`.linx` = 带 GC；`.lin` = 无 GC |
| 保障层级（检查到哪一级） | 模块头 `@tier(...)`（可省略，有默认值） |

## 规范

### 1. 文件类型

- 源文件扩展名 MUST 为 `.lin` 或 `.linx`；其他扩展名（含无扩展名/`.lan` 等旧名）MUST 被拒绝并给出迁移提示。
- `.linx`：带 GC（`trace` 纪律，隐含、不可改）。
- `.lin`：无 GC；纪律默认 `owned`，MAY 在模块头写 `discipline = region`。
- 一个文件 MUST 恰好包含一个模块；模块名 MUST 等于文件名主干；模块名 MUST 为合法标识符。
- 同一目录下 MUST NOT 同时存在 `name.lin` 与 `name.linx`。

### 2. 模块头与默认层级

```
module_decl ::= "module" ident module_attr*
module_attr ::= "@tier" "(" tier ("," "discipline" "=" discipline)? ")"
              | "effect" "gc"
              | "safe"
tier        ::= "base" | "checked" | "proved"
discipline  ::= "owned" | "region"
```

| 文件 | `@tier` 缺省 | 允许的 tier | `discipline` | `safe` | `effect gc` |
|---|---|---|---|---|---|
| `.linx` | `base` | `base` / `checked` / `proved` | MUST NOT 出现 | MUST NOT 出现 | 隐含允许（GC 文件）；可省略 |
| `.lin` | `checked` | `checked` / `proved` | 可选，缺省 `owned`，仅 `region` 可写 | MAY | 仅当导入/调用 GC 代码时 MUST 声明 |

- `.lin` 写 `@tier(base)` MUST 报错（`error[E-TIER-BASE-NOGC]`）：无 GC 文件无法承载 `base` 的安全保证；修复建议为 `@tier(checked)`。
- `.linx` 写 `discipline = ...` MUST 报错（`error[E-DISC-SET-BY-EXT]`）。
- `.lin` 写 `safe` 但层级为 `base` 不可能发生（`base` 本身非法）。
- 层级缺省时，编译器 SHOULD 在 `linx check --explain` 中显示生效层级。

### 3. 合法性检查（扩展名 × 层级）

编译单元初始化时 MUST 执行下表检查，失败即中止：

| 扩展名 | 声明 tier | 结果 |
|---|---|---|
| `.linx` | 未写 / `base` / `checked` / `proved` | 通过 |
| `.lin` | 未写 / `checked` / `proved` | 通过 |
| `.lin` | `base` | 拒绝 `E-TIER-BASE-NOGC` |

### 4. 导入与 GC 边界

- 导入语法 MUST 显式带扩展名：`import "relative/path/mod.lin"` 或 `import "relative/path/mod.linx"`。裸模块名导入 MUST 被拒绝。
- 以下情形称为**跨 GC 边界**：`.lin` 模块（直接或经依赖）引用任何 `.linx` 模块的导出符号，或任何效果行含 `gc` 的符号。
- 跨 GC 边界的 `.lin` 模块 MUST 在模块头声明 `effect gc`；否则报错（`error[E-GC-BOUNDARY]`），诊断 MUST 指出跨边界的导入路径与建议添加的声明。
- 声明 `effect gc` 的 `.lin` 模块，其导出函数中实际含 `gc` 效果者 MUST 在 `.lini` 的效果行中标明；调用这些函数的 `.lin` 模块同样受本规则约束（效果传播）。
- `.linx` 导入 `.lin` MUST NOT 产生额外声明要求。
- `.linx` 导入 `.linx`、`.lin` 导入 `.lin`：无额外边界规则，按 RFC 0001 的层级规则处理。

### 5. 构建、链接与产物

- 编译单元 MUST 记录 `source: lin | linx` 到 `.lini`。
- 构建图内**不存在**任何 `.linx` 模块、也不存在任何 `effect gc` 的 `.lin` 模块时，产物 MUST NOT 依赖 GC 运行时；编译器 MUST NOT 隐式链接 GC 运行时。
- 构建图内存在 `.linx` 模块或 `effect gc` 的 `.lin` 模块时，产物 MUST 链接 GC 运行时（`--gc=<strategy>` 选择策略，缺省 `mark-sweep`）。
- `linx build --no-gc`：若构建图含 `gc` 效果（无论来自 `.linx` 还是 `effect gc` 的 `.lin`），MUST 失败并列出引入 `gc` 的模块与路径。
- `linx build --min-tier=T`：同 RFC 0001 §8。
- 扩展名是生命周期的唯一来源：**不存在**任何编译参数可以把 `.linx` 当作无 GC 文件编译，或把 `.lin` 当作 GC 文件编译。

### 6. 多语言互操作边界（FFI）

- 外部函数声明 MUST 位于 `extern "<abi>" { ... }` 块内（v1 仅 `"C"`），每个声明 MUST 带 `unsafe[pre:, post:]` 契约（可为空，`linx audit` 将空契约标红）。
- 导出给外部调用 MUST 使用 `@[export_c("<symbol>")]` 标注，并 MUST 带 `unsafe[pre:, post:]`（导出函数位于 `safe` 模块时：其 unsafe 契约亦使模块 `safe` 检查失败——`safe` 模块 MUST NOT 导出 unsafe 函数）。
- 跨边界类型 MUST 为：标量、`repr(C)` 结构体、`repr(transparent)` 新类型、或显式的 `*const T` / `*mut T` 裸指针（带 `valid`/`len` 契约）；其他类型 MUST 被拒绝（`error[E-FFI-LAYOUT]`）。
- GC 引用（`.linx` 对象、GC 句柄、带 `'r = Heap<gc>` 的借用）MUST NOT 作为参数或返回值出现在 `extern` 边界；需要传递时 MUST 使用不透明句柄（整数）或复制为 `owned` 值。
- 所有权约定：每个 `extern` 声明的 `post` 契约 MUST 说明四种约定之一：`copy` / `borrow` / `callee-owned`（被调方分配并返回，且同一 ABI 提供配对释放） / `caller-alloc`（调用方传入分配器或缓冲区）。缺失时 `linx audit` SHOULD 告警。
- `panic` MUST NOT 穿越 `extern` 边界：`extern` 体内 `panic` MUST abort（或按契约转为错误码并 `return`）。
- `extern` 声明在 `proved` 层视为不可信公理，记入信任账本 `FFI` 类。
- 工具：`linx ffi-header <file>` MUST 生成等价的 C 声明并附契约注释；`linx ffi-header --check` SHOULD 校验生成的 C 头文件与 `.lini` 一致。

### 7. 诊断与迁移

- 遇到旧扩展名或模块头与扩展名矛盾时，诊断 MUST 给出修复建议（例如 `rename foo.lan → foo.linx` 或 `remove discipline = owned`）。
- 把 `foo.linx` 改为 `foo.lin` 时，若原层级为 `base`，诊断 MUST 说明需要改为 `@tier(checked)` 或 `@tier(proved)` 并列出需要补充标注的位置（借用/区域）。

## 替代方案

- **保留单一扩展名 + 模块头 pragma（RFC 0001 初版）**：简单，但生命周期不可见、与工具链/多语言组合不友好。拒绝。
- **扩展名再编码层级（`.lin.base` / `.lin.proved`）**：文件名组合爆炸，重分层级变成重命名文件（过于沉重）；层级是检查策略、常调整，放模块头合适。拒绝。
- **只有扩展名、完全不在代码里声明层级**：默认值只够两种画像，`proved` 必须显式声明。拒绝。
- **全局开关（Nim 式）**：与"同一工程混合"冲突。拒绝。

## 未决问题

1. `effect gc` 声明粒度：当前为模块头级（+ 效果传播）。是否需要函数级显式 `effect gc`（类似 Rust 的 `unsafe fn` 标注）？见 Q3。
2. `.lin` 的 `discipline` 取 `region` 时，是否还需要一个外部表达式选择分配器（`with alloc = arena { ... }`）？见 Q4。
3. 同名 `.lin` / `.linx` 禁止并存后，如何在工程层提供"GC 版本 / 无 GC 版本"的双实现？候选：不同模块名 + 人工 facade；或未来 RFC 允许"facade 模块按目标选择实现"。→ 后续 RFC。
4. FFI 句柄表与宿主根登记的运行时协议（让 `.linx` 对象可安全交给宿主）→ 后续 RFC。
5. 外部验证产物（Frama-C / Verus 等）如何作为"已验证外部"条目并入信任账本 → 后续 RFC。
6. Wasm 组件模型/WIT 映射（M5+）：资源类型与 `owned`/`region` 的对应。

## 向后兼容

M0 阶段无已发布实现；本 RFC 取代 RFC 0001 初版的 `.lan` 扩展名与模块头 discipline 规则。M1 起所有示例、文档、工具使用 `.lin` / `.linx`。
