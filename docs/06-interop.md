# 06 · 多语言组合与扩展名边界

> 回答两件事：**扩展名与双档规则如何落地操作**，以及 **Linxira 如何与别的语言组合**。规范见 [RFC 0002](../rfcs/0002-extension-lifecycle.md)、[RFC 0003](../rfcs/0003-two-tier-architecture.md)；工具链见 [07](07-tooling-lsp.md)；内核档见 [08](08-bootstrap-and-kernel.md)。

## 1. 为什么把生命周期放进扩展名

### 1.1 机制

两条轴各归其位，互不重复：

| 信息 | 写在哪 | 取值 |
|---|---|---|
| 生命周期 / 内存纪律 | **文件扩展名** | `.linx` = GC 档（`trace`）；`.lin` = 无 GC 档（`owned` 默认，可 `region`） |
| 保障层级 | **模块头** `@tier(...)` | `.linx`：`base`(默认) / `checked` / `proved`；`.lin`：`checked`(默认) / `proved` |

**单向依赖**（RFC 0003 §2）：`.linx`（GC 档，调用方）可以 `import` `.lin`（无 GC 档，被调用方）；反过来 `.lin` MUST NOT 导入 `.linx`（`E-UPWARD-IMPORT`）。`.lin` 的依赖闭包里只有 `.lin`，所以它永远不需要 GC 运行时。

### 1.2 收益

1. **边界可见**：`import "format.lin"` 出现在 `.linx` 里是合法调用；出现在 `.lin` 里立刻报错——GC 边界就是 import 方向。
2. **构建规则确定**：构建图里没有 `.linx` 就不链接 GC 运行时（`.lin` 可独立编译为静态库、目标文件、内核/裸机产物）；有 `.linx` 才链接 GC 运行时。
3. **工具友好**：lint、CI、代码审查按扩展名做策略（"`core/` 目录只允许 `.lin`"）。
4. **语义变更显式化**：把模块从 GC 改成非 GC 就是 `git mv foo.linx foo.lin`，diff 记录清晰；反过来也是。
5. **互操作内核天然是 `.lin`**：无 GC、无运行时、C ABI 导出，可嵌进 Go/Rust/Python/JS 宿主，也可作为自举工具链的运行时底层。
6. **双档真实存在**：编译器/工具链用 `.linx` 写、GC 运行时用 `.lin` 写——语言在自己的实现里吃到自己的狗粮（见 08）。

### 1.3 代价与缓解

| 代价 | 缓解 |
|---|---|
| 同目录不能有同名 `foo.lin` 与 `foo.linx` | 一个模块一个名字；需要"双版本"用不同模块名 |
| 导入要带扩展名（略啰嗦） | 显式性正是目的；IDE 自动补全；工具可格式化 |
| 重命名 = 语义变更，可能触发新的层级要求（`.linx base` → `.lin` 至少 `checked`） | 编译器给出迁移诊断（"改为 .lin 后需要 @tier(checked)；以下 3 处借用需标注生命周期"） |
| 单向依赖：`.lin` 里不能直接调用 `.linx` 便利函数 | 逻辑上移到 `.linx` 档，或把被调函数下沉为 `.lin`；这是分层的代价，也是内核/自举纯净性的来源 |
| 编辑器/语法高亮要注册两种扩展名 | 工具链统一发布 `.lin`/`.linx` 的语法定义（一个语法，两个扩展名） |
| 与现有工具链按扩展名判断的惯例冲突（`.lin` 可能被别的工具占用） | 命名未定（Q11）；定名时一并核对扩展名冲突 |

### 1.4 操作规则速查

| 文件 | 角色 | 默认层级 | 允许层级 | `safe` | 可导入 | 链接 GC 运行时 |
|---|---|---|---|---|---|---|
| `a.linx` | GC 档，调用方 | `base` | `base` / `checked` / `proved` | ❌ | `.linx`、`.lin` | ✅（构建图无 `.lin` 以外运行时） |
| `a.lin` | 无 GC 档，被调用方 | `checked` | `checked` / `proved` | ✅ | 仅 `.lin` | ❌ 永不 |

- 导入 MUST 带扩展名；模块名 = 文件名主干；每文件一个模块。
- 非法组合：`.lin` 写 `@tier(base)`、`.lin` 导入 `.linx`、`.linx` 写 `discipline`、裸 import、模块头写 `effect gc`。

## 2. 三种"组合"层次

| 层次 | 组合方式 | 边界标记 | 状态 |
|---|---|---|---|
| 语言内双档 | `.linx` 单向 import `.lin`；共享类型系统；单一 ABI；过境三选一 | 扩展名 + import 方向 | v1 |
| 跨语言嵌入（C ABI 基线） | `.lin` 导出 `extern "C"` / 导入外部 C 库；被 Go/Rust/Python/JS 调用 | `extern` 块 + 契约 | v1（随 C 后端，M3） |
| 跨语言沙箱组合（Wasm 组件模型） | 以 WIT 接口与资源类型组合多语言组件 | 组件边界类型 + 契约 | M5+ 目标 |
| 宿主嵌入 | `.linx` 模块被宿主运行时加载（或 `.linx` 嵌 C 库） | 宿主 API + 契约 | 长期 |

