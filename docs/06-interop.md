# 06 · 多语言组合与扩展名边界

> 这份文档回答两件事：**扩展名规则如何落地操作**，以及 **Linxira 如何与别的语言组合**。规范细节见 [RFC 0002](../rfcs/0002-extension-lifecycle.md)；本文讲动机、取舍与工作流。

## 1. 为什么把生命周期放进扩展名

### 1.1 机制

两条轴各归其位，互不重复：

| 信息 | 写在哪 | 取值 |
|---|---|---|
| 生命周期 / 内存纪律 | **文件扩展名** | `.linx` = 带 GC（`trace`）；`.lin` = 无 GC（`owned` 默认，可 `region`） |
| 保障层级 | **模块头** `@tier(...)` | `.linx`：`base`(默认) / `checked` / `proved`；`.lin`：`checked`(默认) / `proved` |

### 1.2 收益

1. **边界可见**：`import "format.linx"` 一眼看出跨进了 GC 世界；`ls core/**/*.linx` 就是审计清单。
2. **构建规则确定**：`.lin` 编译产物不链接 GC 运行时（可 freestanding、可静态库）；构建图里出现 `.linx` 才链接 GC 运行时。工具链无需猜。
3. **工具友好**：lint、CI、代码审查、性能/实时约束都可以按扩展名做策略（"`core/` 目录不允许 `.linx`"）。
4. **语义变更显式化**：把模块从 GC 改成非 GC 就是 `git mv foo.linx foo.lin`，diff 记录清晰；反过来也是。
5. **互操作内核天然是 `.lin`**：无 GC、无运行时、C ABI 导出，能嵌进 Go/Rust/Python/JS 宿主。

### 1.3 代价与缓解

| 代价 | 缓解 |
|---|---|
| 同目录不能有同名 `foo.lin` 与 `foo.linx` | 一个模块一个名字；需要"两个版本"时用不同模块名（如 `foo_gc.linx`） |
| 导入要带扩展名（略啰嗦） | 显式性正是目的；IDE 自动补全；工具可格式化 |
| 重命名 = 语义变更，可能触发新的层级要求（`.linx base` → `.lin` 至少 `checked`，需补标注/改代码） | 编译器给出迁移诊断（"该文件改为 .lin 后需要 @tier(checked)；以下 3 处借用需标注生命周期"） |
| 编辑器/语法高亮要注册两种扩展名 | 工具链统一发布 `.lin`/`.linx` 的语法定义（一个语法，两个扩展名） |
| 与现有工具链按扩展名判断的惯例冲突（`.lin` 可能被别的工具占用） | 命名未最终确定（Q11）；定名时一并核对扩展名冲突 |

### 1.4 操作规则速查

| 文件 | 默认层级 | 允许层级 | `safe` | 链接 GC 运行时 | 说明 |
|---|---|---|---|---|---|
| `a.linx` | `base` | `base` / `checked` / `proved` | ❌ | ✅（除非全程序无 `gc` 效果） | 带 GC；可只写 `module a` |
| `a.lin` | `checked` | `checked` / `proved` | ✅ | ❌（除非声明 `effect gc` 跨边界） | 无 GC；默认 `owned`；可写 `@tier(checked, discipline = region)` |

- 导入必须带扩展名；`.lin` 导入 `.linx` 必须在模块头写 `effect gc`；`.linx` 导入 `.lin` 无约束。
- 模块名 = 文件名主干；每文件一个模块。
- 跨层级调用：`checked`/`proved` → `base` 方向自由；`base` → `checked`/`proved` 也自由（契约作为假定入账本）。真正需要声明的是 **GC 边界**（`.lin` → `.linx` 的 `effect gc`），因为它是资源模型的变化，不是检查强度的变化。

## 2. 三种"组合"层次

| 层次 | 组合方式 | 边界标记 | 状态 |
|---|---|---|---|
| 语言内混合 | `.lin` 与 `.linx` 模块互相 import | 扩展名 + `effect gc` | v1 |
| 跨语言嵌入（C ABI 基线） | `.lin` 导出 `extern "C"` / 导入外部 C 库；被 Go/Rust/Python/JS 调用 | `extern` 块 + 契约 | v1（随 C 后端，M3） |
| 跨语言沙箱组合（Wasm 组件模型） | 以 WIT 接口与资源类型组合多语言组件 | 组件边界类型 + 契约 | M5+ 目标 |
| 宿主嵌入 | `.linx` 模块被宿主运行时加载（或 `.linx` 嵌 C 库） | 宿主 API + 契约 | 长期 |

原则：**边界是契约，不是翻译。** 跨语言调用不试图统一对方的语义；只在边界上约定三件事——**类型布局、所有权/释放约定、契约（pre/post）**。

## 3. 互操作设计约定