原则：**边界是契约，不是翻译。** 跨语言调用不统一对方语义；只在边界约定三件事——**类型布局、所有权/释放约定、契约（pre/post）**。语言内双档更进一步：类型是同一个，ABI 是同一个，连翻译都不需要。

## 3. 互操作设计约定

1. **`extern` 必须带 ABI 与契约**：`extern "C" { unsafe[pre:, post:] fn ... }`；导出用 `@export_c("name")`；契约可空，但空契约入账本标红。
2. **布局稳定**：跨边界类型必须是标量、`repr(C)` 结构体、`repr(transparent)` 新类型，或显式句柄；普通结构体/枚举默认不可跨。
3. **GC 引用不跨 FFI 边界**（v1 硬规则）。需要把 `.linx` 对象交给外部时，只能传 opaque 句柄 + 句柄表，或复制为 `owned` 值（与 RFC 0003 的过境规则一致）；未来扩展"宿主根登记 API"。
4. **所有权跨边界四选一**（`post` 契约里必须写明）：`copy` / `borrow` / `callee-owned`（被调方分配并返回，配配对释放）/ `caller-alloc`（调用方传 `Cap Alloc<'r>` 或 buffer+len）。
5. **panic 不穿越边界**：`extern` 内部 panic = abort；导出函数返回 `Result`，错误码由契约规定映射。
6. **`extern` 是 `proved` 层的不受信公理**：计入信任账本 "FFI" 类；外部验证产物（Frama-C / Verus 等）可作为"已验证外部"条目——后续 RFC。
7. **工具**：`linx ffi-header data.lin` 生成带头文件注释（含契约文本）的 C 头文件；`linx interop wasm`（M5+）生成 WIT。
8. **构建图**：`linx build` 能调度外部构建（cargo/cc）或只产出 `.a`/目标文件/头文件交给外部构建系统；lockfile 记录跨语言依赖、编译器与内核版本（借鉴 Nix 可复现构建思想，见 Q11）。

## 4. 工程操作方式

### 4.1 目录与策略

```
shop/
  linx.toml            # 工程配置与策略
  app/                 # .linx：GC 档（base）—— 胶水、路由、应用逻辑
    main.linx
    routes.linx
  core/                # .lin：无 GC 档（checked / proved）—— 内核、算法
    pricing.lin
    tax.lin
  runtime/             # .lin：GC 运行时/调度器（自研，随语言发布）
  ffi/                 # extern 绑定与边界适配
    sqlite.lin
  include/             # 生成的 C 头文件（linx ffi-header 产出）
```

```toml
# linx.toml（草案）
[package]
name = "shop"

[policy]
min_tier      = "checked"
deny_linx     = ["core/**"]      # core 目录禁止 GC 档文件
require_safe  = ["core/tax.lin"]
```

### 4.2 命令

```
linx init shop
linx check                         # 前端 + 扩展名/层级/单向依赖规则
linx run app/main.linx
linx build --release
linx build --no-gc                 # 构建图含 .linx 即失败并列出路径
linx build --min-tier=checked
linx prove --async
linx audit --trust app/main.linx   # 设计命令，当前 CLI 未实现
linx ffi-header core/pricing.lin > include/pricing.h
linx lsp                           # 独立 LSP 服务器（stdio；编辑器/Agent 均可挂载）
```

### 4.3 渐进采用路径（strangler 式）

1. **从边角开始**：新模块或胶水层写成 `.linx`（base），立刻获得 Go 的写法与 GC 安全；现有代码不动。
2. **抽出内核**：把热点、实时敏感或安全关键的模块写成 `.lin`（无 GC，checked）；`.linx` 侧只需 `import "xxx.lin"`。
3. **加固**：给内核加 `safe`、关键函数加 `unsafe` 契约；需要数学保证的加 `@tier(proved)`。
4. **对外输出**：用 `extern "C"` + `linx ffi-header` 把 `.lin` 内核暴露成 C ABI，供现有 Go/Rust/Python/JS 宿主调用；`linx audit` 把 FFI 边界列入账本。
5. **收紧策略**：CI 里 `deny_linx = ["core/**"]`、`min_tier = "checked"`、`--no-gc` 发布，让架构约束可执行。

## 5. 典型组合画像

| 场景 | 组合 |
|---|---|
| 现有 Go/Python 服务加一个高性能解析内核 | 宿主调用 `.lin`（C ABI，`checked` + `safe`）；无 GC、无运行时 |
| 新写一个 CLI/服务 | `.linx` 应用层（base）→ `.lin` 内核（checked/proved），单向 |
| 嵌入式 / 实时 / 裸机 / 内核模块 | 全 `.lin`，`--no-gc`，`--target=...-none`，allocator = region 或静态分配器 |
| 安全关键算法库 | `.lin` + `proved`，同时导出 C ABI 给外部；外部调用方信任其 ensures（账本条目） |
| 浏览器/插件组合 | Wasm 组件模型（M5+），组件间契约用 WIT |
| 编译器/工具链自身 | `.linx`（base）写编译器，`.lin`（checked）写运行时，自举固定点（见 08） |

## 6. 未决问题

见 [05-open-questions.md](05-open-questions.md) 的 Q3（跨档边界语义）、Q4（分配器粒度）、Q9（自举路径）、Q12（互操作边界）、Q13（内核档与自包含工具链）。