1. **`extern` 必须带 ABI 与契约**：`extern "C" { unsafe[pre:, post:] fn ... }`；导出用 `@[export_c("name")]`；契约可空，但空契约入账本标红。
2. **布局稳定**：跨边界类型必须是标量、`repr(C)` 结构体、`repr(transparent)` 新类型，或显式句柄；普通结构体/枚举默认不可跨。
3. **GC 引用不跨 FFI 边界**（v1 硬规则）。需要把 `.linx` 对象交给外部时，只能传 **opaque 句柄 + 句柄表**，或复制为 `owned` 值；未来扩展"宿主根登记 API"。
4. **所有权跨边界四选一**（`post` 契约里必须写明）：
   - `copy`：值复制，无责任；
   - `borrow`：调用期间有效，被调方不得存储；
   - `callee-owned`：被调方分配并返回，同时提供配对释放函数；
   - `caller-alloc`：调用方传入 `Cap Alloc<'r>` 或 buffer+len，被调方只写入。
5. **panic 不穿越边界**：`extern` 内部 panic = abort；导出函数返回 `Result`，错误码由契约规定映射。
6. **`extern` 是 `proved` 层的不受信公理**：计入信任账本 "FFI" 类；若要更高级别保证，可引入外部验证产物（如 Frama-C / Verus 证明）作为"已验证外部"条目——列为后续 RFC。
7. **工具**：`linx ffi-header data.lin` 生成带头文件注释（含契约文本）的 C 头文件；`linx interop wasm`（M5+）生成 WIT。
8. **构建图**：`linx build` 能调度外部构建（cargo/cc）或只产出 `.a`/头文件交给外部构建系统；lockfile 记录跨语言依赖、编译器与内核版本（借鉴 Nix 可复现构建思想，见 Q11）。

## 4. 工程操作方式

### 4.1 目录与策略

```
shop/
  linx.toml            # 工程配置与策略
  app/                 # .linx：胶水、路由、应用逻辑（base / GC）
    main.linx
    routes.linx
  core/                # .lin：内核（checked / proved，无 GC）
    pricing.lin
    tax.lin
  ffi/                 # extern 绑定与边界适配
    sqlite.lin
  include/             # 生成的 C 头文件（linx ffi-header 产出）
```

```toml
# linx.toml（草案）
[package]
name = "shop"

[policy]
min_tier      = "checked"        # 不允许 base 模块进入产物
deny_linx     = ["core/**"]      # core 目录禁止带 GC 文件
require_safe  = ["core/tax.lin"] # 指定模块必须通过 safe 认证
```

### 4.2 命令

```
linx init shop
linx check                         # 前端 + 层级 + 扩展名/边界规则检查
linx run app/main.linx
linx build --release
linx build --no-gc                 # 构建图含 .linx / effect gc 时失败并列出路径
linx build --min-tier=checked
linx prove --async                 # 仅 proved 模块；结果缓存
linx audit --trust app/main.linx   # 信任账本
linx ffi-header core/pricing.lin > include/pricing.h
```

### 4.3 渐进采用路径（strangler 式）

1. **从边角开始**：新模块或胶水层写成 `.linx`（base），立刻获得 Go 的写法与 GC 安全；现有代码不动。
2. **抽出内核**：把热点、实时敏感或安全关键的模块写成 `.lin`（无 GC，checked）；对调用方来说只是 `import` 换了个扩展名，并声明 `effect gc` 边界（如果调用方是 `.lin`）。
3. **加固**：给内核加 `safe`、关键函数加 `unsafe` 契约；需要数学保证的加 `@tier(proved)`。
4. **对外输出**：用 `extern "C"` + `linx ffi-header` 把 `.lin` 内核暴露成 C ABI，供现有 Go/Rust/Python/JS 宿主调用；`linx audit` 把 FFI 边界列入账本。
5. **收紧策略**：CI 里 `deny_linx = ["core/**"]`、`min_tier = "checked"`、`--no-gc` 发布，让架构约束可执行。

## 5. 典型组合画像

| 场景 | 组合 |
|---|---|
| 现有 Go/Python 服务加一个高性能解析内核 | 宿主调用 `.lin`（C ABI，`checked` + `safe`）；无 GC、无运行时 |
| 新写一个 CLI/服务 | `.linx` 应用层（base）+ `.lin` 内核（checked/proved） |
| 嵌入式 / 实时 / WASM freestanding | 全 `.lin`，`--no-gc`，allocator = region 或静态分配器 |
| 安全关键算法库 | `.lin` + `proved`，同时导出 C ABI 给外部；外部调用方信任其 ensures（账本条目） |
| 浏览器/插件组合 | Wasm 组件模型（M5+），组件间契约用 WIT + 我们的 `pre/post` 注释 |
| 与已形式验证的外部代码组合 | `extern` 声明 + 引用对方验证产物，账本记为 `verified-external`（后续 RFC） |

## 6. 未决问题

见 [05-open-questions.md](05-open-questions.md) 的 Q3（层级边界组合语义）、Q4（分配器粒度）、Q12（互操作边界语义）。要点：Wasm 组件模型里资源类型如何映射 `owned`/`region`；句柄表与 GC 根登记的运行时协议；外部验证产物的可信格式。
