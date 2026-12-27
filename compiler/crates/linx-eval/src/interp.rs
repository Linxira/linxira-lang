//! `base` 子集解释器（M1 原型）。
//!
//! 目标：让 `.linx` 的 Go 态样例先跑起来（变量/控制流/函数/结构体/枚举/
//! 匹配/闭包/字符串插值/Result+?/简单并发原语），验证语法与诊断体验。
//!
//! 运行时内存模型（M1）：
//! - 聚合对象放在托管堆 [`crate::heap::Heap`] 中，由 `ObjId` 引用；
//! - GC 是**可插拔策略**：缺省 `mark-sweep`（非移动，`ObjId` 稳定），可切 `off` 对照；
//! - 根集合 = 活跃环境栈 `env_stack` + 求值临时值 `temps`；所有分配点通过
//!   `alloc_obj` 把正在构造的值临时入根；
//! - 安全点（safepoint）：所有分配点与循环回边（`while`/`while let`/`for`/`loop`）协作式检查
//!   回收阈值（stop-the-world）；暂停时间约束、并发标记与真调度器尚未实现。
//!
//! 原型边界：
//! - `spawn` 在独立任务线程执行，`scope` 退出前汇合所有子任务（结构化并发）；
//!   `Chan` 为线程安全共享队列（`Chan::new(cap)`；有并发任务时满 send / 空 recv 挂起并唤醒）；
//! - `unsafe` 契约、规格子句、`proved` 层在运行时忽略。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use linx_syntax::ast::*;
use linx_syntax::{parse, parse_expr};

use crate::debug::*;
use crate::env::Env;
use linx_runtime::chan::chan_registry;
use linx_runtime::SharedChan;
use crate::heap::{
    CollectKind, GcPolicy, Generational, Heap, Incremental, MarkSweep, NoGc, Obj, ObjId, Roots,
};
use crate::value::*;

#[path = "vm.rs"]
mod vm;

pub enum Signal {
    Error(String),
    Return(Value),
    Break,
    Continue,
    /// 调试会话中用户执行 `quit`：中止目标程序（不算错误）。
    DebugQuit,
}

impl From<String> for Signal {
    fn from(s: String) -> Self {
        Signal::Error(s)
    }
}

type EvalResult<T> = Result<T, Signal>;

fn err<T>(msg: impl Into<String>) -> EvalResult<T> {
    Err(Signal::Error(msg.into()))
}

#[derive(Clone)]
struct MethodEntry {
    module: String,
    f: FnItem,
}

/// GC 运行统计（供 CLI `--gc-stats` 与调试器 `gc-stats` 使用）。
#[derive(Debug, Clone, Default)]
pub struct GcCounters {
    pub policy: String,
    /// 已执行的回收轮数（次回收 + 主回收）。
    pub collections: u64,
    /// 次回收轮数（仅分代策略；`mark-sweep` 恒为 0）。
    pub minor_collections: u64,
    /// 主回收 / 全量回收轮数。
    pub major_collections: u64,
    /// 累计晋升到老年代的对象数（仅分代策略）。
    pub promoted: u64,
    /// 累计回收的对象数。
    pub collected: u64,
    /// 当前存活对象数。
    pub live_objects: usize,
    /// 当前存活字节估算。
    pub bytes_live: usize,
    /// 累计分配对象数。
    pub total_allocs: u64,
    /// 最近一次 GC 分片暂停时长（微秒；仅 incremental 策略非零）。
    pub last_pause_us: u64,
    /// 观测到的最大单次暂停时长（微秒）。
    pub max_pause_us: u64,
    /// GC 分片数（增量回收次数）。
    pub gc_slices: u64,
}

#[derive(Debug)]
pub struct RunOutcome {
    pub stdout: String,
    pub stderr: String,
    pub gc: GcCounters,
}

/// 一次 REPL 求值的结果。
#[derive(Debug, Clone, Default)]
pub struct ReplReply {
    /// 本次求值产生的程序输出（stdout）。
    pub output: String,
    /// 表达式/绑定值（`Unit` 时为空）。
    pub value: Option<String>,
    /// 本次输入定义的新条目名（fn/struct/enum/...）。
    pub defined: Vec<String>,
}

pub struct Interp {
    fns: HashMap<(String, String), FnItem>,
    methods: HashMap<(String, String), MethodEntry>,
    consts: HashMap<(String, String), ConstItem>,
    structs: HashMap<String, Vec<String>>,
    enums: HashMap<String, HashMap<String, VariantFields>>,
    module_paths: HashMap<PathBuf, String>,
    stdout: String,
    stderr: String,
    // ---- 运行时与 GC ----
    heap: Heap,
    gc: Box<dyn GcPolicy>,
    /// 活跃环境栈：每进入一个块/闭包/模式分支就压入，GC 沿它标记根。
    env_stack: Vec<Env>,
    /// 求值临时值：跨子表达式求值期间需要保活的值。
    temps: Vec<Value>,
    collections: u64,
    minor_collections: u64,
    major_collections: u64,
    promoted_total: u64,
    collected_total: u64,
    // ---- 调试器状态 ----
    /// 调用帧栈（仅调试模式下保留完整帧；非调试模式下不压栈以省开销）。
    call_stack: Vec<CallFrame>,
    /// 暂停回调：前端在回调里执行命令并返回继续方式。
    debug: Option<Box<dyn FnMut(&mut Interp, &Pause) -> Resume>>,
    breakpoints: Vec<Breakpoint>,
    next_bp_id: u32,
    step: StepMode,
    stop_on_entry: bool,
    entry_pending: bool,
    pending_fn_bp: Option<(u32, usize)>,
    /// 模块名 -> 规范文件路径（供调用帧显示来源文件）。
    module_files: HashMap<String, String>,
    /// 规范文件路径 -> 源码行（供 `list` 与暂停时显示源码行）。
    sources: HashMap<String, Vec<String>>,
    debug_quit: bool,
    /// REPL 的持久顶层环境（首次求值时创建）。
    repl_env: Option<Env>,
    /// 传给脚本的额外命令行参数（`linx run file -- args...`），供 `args()` 内建读取。
    script_args: Vec<String>,
    // ---- 结构化并发调度 ----
    /// GC 策略名（供 spawn 的子任务构造同策略解释器）。
    gc_kind: String,
    /// 当前活跃任务数（含主任务之外的 spawn 任务）；决定 send/recv 是否可挂起。
    active_tasks: Arc<AtomicUsize>,
    /// 结构化并发作用域栈：每层 scope 收集本层 spawn 的任务句柄，退出时 join。
    task_handles: Vec<Vec<JoinHandle<Result<String, String>>>>,
    /// 嵌套任务深度（防止无限递归 spawn）。
    spawn_depth: usize,
    /// 静态槽位字节码缓存：`None` 表示该函数含不支持的构造，回退 AST 解释器。
    vm_chunks: Arc<HashMap<(String, String), Option<vm::Chunk>>>,
}

/// spawn 子任务所需的只读快照（仅含 Send 字段，在子线程内恢复为 Interp）。
struct ChildSpec {
    fns: HashMap<(String, String), FnItem>,
    methods: HashMap<(String, String), MethodEntry>,
    consts: HashMap<(String, String), ConstItem>,
    structs: HashMap<String, Vec<String>>,
    enums: HashMap<String, HashMap<String, VariantFields>>,
    module_paths: HashMap<PathBuf, String>,
    module_files: HashMap<String, String>,
    sources: HashMap<String, Vec<String>>,
    script_args: Vec<String>,
    gc_kind: String,
    active_tasks: Arc<AtomicUsize>,
}

impl ChildSpec {
    fn into_interp(self) -> Result<Interp, String> {
        let mut child = Interp::with_gc(&self.gc_kind)?;
        child.fns = self.fns;
        child.methods = self.methods;
        child.consts = self.consts;
        child.structs = self.structs;
        child.enums = self.enums;
        child.module_paths = self.module_paths;
        child.module_files = self.module_files;
        child.sources = self.sources;
        child.script_args = self.script_args;
        child.active_tasks = self.active_tasks;
        child.spawn_depth = 1;
        child.task_handles = vec![Vec::new()];
        Ok(child)
    }
}

/// 任务退出时递减活跃任务计数。
struct ActiveTaskGuard(Arc<AtomicUsize>);

impl Drop for ActiveTaskGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    pub fn new() -> Self {
        Self::with_gc("mark-sweep").expect("缺省 GC 策略 mark-sweep 必须存在")
    }

    /// 按策略名构造解释器：`mark-sweep`（缺省）、`generational`（分代对照）或 `off`（关闭回收）。
    pub fn with_gc(gc: &str) -> Result<Self, String> {
        let policy: Box<dyn GcPolicy> = match gc {
            "mark-sweep" => Box::new(MarkSweep),
            "generational" | "gen" => Box::new(Generational),
            "incremental" | "inc" => Box::new(Incremental::default()),
            "off" => Box::new(NoGc),
            other => {
                return Err(format!(
                    "未知 GC 策略 `{other}`（支持 mark-sweep / generational / incremental / off）"
                ))
            }
        };
        Ok(Self {
            fns: HashMap::new(),
            methods: HashMap::new(),
            consts: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            module_paths: HashMap::new(),
            stdout: String::new(),
            stderr: String::new(),
            heap: Heap::new(),
            gc: policy,
            env_stack: Vec::new(),
            temps: Vec::new(),
            collections: 0,
            minor_collections: 0,
            major_collections: 0,
            promoted_total: 0,
            collected_total: 0,
            call_stack: Vec::new(),
            debug: None,
            breakpoints: Vec::new(),
            next_bp_id: 1,
            step: StepMode::None,
            stop_on_entry: false,
            entry_pending: false,
            pending_fn_bp: None,
            module_files: HashMap::new(),
            sources: HashMap::new(),
            debug_quit: false,
            repl_env: None,
            script_args: Vec::new(),
            gc_kind: gc.to_string(),
            active_tasks: Arc::new(AtomicUsize::new(0)),
            task_handles: vec![Vec::new()],
            spawn_depth: 0,
            vm_chunks: Arc::new(HashMap::new()),
        })
    }

    pub fn gc_counters(&self) -> GcCounters {
        GcCounters {
            policy: self.gc.name().to_string(),
            collections: self.collections,
            minor_collections: self.minor_collections,
            major_collections: self.major_collections,
            promoted: self.promoted_total,
            collected: self.collected_total,
            live_objects: self.heap.live,
            bytes_live: self.heap.bytes_live,
            total_allocs: self.heap.total_allocs,
            last_pause_us: self.gc.pause_stats().0,
            max_pause_us: self.gc.pause_stats().1,
            gc_slices: self.gc.pause_stats().2,
        }
    }

    pub fn run_file(path: &Path) -> Result<RunOutcome, String> {
        Self::run_file_with(path, "mark-sweep")
    }

    pub fn run_file_with(path: &Path, gc: &str) -> Result<RunOutcome, String> {
        Self::run_file_with_args(path, gc, &[])
    }

    /// 带脚本参数运行（`linx run file -- args...`，内建 `args()` 可见）。
    pub fn run_file_with_args(
        path: &Path,
        gc: &str,
        args: &[String],
    ) -> Result<RunOutcome, String> {
        let canon =
            fs::canonicalize(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let mut interp = Interp::with_gc(gc)?;
        interp.script_args = args.to_vec();
        let main_module = interp.load_file(&canon)?;
        interp.run_main(&main_module)?;
        let gc_stats = interp.gc_counters();
        Ok(RunOutcome {
            stdout: interp.stdout,
            stderr: interp.stderr,
            gc: gc_stats,
        })
    }

    // ----------------------------- 堆与 GC 辅助 -----------------------------

    fn maybe_collect(&mut self) {
        if !self.gc.due(&self.heap) {
            return;
        }
        self.collect_now();
    }

    /// GC 安全点：循环回边协作式检查阈值（分配点之外的第二类 safepoint）。
    fn safepoint(&mut self) {
        self.maybe_collect();
    }

    /// 主动执行一次回收（调试器命令 / 观察用）。
    pub fn collect_now(&mut self) {
        let roots = Roots {
            envs: &self.env_stack,
            values: &self.temps,
        };
        let stats = self.gc.collect(&mut self.heap, &roots);
        self.collections += 1;
        match stats.kind {
            CollectKind::Minor => self.minor_collections += 1,
            CollectKind::Major => self.major_collections += 1,
            CollectKind::Off => {}
        }
        self.promoted_total += stats.promoted as u64;
        self.collected_total += stats.collected as u64;
    }

    /// 分配堆对象：先把正在构造的关联值入根，必要时回收，再分配。
    fn alloc_obj(&mut self, obj: Obj, extra_roots: &[Value]) -> ObjId {
        let base = self.temps.len();
        for v in extra_roots {
            self.temps.push(v.clone());
        }
        self.maybe_collect();
        let id = self.heap.alloc(obj);
        self.temps.truncate(base);
        id
    }

    fn alloc_payload(&mut self, p: Payload) -> ObjId {
        let roots: Vec<Value> = match &p {
            Payload::Unit => Vec::new(),
            Payload::Tuple(items) => items.clone(),
            Payload::Struct(fs) => fs.iter().map(|(_, v)| v.clone()).collect(),
        };
        self.alloc_obj(Obj::Payload(p), &roots)
    }

    fn mk_array(&mut self, items: Vec<Value>) -> Value {
        let roots = items.clone();
        let id = self.alloc_obj(Obj::Array(items), &roots);
        Value::Array(id)
    }

    fn mk_vec(&mut self, items: Vec<Value>) -> Value {
        let roots = items.clone();
        let id = self.alloc_obj(Obj::Array(items), &roots);
        Value::Vec(id)
    }

    fn mk_map(&mut self, entries: Vec<(Value, Value)>) -> Value {
        let mut roots = Vec::with_capacity(entries.len() * 2);
        for (k, v) in &entries {
            roots.push(k.clone());
            roots.push(v.clone());
        }
        let id = self.alloc_obj(Obj::Map(entries), &roots);
        Value::Map(id)
    }

    fn mk_set(&mut self, items: Vec<Value>) -> Value {
        let roots = items.clone();
        let id = self.alloc_obj(Obj::Set(items), &roots);
        Value::Set(id)
    }

    fn mk_struct(&mut self, name: &str, fields: Vec<(String, Value)>) -> Value {
        let roots: Vec<Value> = fields.iter().map(|(_, v)| v.clone()).collect();
        let id = self.alloc_obj(Obj::Fields(fields), &roots);
        Value::Struct {
            name: name.to_string(),
            fields: id,
        }
    }

    fn mk_enum(&mut self, name: &str, variant: &str, payload: Payload) -> Value {
        let pid = self.alloc_payload(payload);
        Value::Enum {
            name: name.to_string(),
            variant: variant.to_string(),
            payload: pid,
        }
    }

    fn mk_unit_enum(&mut self, name: &str, variant: &str) -> Value {
        self.mk_enum(name, variant, Payload::Unit)
    }

    fn mk_some(&mut self, v: Value) -> Value {
        self.mk_enum("Option", "Some", Payload::Tuple(vec![v]))
    }

    fn mk_none(&mut self) -> Value {
        self.mk_unit_enum("Option", "None")
    }

    fn mk_ok(&mut self, v: Value) -> Value {
        self.mk_enum("Result", "Ok", Payload::Tuple(vec![v]))
    }

    fn mk_err(&mut self, v: Value) -> Value {
        self.mk_enum("Result", "Err", Payload::Tuple(vec![v]))
    }

    fn mk_chan(&mut self, cap: usize) -> Value {
        Value::Chan(chan_registry().create(cap))
    }

    fn lookup_chan(id: u64) -> Result<Arc<SharedChan>, String> {
        chan_registry()
            .get(id)
            .ok_or_else(|| format!("无效的 chan 句柄 {id}"))
    }

    /// 有并发任务时 send/recv 挂起等待；纯同步程序保持即时报错/返回 None。
    fn chan_may_block(&self) -> bool {
        self.active_tasks.load(Ordering::SeqCst) > 0
    }

    /// 把捕获环境中所有 `Chan` 标记为跨任务共享（限制只传递可移植值）。
    fn mark_shared_chans(&self, env: &Env) {
        env.for_each_value(&mut |v| {
            if let Value::Chan(id) = v {
                if let Some(ch) = chan_registry().get(*id) {
                    ch.mark_shared();
                }
            }
        });
    }

    /// 构造子任务所需的只读代码表快照（堆/GC 与调试器状态不跨线程共享）。
    fn child_spec(&self) -> ChildSpec {
        ChildSpec {
            fns: self.fns.clone(),
            methods: self.methods.clone(),
            consts: self.consts.clone(),
            structs: self.structs.clone(),
            enums: self.enums.clone(),
            module_paths: self.module_paths.clone(),
            module_files: self.module_files.clone(),
            sources: self.sources.clone(),
            script_args: self.script_args.clone(),
            gc_kind: self.gc_kind.clone(),
            active_tasks: Arc::clone(&self.active_tasks),
        }
    }

    /// 汇合并清理最内层 `scope` 的任务，收集子任务输出与首个错误。
    fn join_scope_tasks(&mut self) -> Option<String> {
        let handles = self
            .task_handles
            .pop()
            .unwrap_or_default();
        let mut first_err: Option<String> = None;
        for h in handles {
            match h.join() {
                Ok(Ok(out)) => self.stdout.push_str(&out),
                Ok(Err(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(_) => {
                    if first_err.is_none() {
                        first_err = Some("spawn 任务线程异常终止".to_string());
                    }
                }
            }
        }
        first_err
    }

    fn mk_closure(&mut self, params: Vec<(String, Option<Type>)>, body: Expr, env: Env) -> Value {
        // 捕获环境在分配期间必须是根（一般已在 env_stack 上，这里再压一次兜底）。
        self.env_stack.push(env.clone());
        let id = self.alloc_obj(Obj::Closure(ClosureObj { params, body, env }), &[]);
        self.env_stack.pop();
        Value::Closure(id)
    }

    // ----------------------------- 模块加载 -----------------------------

    fn load_file(&mut self, path: &Path) -> Result<String, String> {
        if let Some(name) = self.module_paths.get(path) {
            return Ok(name.clone());
        }
        let src =
            fs::read_to_string(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let module = parse(&src)
            .map_err(|d| format!("{}:{}:{}: {}", path.display(), d.line, d.col, d.message))?;
        let name = module.name.clone();
        self.module_paths.insert(path.to_path_buf(), name.clone());
        let canon_str = normalize_canon(path);
        self.module_files.insert(name.clone(), canon_str.clone());
        self.sources
            .insert(canon_str, src.lines().map(|l| l.to_string()).collect());
        self.register_module(&module);

        let imports = module.imports.clone();
        for imp in imports {
            // v0 原型尚未实现标准库文件，标准库导入暂跳过。
            if imp.path.starts_with("std/") {
                continue;
            }
            let target = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(&imp.path);
            let target = fs::canonicalize(&target).map_err(|e| {
                format!(
                    "无法解析 import \"{}\"（第 {} 行，{}）: {e}",
                    imp.path,
                    imp.line,
                    target.display()
                )
            })?;
            self.load_file(&target)?;
        }
        Ok(name)
    }

    fn register_module(&mut self, module: &Module) {
        let mod_name = module.name.clone();
        for item in &module.items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    self.fns
                        .insert((mod_name.clone(), f.name.clone()), f.clone());
                }
                ItemKind::Impl(im) => {
                    let ty_name = base_type_name(&im.self_ty);
                    for m in &im.methods {
                        self.methods.insert(
                            (ty_name.clone(), m.f.name.clone()),
                            MethodEntry {
                                module: mod_name.clone(),
                                f: m.f.clone(),
                            },
                        );
                    }
                }
                ItemKind::Struct(s) => {
                    self.structs.insert(
                        s.name.clone(),
                        s.fields.iter().map(|f| f.name.clone()).collect(),
                    );
                }
                ItemKind::Enum(e) => {
                    let mut variants = HashMap::new();
                    for v in &e.variants {
                        variants.insert(v.name.clone(), v.fields.clone());
                    }
                    self.enums.insert(e.name.clone(), variants);
                }
                ItemKind::Const(c) | ItemKind::Static(c) => {
                    self.consts
                        .insert((mod_name.clone(), c.name.clone()), c.clone());
                }
                _ => {}
            }
        }
    }

    /// 调试模式运行前的加载入口：解析目标文件及其 import，不执行。
    pub fn load_main(&mut self, path: &Path) -> Result<String, String> {
        let canon =
            fs::canonicalize(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        self.load_file(&canon)
    }

    /// 运行已加载模块的 `main`（供调试器分步驱动）。
    pub fn run_module_main(&mut self, module: &str) -> Result<(), String> {
        self.run_main(module)
    }

    /// 取出并清空当前缓冲的程序输出（调试器在暂停/结束时刷新）。
    pub fn take_output(&mut self) -> (String, String) {
        (
            std::mem::take(&mut self.stdout),
            std::mem::take(&mut self.stderr),
        )
    }

    fn run_main(&mut self, module: &str) -> Result<(), String> {
        let f = self
            .fns
            .get(&(module.to_string(), "main".to_string()))
            .cloned()
            .ok_or_else(|| format!("模块 `{module}` 中没有 `fn main()`"))?;
        let res = self.call_function(module, &f, &[]);
        let join_err = self.join_scope_tasks();
        match res {
            Ok(_) => match join_err {
                Some(e) => Err(e),
                None => Ok(()),
            },
            Err(Signal::Error(e)) => Err(e),
            Err(Signal::Return(_)) => Ok(()),
            Err(Signal::DebugQuit) => Ok(()),
            Err(Signal::Break) | Err(Signal::Continue) => {
                Err("`break`/`continue` 出现在函数外".to_string())
            }
        }
    }

    // ----------------------------- REPL --------------------------------------

    fn repl_env(&mut self) -> Env {
        if self.repl_env.is_none() {
            self.repl_env = Some(Env::new("__repl__"));
        }
        self.repl_env.clone().unwrap()
    }

    /// 在持久顶层环境里求值一段 REPL 输入（语句/表达式/顶层条目定义）。
    pub fn repl_eval(&mut self, src: &str) -> Result<ReplReply, String> {
        let trimmed = src.trim();
        if trimmed.is_empty() {
            return Ok(ReplReply::default());
        }
        let env = self.repl_env();
        let out_mark = self.stdout.len();

        // 顶层条目定义：fn / struct / enum / trait / impl / const / static / type / spec / lemma
        if looks_like_item(trimmed) {
            let wrapped = format!("module __repl__\n{trimmed}\n");
            let module = parse(&wrapped).map_err(|d| format_repl_diag(d, 1))?;
            if module.items.is_empty() {
                return Err("没有可定义的条目".to_string());
            }
            let mut defined = Vec::new();
            for it in &module.items {
                collect_item_names(&it.kind, &mut defined);
            }
            self.register_module(&module);
            let output = self.stdout[out_mark..].to_string();
            return Ok(ReplReply {
                output,
                value: None,
                defined,
            });
        }

        let wrapped = format!("module __repl__\nfn __repl__() {{\n{trimmed}\n}}\n");
        let module = parse(&wrapped).map_err(|d| format_repl_diag(d, 2))?;
        let f = module
            .items
            .iter()
            .find_map(|it| match &it.kind {
                ItemKind::Fn(f) => Some(f),
                _ => None,
            })
            .ok_or_else(|| "无法把输入解析为语句或表达式".to_string())?;

        self.env_stack.push(env.clone());
        let base_temps = self.temps.len();
        let result: EvalResult<Option<Value>> = (|| {
            for s in &f.body.stmts {
                self.eval_stmt(&s.stmt, &env)?;
            }
            match &f.body.tail {
                Some(tail) => Ok(Some(self.eval_expr(tail, &env)?)),
                None => Ok(None),
            }
        })();
        self.temps.truncate(base_temps);
        self.env_stack.pop();
        let output = self.stdout[out_mark..].to_string();

        match result {
            Err(Signal::Error(e)) => Err(e),
            Err(_) => Err("求值被中断".to_string()),
            Ok(v) => {
                let value = match v {
                    Some(Value::Unit) => None,
                    Some(val) => Some(debug_value(&self.heap, &val)),
                    None => last_binding(&f.body, &env, &self.heap),
                };
                Ok(ReplReply {
                    output,
                    value,
                    defined: Vec::new(),
                })
            }
        }
    }

    /// 当前 REPL 顶层绑定（`name = value`，可变绑定带 `(var)`）。
    pub fn repl_bindings(&self) -> Vec<String> {
        let Some(env) = &self.repl_env else {
            return Vec::new();
        };
        env.visible_bindings()
            .iter()
            .map(|(n, v, m)| {
                format!(
                    "{n} = {}{}",
                    debug_value(&self.heap, v),
                    if *m { " (var)" } else { "" }
                )
            })
            .collect()
    }

    /// 清空 REPL 绑定（已定义的函数/类型保留）。
    pub fn repl_clear(&mut self) {
        self.repl_env = None;
    }

    /// 主动回收一次并让 REPL 顶层绑定作为根参与标记。
    pub fn repl_gc(&mut self) {
        if let Some(env) = self.repl_env.clone() {
            self.env_stack.push(env);
            self.collect_now();
            self.env_stack.pop();
        } else {
            self.collect_now();
        }
    }

    // ----------------------------- 调用与执行 -----------------------------

    fn call_function(&mut self, module: &str, f: &FnItem, args: &[Value]) -> EvalResult<Value> {
        let expected = f
            .params
            .iter()
            .filter(|p| !p.ghost && matches!(p.kind, ParamKind::Normal { .. }))
            .count();
        if args.len() == expected
            && self.debug.is_none()
            && self.breakpoints.is_empty()
            && matches!(self.step, StepMode::None)
        {
            let key = (module.to_string(), f.name.clone());
            if !self.vm_chunks.contains_key(&key) {
                let chunk = vm::compile_fn(module, f, &self.fns);
                Arc::make_mut(&mut self.vm_chunks).insert(key.clone(), chunk);
            }
            let chunks = Arc::clone(&self.vm_chunks);
            if let Some(Some(chunk)) = chunks.get(&key) {
                return self.run_chunk(chunk, args);
            }
        }
        let env = Env::new(module);
        let mut idx = 0usize;
        for p in &f.params {
            match &p.kind {
                ParamKind::Normal { name, .. } => {
                    if p.ghost {
                        env.define(name, Value::Unit, true);
                    } else {
                        let v = args.get(idx).cloned().ok_or_else(|| {
                            Signal::Error(format!(
                                "函数 `{}` 缺少参数 `{name}`（需要 {} 个实参，给了 {} 个）",
                                f.name,
                                f.params
                                    .iter()
                                    .filter(
                                        |p| !p.ghost && matches!(p.kind, ParamKind::Normal { .. })
                                    )
                                    .count(),
                                args.len()
                            ))
                        })?;
                        idx += 1;
                        env.define(name, v, true);
                    }
                }
                ParamKind::Receiver(_) => {}
            }
        }
        if idx < args.len() {
            return err(format!(
                "函数 `{}` 只接受 {} 个实参，给了 {} 个",
                f.name,
                idx,
                args.len()
            ));
        }
        let pushed = self.push_frame(&f.name, module, &f.params, &env, f.line);
        let r = self.eval_fn_body(f, &env);
        if pushed {
            self.call_stack.pop();
        }
        r
    }

    fn call_by_key(&mut self, key: &(String, String), args: &[Value]) -> EvalResult<Value> {
        let chunks = Arc::clone(&self.vm_chunks);
        if let Some(Some(chunk)) = chunks.get(key) {
            return self.run_chunk(chunk, args);
        }
        let f = self.fns.get(key).cloned().ok_or_else(|| {
            Signal::Error(format!("未定义的函数 `{}::{}`", key.0, key.1))
        })?;
        self.call_function(&key.0, &f, args)
    }

    fn call_method_fn(
        &mut self,
        module: &str,
        f: &FnItem,
        receiver: Value,
        args: &[Value],
    ) -> EvalResult<Value> {
        let env = Env::new(module);
        env.define("self", receiver, true);
        let mut idx = 0usize;
        for p in &f.params {
            match &p.kind {
                ParamKind::Normal { name, .. } => {
                    if p.ghost {
                        env.define(name, Value::Unit, true);
                    } else {
                        let v = args.get(idx).cloned().ok_or_else(|| {
                            Signal::Error(format!("方法 `{}` 缺少参数 `{name}`", f.name))
                        })?;
                        idx += 1;
                        env.define(name, v, true);
                    }
                }
                ParamKind::Receiver(_) => {}
            }
        }
        if idx < args.len() {
            return err(format!("方法 `{}` 实参过多", f.name));
        }
        let pushed = self.push_frame(&f.name, module, &f.params, &env, f.line);
        let r = self.eval_fn_body(f, &env);
        if pushed {
            self.call_stack.pop();
        }
        r
    }

    fn eval_fn_body(&mut self, f: &FnItem, env: &Env) -> EvalResult<Value> {
        match self.eval_block(&f.body, env) {
            Ok(v) => Ok(v),
            Err(Signal::Return(v)) => Ok(v),
            Err(other) => Err(other),
        }
    }

    fn eval_block(&mut self, block: &Block, parent: &Env) -> EvalResult<Value> {
        let env = parent.child();
        self.env_stack.push(env.clone());
        let result = self.eval_block_inner(block, &env);
        self.env_stack.pop();
        result
    }

    fn eval_block_inner(&mut self, block: &Block, env: &Env) -> EvalResult<Value> {
        for s in &block.stmts {
            self.before_stmt(s.line, env)?;
            self.eval_stmt(&s.stmt, env)?;
        }
        if let Some(tail) = &block.tail {
            if let Some(line) = block.tail_line {
                self.before_stmt(line, env)?;
            }
            self.eval_expr(tail, env)
        } else {
            Ok(Value::Unit)
        }
    }

    fn eval_stmt(&mut self, stmt: &Stmt, env: &Env) -> EvalResult<()> {
        match stmt {
            Stmt::Let { pat, init, .. } => {
                let v = self.eval_expr(init, env)?;
                self.bind_pattern_into(env, pat, v, false)
            }
            Stmt::Var { pat, init, .. } => {
                let v = match init {
                    Some(e) => self.eval_expr(e, env)?,
                    None => Value::Unit,
                };
                self.bind_pattern_into(env, pat, v, true)
            }
            Stmt::Assign { target, op, value } => {
                let base = self.temps.len();
                let rhs = self.eval_expr(value, env)?;
                // 赋值目标里可能含调用（如 `a[f()] = x`），右侧值在求目标期间必须保活。
                self.temps.push(rhs.clone());
                let r = self.assign_place(target, op, rhs, env);
                self.temps.truncate(base);
                r
            }
            Stmt::While { cond, body, .. } => {
                loop {
                    self.safepoint();
                    let c = self.eval_expr(cond, env)?;
                    if !as_bool(&c).map_err(Signal::Error)? {
                        break;
                    }
                    match self.eval_block(body, env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            Stmt::WhileLet { pat, value, body } => {
                loop {
                    self.safepoint();
                    let v = self.eval_expr(value, env)?;
                    let mut binds = HashMap::new();
                    if !match_pattern(pat, &v, &self.heap, &mut binds) {
                        break;
                    }
                    let loop_env = env.child();
                    for (k, val) in binds {
                        loop_env.define(&k, val, false);
                    }
                    self.env_stack.push(loop_env.clone());
                    let r = self.eval_block(body, &loop_env);
                    self.env_stack.pop();
                    match r {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            Stmt::ForIn { pat, iter, body } => {
                let base = self.temps.len();
                let iterable = self.eval_expr(iter, env)?;
                if let Value::Chan(cid) = iterable {
                    let ch = Self::lookup_chan(cid)?;
                    let may_block = self.chan_may_block();
                    let mut result: EvalResult<()> = Ok(());
                    loop {
                        self.safepoint();
                        let Some(item) = ch.recv(may_block) else {
                            break;
                        };
                        let loop_env = env.child();
                        if let Err(e) = self.bind_pattern_into(&loop_env, pat, item, true) {
                            result = Err(e);
                            break;
                        }
                        match self.eval_block(body, &loop_env) {
                            Ok(_) => {}
                            Err(Signal::Break) => break,
                            Err(Signal::Continue) => continue,
                            Err(other) => {
                                result = Err(other);
                                break;
                            }
                        }
                    }
                    self.temps.truncate(base);
                    return result;
                }
                let items = self.iter_values(iterable)?;
                // 整个迭代序列在循环期间都必须保活（循环体可能触发 GC）。
                self.temps.extend(items.iter().cloned());
                let mut result: EvalResult<()> = Ok(());
                for item in &items {
                    self.safepoint();
                    let loop_env = env.child();
                    if let Err(e) = self.bind_pattern_into(&loop_env, pat, item.clone(), true) {
                        result = Err(e);
                        break;
                    }
                    match self.eval_block(body, &loop_env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => {
                            result = Err(other);
                            break;
                        }
                    }
                }
                self.temps.truncate(base);
                result
            }
            Stmt::ForC {
                init_name,
                init,
                cond,
                step_name,
                step_op,
                step,
                body,
            } => {
                let loop_env = env.child();
                let init_val = self.eval_expr(init, env)?;
                loop_env.define(init_name, init_val, true);
                self.env_stack.push(loop_env.clone());
                let result = (|| -> EvalResult<()> {
                    loop {
                        self.safepoint();
                        let c = self.eval_expr(cond, &loop_env)?;
                        if !as_bool(&c).map_err(Signal::Error)? {
                            break;
                        }
                        match self.eval_block(body, &loop_env) {
                            Ok(_) => {}
                            Err(Signal::Break) => break,
                            Err(Signal::Continue) => {}
                            Err(other) => return Err(other),
                        }
                        let cur = loop_env.get(step_name).ok_or_else(|| {
                            Signal::Error(format!("未定义的循环变量 `{step_name}`"))
                        })?;
                        let rhs = self.eval_expr(step, &loop_env)?;
                        let new = if step_op == "=" {
                            rhs
                        } else {
                            self.apply_binary_op(&step_op[..step_op.len() - 1], cur, rhs)?
                        };
                        loop_env.assign(step_name, new).map_err(Signal::Error)?;
                    }
                    Ok(())
                })();
                self.env_stack.pop();
                result
            }
            Stmt::Expr(e) => {
                self.eval_expr(e, env)?;
                Ok(())
            }
        }
    }

    fn iter_values(&mut self, v: Value) -> EvalResult<Vec<Value>> {
        match v {
            Value::Array(id) | Value::Vec(id) => Ok(self.heap.seq_items(id).clone()),
            Value::Str(s) => Ok(s.chars().map(Value::Char).collect()),
            Value::Enum {
                name,
                variant,
                payload,
            } if name == "Option" => {
                if variant == "Some" {
                    if let Payload::Tuple(items) = self.heap.payload(payload) {
                        return Ok(items.clone());
                    }
                }
                Ok(Vec::new())
            }
            Value::Range {
                start,
                end,
                inclusive,
            } => {
                let stop = if inclusive { end + 1 } else { end };
                if stop < start {
                    return Ok(Vec::new());
                }
                let mut out = Vec::with_capacity((stop - start) as usize);
                let mut i = start;
                while i < stop {
                    out.push(Value::Int(i));
                    i += 1;
                }
                Ok(out)
            }
            Value::Chan(id) => {
                let ch = Self::lookup_chan(id)?;
                let mut out = Vec::new();
                while let Some(item) = ch.recv(false) {
                    out.push(item);
                }
                Ok(out)
            }
            other => err(format!("不可迭代的类型 {}", other.type_name())),
        }
    }

    // ------------------------------- 表达式 -------------------------------

    fn eval_expr(&mut self, expr: &Expr, env: &Env) -> EvalResult<Value> {
        match expr {
            Expr::Int(s) => {
                Ok(Value::Int(parse_int_lit(s).map_err(|e| {
                    Signal::Error(format!("整数字面量 `{s}`: {e}"))
                })?))
            }
            Expr::Float(s) => {
                Ok(Value::Float(parse_float_lit(s).map_err(|e| {
                    Signal::Error(format!("浮点字面量 `{s}`: {e}"))
                })?))
            }
            Expr::Str(raw) => self.eval_string(raw, env),
            Expr::Char(c) => Ok(Value::Char(*c)),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Unit => Ok(Value::Unit),
            Expr::Path(name) => self.eval_path(name, env),
            Expr::Unary { op, expr } => {
                if op == "&" || op == "&mut" || op == "*" {
                    return self.eval_expr(expr, env);
                }
                let v = self.eval_expr(expr, env)?;
                match op.as_str() {
                    "!" => match v {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        Value::Int(i) => Ok(Value::Int(!i)),
                        other => err(format!("`!` 不支持 {}", other.type_name())),
                    },
                    "-" => match v {
                        Value::Int(i) => Ok(Value::Int(-i)),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        other => err(format!("`-` 不支持 {}", other.type_name())),
                    },
                    other => err(format!("未知一元运算符 `{other}`")),
                }
            }
            Expr::Binary { op, lhs, rhs } => {
                // 短路逻辑
                if op == "&&" {
                    let l = self.eval_expr(lhs, env)?;
                    if !as_bool(&l).map_err(Signal::Error)? {
                        return Ok(Value::Bool(false));
                    }
                    let r = self.eval_expr(rhs, env)?;
                    return Ok(Value::Bool(as_bool(&r).map_err(Signal::Error)?));
                }
                if op == "||" {
                    let l = self.eval_expr(lhs, env)?;
                    if as_bool(&l).map_err(Signal::Error)? {
                        return Ok(Value::Bool(true));
                    }
                    let r = self.eval_expr(rhs, env)?;
                    return Ok(Value::Bool(as_bool(&r).map_err(Signal::Error)?));
                }
                let base = self.temps.len();
                let l = self.eval_expr(lhs, env)?;
                // 求右侧前先保活左侧值。
                self.temps.push(l.clone());
                let r = self.eval_expr(rhs, env)?;
                let out = if op == ".." || op == "..=" {
                    let start = as_int(&l).map_err(Signal::Error)?;
                    let end = as_int(&r).map_err(Signal::Error)?;
                    Ok(Value::Range {
                        start,
                        end,
                        inclusive: op == "..=",
                    })
                } else {
                    self.apply_binary_op(op, l, r)
                };
                self.temps.truncate(base);
                out
            }
            Expr::Cast { expr, ty } => {
                let v = self.eval_expr(expr, env)?;
                cast_value(&v, ty)
            }
            Expr::Call { callee, args } => {
                let base = self.temps.len();
                // `eval_args` 会把每个实参压入 temps，直到本次调用结束。
                let arg_vals = self.eval_args(args, env)?;
                let r = match &**callee {
                    Expr::Path(path) => self.call_path(path, arg_vals, env),
                    other => match self.eval_expr(other, env) {
                        Ok(Value::Closure(cid)) => self.call_closure(cid, &arg_vals),
                        Ok(v) => err(format!("不可调用的值 {}", v.type_name())),
                        Err(e) => Err(e),
                    },
                };
                self.temps.truncate(base);
                r
            }
            Expr::MethodCall { recv, name, args } => {
                let base = self.temps.len();
                let recv_val = self.eval_expr(recv, env)?;
                self.temps.push(recv_val.clone());
                let arg_vals = self.eval_args(args, env)?;
                let r = self.call_method(recv_val, name, &arg_vals);
                self.temps.truncate(base);
                r
            }
            Expr::Field { recv, name } => {
                let base = self.eval_expr(recv, env)?;
                self.get_field(&base, name)
            }
            Expr::TupleIndex { recv, index } => {
                let base = self.eval_expr(recv, env)?;
                let idx: usize = index
                    .parse()
                    .map_err(|_| Signal::Error(format!("非法元组索引 `{index}`")))?;
                match base {
                    Value::Tuple(items) => items
                        .get(idx)
                        .cloned()
                        .ok_or_else(|| Signal::Error(format!("元组索引 {idx} 越界"))),
                    other => err(format!("{} 不能用 .{} 索引", other.type_name(), idx)),
                }
            }
            Expr::Index { recv, index } => {
                let base = self.temps.len();
                let base_val = self.eval_expr(recv, env)?;
                self.temps.push(base_val.clone());
                let idx = self.eval_expr(index, env)?;
                let r = self.index_value(&base_val, &idx);
                self.temps.truncate(base);
                r
            }
            Expr::Try(inner) => {
                let v = self.eval_expr(inner, env)?;
                match &v {
                    Value::Enum {
                        name,
                        variant,
                        payload,
                    } if name == "Result" || name == "Option" => {
                        if variant == "Ok" || variant == "Some" {
                            if let Payload::Tuple(items) = self.heap.payload(*payload) {
                                if let Some(first) = items.first() {
                                    return Ok(first.clone());
                                }
                            }
                            err(format!("内部错误：{variant} 没有载荷"))
                        } else {
                            Err(Signal::Return(v))
                        }
                    }
                    other => err(format!(
                        "`?` 需要 Result 或 Option，得到 {}",
                        other.type_name()
                    )),
                }
            }
            Expr::Block(b) => self.eval_block(b, env),
            Expr::Loop(body) => {
                loop {
                    self.safepoint();
                    match self.eval_block(body, env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(Value::Unit)
            }
            Expr::If { cond, then, else_ } => {
                let c = self.eval_expr(cond, env)?;
                if as_bool(&c).map_err(Signal::Error)? {
                    self.eval_block(then, env)
                } else if let Some(e) = else_ {
                    self.eval_expr(e, env)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::IfLet {
                pat,
                value,
                then,
                else_,
            } => {
                let v = self.eval_expr(value, env)?;
                let mut binds = HashMap::new();
                if match_pattern(pat, &v, &self.heap, &mut binds) {
                    let bound = env.child();
                    for (k, val) in binds {
                        bound.define(&k, val, false);
                    }
                    self.eval_block(then, &bound)
                } else if let Some(e) = else_ {
                    self.eval_expr(e, env)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Match { scrutinee, arms } => {
                let base = self.temps.len();
                let v = self.eval_expr(scrutinee, env)?;
                self.temps.push(v.clone());
                let r = self.eval_match(&v, arms, env);
                self.temps.truncate(base);
                r
            }
            Expr::Array(elems) => {
                let base = self.temps.len();
                let mut vals = Vec::with_capacity(elems.len());
                for e in elems {
                    let v = self.eval_expr(e, env)?;
                    self.temps.push(v.clone());
                    vals.push(v);
                }
                let arr = self.mk_array(vals);
                self.temps.truncate(base);
                Ok(arr)
            }
            Expr::ArrayRepeat { value, len } => {
                let base = self.temps.len();
                let v = self.eval_expr(value, env)?;
                self.temps.push(v.clone());
                let n = as_int(&self.eval_expr(len, env)?).map_err(Signal::Error)?;
                if n < 0 {
                    self.temps.truncate(base);
                    return err("数组重复长度不能为负");
                }
                let arr = self.mk_array(vec![v; n as usize]);
                self.temps.truncate(base);
                Ok(arr)
            }
            Expr::Tuple(elems) => {
                let base = self.temps.len();
                let mut vals = Vec::with_capacity(elems.len());
                for e in elems {
                    let v = self.eval_expr(e, env)?;
                    self.temps.push(v.clone());
                    vals.push(v);
                }
                self.temps.truncate(base);
                Ok(Value::Tuple(vals))
            }
            Expr::StructLit { path, fields } => self.eval_struct_lit(path, fields, env),
            Expr::Unsafe { body, .. } => self.eval_block(body, env),
            Expr::Scope(block) => {
                self.task_handles.push(Vec::new());
                let result = self.eval_block(block, env);
                let join_err = self.join_scope_tasks();
                match result {
                    Ok(v) => match join_err {
                        Some(e) => err(e),
                        None => Ok(v),
                    },
                    Err(e) => Err(e),
                }
            }
            Expr::Spawn(inner) => {
                if self.spawn_depth >= 8 {
                    return err("spawn 嵌套深度超过上限 8".to_string());
                }
                let captured = env.clone();
                self.mark_shared_chans(&captured);
                let spec = self.child_spec();
                let inner = (**inner).clone();
                self.active_tasks.fetch_add(1, Ordering::SeqCst);
                let active = Arc::clone(&self.active_tasks);
                let handle = thread::spawn(move || {
                    let _guard = ActiveTaskGuard(active);
                    let mut child = spec.into_interp()?;
                    match child.eval_expr(&inner, &captured) {
                        Ok(_) => Ok(child.stdout),
                        Err(Signal::Error(e)) => Err(e),
                        // 控制流信号不跨任务传播。
                        Err(_) => Ok(child.stdout),
                    }
                });
                if let Some(frame) = self.task_handles.last_mut() {
                    frame.push(handle);
                } else {
                    let _ = handle.join();
                }
                Ok(Value::Unit)
            }
            Expr::Quant { kind, .. } => err(format!("`{kind}` 是规格表达式，不能直接求值")),
            Expr::Closure { params, body } => {
                Ok(self.mk_closure(params.clone(), (**body).clone(), env.clone()))
            }
            Expr::Return(v) => {
                let val = match v {
                    Some(e) => self.eval_expr(e, env)?,
                    None => Value::Unit,
                };
                Err(Signal::Return(val))
            }
            Expr::Break => Err(Signal::Break),
            Expr::Continue => Err(Signal::Continue),
        }
    }

    fn eval_match(&mut self, v: &Value, arms: &[MatchArm], env: &Env) -> EvalResult<Value> {
        for arm in arms {
            let mut binds = HashMap::new();
            if !match_pattern(&arm.pat, v, &self.heap, &mut binds) {
                continue;
            }
            let arm_env = env.child();
            for (k, val) in binds {
                arm_env.define(&k, val, false);
            }
            self.env_stack.push(arm_env.clone());
            let outcome = (|| -> Result<Option<Value>, Signal> {
                if let Some(g) = &arm.guard {
                    let gv = self.eval_expr(g, &arm_env)?;
                    if !as_bool(&gv).map_err(Signal::Error)? {
                        return Ok(None);
                    }
                }
                self.eval_expr(&arm.body, &arm_env).map(Some)
            })();
            self.env_stack.pop();
            match outcome {
                Ok(Some(val)) => return Ok(val),
                Ok(None) => continue,
                Err(e) => return Err(e),
            }
        }
        err(format!(
            "match 没有匹配的分支（值：{}）",
            debug_value(&self.heap, v)
        ))
    }

    /// 求值实参列表；每个实参结果都会压入 `temps`（保活到调用方截断）。
    fn eval_args(&mut self, args: &[Expr], env: &Env) -> EvalResult<Vec<Value>> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            let v = self.eval_expr(a, env)?;
            self.temps.push(v.clone());
            vals.push(v);
        }
        Ok(vals)
    }

    /// 解析枚举变体路径：`Enum::Variant` 或 `mod::Enum::Variant`（依赖模块枚举按最后
    /// 两段定位已登记的枚举名与变体名）。
    fn resolve_enum_variant(&self, path: &str) -> Option<(String, String)> {
        let (prefix, variant) = path.rsplit_once("::")?;
        if let Some(vars) = self.enums.get(prefix) {
            if vars.contains_key(variant) {
                return Some((prefix.to_string(), variant.to_string()));
            }
        }
        let enum_name = prefix.rsplit("::").next().unwrap_or(prefix);
        if let Some(vars) = self.enums.get(enum_name) {
            if vars.contains_key(variant) {
                return Some((enum_name.to_string(), variant.to_string()));
            }
        }
        None
    }

    fn eval_path(&mut self, path: &str, env: &Env) -> EvalResult<Value> {
        if let Some(v) = env.get(path) {
            return Ok(v);
        }
        if path == "None" {
            return Ok(self.mk_none());
        }
        // 枚举单元变体，如 `Shape::Dot` / `mod::Shape::Dot`
        if let Some((ename, vname)) = self.resolve_enum_variant(path) {
            return Ok(self.mk_unit_enum(&ename, &vname));
        }
        if let Some((ename, vname)) = path.split_once("::") {
            if let Some(c) = self
                .consts
                .get(&(ename.to_string(), vname.to_string()))
                .cloned()
            {
                return self.eval_const(ename, &c);
            }
        }
        if let Some(c) = self
            .consts
            .get(&(env.module.clone(), path.to_string()))
            .cloned()
        {
            return self.eval_const(&env.module, &c);
        }
        err(format!("未定义的名称 `{path}`"))
    }

    fn eval_const(&mut self, module: &str, c: &ConstItem) -> EvalResult<Value> {
        let env = Env::new(module);
        self.eval_expr(&c.value, &env)
    }

    fn eval_struct_lit(
        &mut self,
        path: &str,
        fields: &[(String, Option<Expr>)],
        env: &Env,
    ) -> EvalResult<Value> {
        let base = self.temps.len();
        let mut vals: Vec<(String, Value)> = Vec::with_capacity(fields.len());
        let result = (|| -> EvalResult<Value> {
            for (name, opt) in fields {
                let v = match opt {
                    Some(e) => self.eval_expr(e, env)?,
                    None => env.get(name).ok_or_else(|| {
                        Signal::Error(format!("字段简写 `{name}` 未找到同名变量"))
                    })?,
                };
                self.temps.push(v.clone());
                vals.push((name.clone(), v));
            }
            if let Some((ename, vname)) = self.resolve_enum_variant(path) {
                if let Some(vf) = self.enums.get(&ename).and_then(|m| m.get(&vname)).cloned() {
                    let payload = match vf {
                        VariantFields::Struct(_) => Payload::Struct(vals),
                        VariantFields::Tuple(_) => {
                            Payload::Tuple(vals.into_iter().map(|(_, v)| v).collect())
                        }
                        VariantFields::Unit => Payload::Unit,
                    };
                    return Ok(self.mk_enum(&ename, &vname, payload));
                }
            }
            if let Some(order) = self.structs.get(path).cloned() {
                let mut ordered = Vec::new();
                for fname in order {
                    if let Some((_, v)) = vals.iter().find(|(n, _)| n == &fname) {
                        ordered.push((fname, v.clone()));
                    }
                }
                for (n, v) in vals {
                    if !ordered.iter().any(|(on, _)| on == &n) {
                        ordered.push((n, v));
                    }
                }
                return Ok(self.mk_struct(path, ordered));
            }
            Ok(self.mk_struct(path, vals))
        })();
        self.temps.truncate(base);
        result
    }

    fn call_path(&mut self, path: &str, args: Vec<Value>, env: &Env) -> EvalResult<Value> {
        if let Some(Value::Closure(cid)) = env.get(path) {
            return self.call_closure(cid, &args);
        }
        self.call_builtin_path(path, args, &env.module)
    }

    /// 内建 / 构造路径调用（不查局部闭包）；VM 的 `CallPath` 指令复用同一实现。
    fn call_builtin_path(
        &mut self,
        path: &str,
        args: Vec<Value>,
        module: &str,
    ) -> EvalResult<Value> {
        match path {
            "println" | "print" | "eprintln" => {
                let mut s = String::new();
                for (i, v) in args.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    s.push_str(&display_value(&self.heap, v));
                }
                if path == "eprintln" {
                    self.stderr.push_str(&s);
                    self.stderr.push('\n');
                } else {
                    self.stdout.push_str(&s);
                    if path == "println" {
                        self.stdout.push('\n');
                    }
                }
                return Ok(Value::Unit);
            }
            "args" => {
                if !args.is_empty() {
                    return err("args 不接受参数");
                }
                let vals: Vec<Value> = self
                    .script_args
                    .iter()
                    .map(|s| Value::Str(s.clone()))
                    .collect();
                return Ok(self.mk_vec(vals));
            }
            "read_file" => {
                let Some(Value::Str(path)) = args.first() else {
                    return err("read_file 需要字符串路径");
                };
                let path = path.clone();
                return match fs::read_to_string(&path) {
                    Ok(content) => Ok(self.mk_ok(Value::Str(content))),
                    Err(e) => Ok(self.mk_err(Value::Str(e.to_string()))),
                };
            }
            "write_file" => {
                let (Some(Value::Str(path)), Some(Value::Str(content))) =
                    (args.first(), args.get(1))
                else {
                    return err("write_file 需要字符串路径与内容");
                };
                let (path, content) = (path.clone(), content.clone());
                return match fs::write(&path, content) {
                    Ok(()) => Ok(self.mk_ok(Value::Unit)),
                    Err(e) => Ok(self.mk_err(Value::Str(e.to_string()))),
                };
            }
            "panic" => {
                let msg = args
                    .first()
                    .map(|v| display_value(&self.heap, v))
                    .unwrap_or_else(|| "panic".to_string());
                return Err(Signal::Error(format!("panic: {msg}")));
            }
            "assert" => {
                let ok = args
                    .first()
                    .map(as_bool)
                    .transpose()
                    .map_err(Signal::Error)?
                    .unwrap_or(false);
                if !ok {
                    return Err(Signal::Error("assert 失败".to_string()));
                }
                return Ok(Value::Unit);
            }
            "Some" => {
                let v = args.into_iter().next().unwrap_or(Value::Unit);
                return Ok(self.mk_some(v));
            }
            "Ok" | "Err" => {
                let v = args.into_iter().next().unwrap_or(Value::Unit);
                return Ok(if path == "Ok" {
                    self.mk_ok(v)
                } else {
                    self.mk_err(v)
                });
            }
            "Chan::new" => {
                let cap = args
                    .first()
                    .map(as_int)
                    .transpose()
                    .map_err(Signal::Error)?
                    .unwrap_or(0)
                    .max(0) as usize;
                return Ok(self.mk_chan(cap));
            }
            "Vec::new" => return Ok(self.mk_vec(Vec::new())),
            "Map::new" => {
                if !args.is_empty() {
                    return err("Map::new 不接受参数");
                }
                return Ok(self.mk_map(Vec::new()));
            }
            "Set::new" => {
                if !args.is_empty() {
                    return err("Set::new 不接受参数");
                }
                return Ok(self.mk_set(Vec::new()));
            }
            "Vec::with_capacity" => {
                if let Some(cap) = args.first() {
                    let n = as_int(cap).map_err(Signal::Error)?;
                    if n < 0 {
                        return err("Vec::with_capacity 的容量不能为负");
                    }
                }
                return Ok(self.mk_vec(Vec::new()));
            }
            "String::new" => return Ok(Value::Str(String::new())),
            "String::from" => {
                return match args.first() {
                    Some(Value::Str(s)) => Ok(Value::Str(s.clone())),
                    Some(other) => err(format!(
                        "String::from 需要字符串参数，得到 {}",
                        other.type_name()
                    )),
                    None => err("String::from 缺少参数"),
                };
            }
            "min" | "max" => {
                let a = args
                    .first()
                    .ok_or_else(|| Signal::Error(format!("{path} 缺少参数")))?;
                let b = args
                    .get(1)
                    .ok_or_else(|| Signal::Error(format!("{path} 缺少参数")))?;
                let pick = |x: f64, y: f64| -> Value {
                    Value::Float(if path == "min" { x.min(y) } else { x.max(y) })
                };
                return match (a, b) {
                    (Value::Int(x), Value::Int(y)) => Ok(Value::Int(if path == "min" {
                        (*x).min(*y)
                    } else {
                        (*x).max(*y)
                    })),
                    (Value::Float(x), Value::Float(y)) => Ok(pick(*x, *y)),
                    (Value::Int(x), Value::Float(y)) => Ok(pick(*x as f64, *y)),
                    (Value::Float(x), Value::Int(y)) => Ok(pick(*x, *y as f64)),
                    _ => err("min/max 只支持数值参数"),
                };
            }
            "abs" => {
                return match args.first() {
                    Some(Value::Int(i)) => Ok(Value::Int(i.wrapping_abs())),
                    Some(Value::Float(f)) => Ok(Value::Float(f.abs())),
                    Some(other) => {
                        err(format!("abs 的参数必须是数值，得到 {}", other.type_name()))
                    }
                    None => err("abs 缺少参数"),
                };
            }
            "sqrt" | "floor" | "ceil" | "round" | "trunc" => {
                let x = match args.first() {
                    Some(Value::Int(i)) => *i as f64,
                    Some(Value::Float(f)) => *f,
                    Some(other) => {
                        return err(format!(
                            "{path} 的参数必须是数值，得到 {}",
                            other.type_name()
                        ))
                    }
                    None => return err(format!("{path} 缺少参数")),
                };
                let y = match path {
                    "sqrt" => x.sqrt(),
                    "floor" => x.floor(),
                    "ceil" => x.ceil(),
                    "round" => x.round(),
                    _ => x.trunc(),
                };
                return Ok(Value::Float(y));
            }
            _ => {}
        }

        // 枚举变体构造，如 `Shape::Circle(1)` / `mod::Shape::Circle(1)`
        if let Some((ename, vname)) = self.resolve_enum_variant(path) {
            let vf = self
                .enums
                .get(&ename)
                .and_then(|vars| vars.get(&vname))
                .cloned();
            if let Some(vf) = vf {
                let payload = match vf {
                    VariantFields::Tuple(_) => Payload::Tuple(args),
                    VariantFields::Unit => Payload::Unit,
                    VariantFields::Struct(_) => Payload::Tuple(args),
                };
                return Ok(self.mk_enum(&ename, &vname, payload));
            }
        }
        if let Some((prefix, name)) = path.split_once("::") {
            if let Some(f) = self
                .fns
                .get(&(prefix.to_string(), name.to_string()))
                .cloned()
            {
                return self.call_function(prefix, &f, &args);
            }
            // 关联函数（impl 中没有 self 接收者的方法），如 `Point::new(1, 2)`
            if let Some(MethodEntry { module, f }) = self
                .methods
                .get(&(prefix.to_string(), name.to_string()))
                .cloned()
            {
                let has_receiver = f
                    .params
                    .iter()
                    .any(|p| matches!(p.kind, ParamKind::Receiver(_)));
                if !has_receiver {
                    return self.call_function(&module, &f, &args);
                }
            }
            return err(format!("未定义的函数 `{path}`"));
        }

        if let Some(f) = self
            .fns
            .get(&(module.to_string(), path.to_string()))
            .cloned()
        {
            return self.call_function(module, &f, &args);
        }
        err(format!("未定义的函数 `{path}`"))
    }

    fn call_closure(&mut self, cid: ObjId, args: &[Value]) -> EvalResult<Value> {
        let (params, body, cenv) = {
            let c = self.heap.closure(cid);
            (c.params.clone(), c.body.clone(), c.env.clone())
        };
        if args.len() != params.len() {
            return err(format!(
                "闭包需要 {} 个参数，给了 {} 个",
                params.len(),
                args.len()
            ));
        }
        let env = cenv.child();
        for ((name, _), v) in params.iter().zip(args.iter()) {
            env.define(name, v.clone(), true);
        }
        self.env_stack.push(env.clone());
        let pnames: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
        let pushed = self.push_frame_raw("<closure>", &env.module, pnames, &env, 0);
        let r = match self.eval_expr(&body, &env) {
            Ok(v) => Ok(v),
            Err(Signal::Return(v)) => Ok(v),
            Err(other) => Err(other),
        };
        if pushed {
            self.call_stack.pop();
        }
        self.env_stack.pop();
        r
    }

    fn call_method(&mut self, recv: Value, name: &str, args: &[Value]) -> EvalResult<Value> {
        match &recv {
            Value::Str(s) => match name {
                "len" => return Ok(Value::Int(s.chars().count() as i64)),
                "is_empty" => return Ok(Value::Bool(s.is_empty())),
                "trim_start" => return Ok(Value::Str(s.trim_start().to_string())),
                "trim_end" => return Ok(Value::Str(s.trim_end().to_string())),
                "chars" => {
                    let items: Vec<Value> = s.chars().map(Value::Char).collect();
                    return Ok(self.mk_array(items));
                }
                "lines" => {
                    let items: Vec<Value> = s
                        .lines()
                        .map(|l| Value::Str(l.to_string()))
                        .collect();
                    return Ok(self.mk_array(items));
                }
                "split_whitespace" => {
                    let items: Vec<Value> = s
                        .split_whitespace()
                        .map(|p| Value::Str(p.to_string()))
                        .collect();
                    return Ok(self.mk_array(items));
                }
                "char_at" => {
                    let idx = match args.first() {
                        Some(v) => as_int(v).map_err(Signal::Error)?,
                        None => return err("char_at 缺少下标"),
                    };
                    if idx < 0 {
                        return Ok(self.mk_none());
                    }
                    return Ok(match s.chars().nth(idx as usize) {
                        Some(c) => self.mk_some(Value::Char(c)),
                        None => self.mk_none(),
                    });
                }
                "slice" => {
                    let start = match args.first() {
                        Some(v) => as_int(v).map_err(Signal::Error)?,
                        None => return err("slice 缺少起始下标"),
                    };
                    let end = match args.get(1) {
                        Some(v) => as_int(v).map_err(Signal::Error)?,
                        None => return err("slice 缺少结束下标"),
                    };
                    let total = s.chars().count() as i64;
                    let a = start.clamp(0, total) as usize;
                    let b = end.clamp(0, total) as usize;
                    let sub: String = if b <= a {
                        String::new()
                    } else {
                        s.chars().skip(a).take(b - a).collect()
                    };
                    return Ok(Value::Str(sub));
                }
                "find" => {
                    let needle = args
                        .first()
                        .ok_or_else(|| Signal::Error("find 缺少参数".to_string()))?;
                    let pos = match needle {
                        Value::Str(t) => s.find(t.as_str()).map(|b| s[..b].chars().count() as i64),
                        Value::Char(c) => s.find(*c).map(|b| s[..b].chars().count() as i64),
                        other => {
                            return err(format!(
                                "find 的参数必须是字符串或字符，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    return Ok(match pos {
                        Some(i) => self.mk_some(Value::Int(i)),
                        None => self.mk_none(),
                    });
                }
                "replace" => {
                    let from = args
                        .first()
                        .ok_or_else(|| Signal::Error("replace 缺少被替换内容".to_string()))?;
                    let to = match args.get(1) {
                        Some(Value::Str(t)) => t.clone(),
                        Some(other) => {
                            return err(format!(
                                "replace 的替换文本必须是字符串，得到 {}",
                                other.type_name()
                            ))
                        }
                        None => return err("replace 缺少替换文本"),
                    };
                    let out = match from {
                        Value::Str(f) => s.replace(f.as_str(), &to),
                        Value::Char(c) => s.replace(*c, &to),
                        other => {
                            return err(format!(
                                "replace 的被替换内容必须是字符串或字符，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    return Ok(Value::Str(out));
                }
                "split" => {
                    let sep = args
                        .first()
                        .ok_or_else(|| Signal::Error("split 缺少分隔符".to_string()))?;
                    let parts: Vec<Value> = match sep {
                        Value::Str(x) if x.is_empty() => {
                            s.chars().map(|c| Value::Str(c.to_string())).collect()
                        }
                        Value::Str(x) => s.split(x.as_str()).map(|p| Value::Str(p.to_string())).collect(),
                        Value::Char(c) => s.split(*c).map(|p| Value::Str(p.to_string())).collect(),
                        other => {
                            return err(format!(
                                "split 分隔符必须是字符串或字符，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    return Ok(self.mk_array(parts));
                }
                "parse_i64" => {
                    return Ok(match s.trim().parse::<i64>() {
                        Ok(v) => self.mk_ok(Value::Int(v)),
                        Err(e) => self.mk_err(Value::Str(format!("{e}"))),
                    });
                }
                "parse_f64" => {
                    return Ok(match s.trim().parse::<f64>() {
                        Ok(v) => self.mk_ok(Value::Float(v)),
                        Err(e) => self.mk_err(Value::Str(format!("{e}"))),
                    });
                }
                "as_bytes" => {
                    let bytes: Vec<Value> =
                        s.as_bytes().iter().map(|b| Value::Int(*b as i64)).collect();
                    return Ok(self.mk_array(bytes));
                }
                "to_string" | "as_str" => return Ok(Value::Str(s.clone())),
                "trim" => return Ok(Value::Str(s.trim().to_string())),
                "to_lowercase" => return Ok(Value::Str(s.to_lowercase())),
                "to_uppercase" => return Ok(Value::Str(s.to_uppercase())),
                "repeat" => {
                    let n = args
                        .first()
                        .ok_or_else(|| Signal::Error("repeat 缺少次数".to_string()))?;
                    let n = as_int(n).map_err(Signal::Error)?;
                    if n < 0 {
                        return err("repeat 次数不能为负");
                    }
                    return Ok(Value::Str(s.repeat(n as usize)));
                }
                "contains" | "starts_with" | "ends_with" => {
                    let needle = args
                        .first()
                        .ok_or_else(|| Signal::Error(format!("{name} 缺少参数")))?;
                    let ok = match needle {
                        Value::Str(t) => match name {
                            "contains" => s.contains(t.as_str()),
                            "starts_with" => s.starts_with(t.as_str()),
                            _ => s.ends_with(t.as_str()),
                        },
                        Value::Char(c) => match name {
                            "contains" => s.contains(*c),
                            "starts_with" => s.starts_with(*c),
                            _ => s.ends_with(*c),
                        },
                        other => {
                            return err(format!(
                                "{name} 的参数必须是字符串或字符，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    return Ok(Value::Bool(ok));
                }
                _ => {}
            },
            Value::Int(i) => match name {
                "abs" => return Ok(Value::Int(i.wrapping_abs())),
                "to_string" => return Ok(Value::Str(i.to_string())),
                "count_ones" => return Ok(Value::Int(i.count_ones() as i64)),
                "pow" => {
                    let e = args
                        .first()
                        .ok_or_else(|| Signal::Error("pow 缺少指数".to_string()))?;
                    let e = as_int(e).map_err(Signal::Error)?;
                    if e < 0 {
                        return err("整数 pow 的指数不能为负");
                    }
                    return Ok(Value::Int(i.wrapping_pow(e as u32)));
                }
                "min" | "max" => {
                    let other = args
                        .first()
                        .ok_or_else(|| Signal::Error(format!("{name} 缺少参数")))?;
                    let o = as_int(other).map_err(Signal::Error)?;
                    return Ok(Value::Int(if name == "min" { (*i).min(o) } else { (*i).max(o) }));
                }
                _ => {}
            },
            Value::Bool(b) => {
                if name == "to_string" {
                    return Ok(Value::Str(b.to_string()));
                }
            }
            Value::Float(f) => {
                let f = *f;
                let num_arg = |k: usize| -> Result<f64, Signal> {
                    match args.get(k) {
                        Some(Value::Float(x)) => Ok(*x),
                        Some(Value::Int(x)) => Ok(*x as f64),
                        Some(other) => Err(Signal::Error(format!(
                            "{name} 的参数必须是数值，得到 {}",
                            other.type_name()
                        ))),
                        None => Err(Signal::Error(format!("{name} 缺少参数"))),
                    }
                };
                match name {
                    "to_string" => return Ok(Value::Str(format!("{f}"))),
                    "abs" => return Ok(Value::Float(f.abs())),
                    "sqrt" => return Ok(Value::Float(f.sqrt())),
                    "floor" => return Ok(Value::Float(f.floor())),
                    "ceil" => return Ok(Value::Float(f.ceil())),
                    "round" => return Ok(Value::Float(f.round())),
                    "trunc" => return Ok(Value::Float(f.trunc())),
                    "fract" => return Ok(Value::Float(f.fract())),
                    "signum" => return Ok(Value::Float(f.signum())),
                    "sin" => return Ok(Value::Float(f.sin())),
                    "cos" => return Ok(Value::Float(f.cos())),
                    "tan" => return Ok(Value::Float(f.tan())),
                    "asin" => return Ok(Value::Float(f.asin())),
                    "acos" => return Ok(Value::Float(f.acos())),
                    "atan" => return Ok(Value::Float(f.atan())),
                    "exp" => return Ok(Value::Float(f.exp())),
                    "ln" => return Ok(Value::Float(f.ln())),
                    "log2" => return Ok(Value::Float(f.log2())),
                    "log10" => return Ok(Value::Float(f.log10())),
                    "pow" => {
                        let e = num_arg(0)?;
                        return Ok(Value::Float(f.powf(e)));
                    }
                    "min" => {
                        let o = num_arg(0)?;
                        return Ok(Value::Float(f.min(o)));
                    }
                    "max" => {
                        let o = num_arg(0)?;
                        return Ok(Value::Float(f.max(o)));
                    }
                    "atan2" => {
                        let o = num_arg(0)?;
                        return Ok(Value::Float(f.atan2(o)));
                    }
                    "hypot" => {
                        let o = num_arg(0)?;
                        return Ok(Value::Float(f.hypot(o)));
                    }
                    "is_nan" => return Ok(Value::Bool(f.is_nan())),
                    "is_infinite" => return Ok(Value::Bool(f.is_infinite())),
                    "is_finite" => return Ok(Value::Bool(f.is_finite())),
                    _ => {}
                }
            }
            Value::Char(c) => {
                if name == "to_string" {
                    return Ok(Value::Str(c.to_string()));
                }
            }
            Value::Array(id) | Value::Vec(id) => {
                let id = *id;
                match name {
                    "len" => return Ok(Value::Int(self.heap.seq_items(id).len() as i64)),
                    "capacity" => return Ok(Value::Int(self.heap.seq_items(id).len() as i64)),
                    "is_empty" => return Ok(Value::Bool(self.heap.seq_items(id).is_empty())),
                    "push" => {
                        let v = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("push 缺少参数".to_string()))?;
                        self.heap.seq_items_mut(id).push(v);
                        return Ok(Value::Unit);
                    }
                    "pop" => {
                        let popped = self.heap.seq_items_mut(id).pop();
                        return Ok(match popped {
                            Some(v) => self.mk_some(v),
                            None => self.mk_none(),
                        });
                    }
                    "first" | "last" => {
                        let item = {
                            let items = self.heap.seq_items(id);
                            if name == "first" {
                                items.first().cloned()
                            } else {
                                items.last().cloned()
                            }
                        };
                        return Ok(match item {
                            Some(v) => self.mk_some(v),
                            None => self.mk_none(),
                        });
                    }
                    "contains" => {
                        let needle = args
                            .first()
                            .ok_or_else(|| Signal::Error("contains 缺少参数".to_string()))?;
                        let found = {
                            let items = self.heap.seq_items(id);
                            items
                                .iter()
                                .any(|v| values_equal(&self.heap, v, needle))
                        };
                        return Ok(Value::Bool(found));
                    }
                    "clear" => {
                        self.heap.seq_items_mut(id).clear();
                        return Ok(Value::Unit);
                    }
                    "clone" | "to_vec" => {
                        let items = self.heap.seq_items(id).clone();
                        return Ok(self.mk_array(items));
                    }
                    "reverse" => {
                        self.heap.seq_items_mut(id).reverse();
                        return Ok(Value::Unit);
                    }
                    "sort" => {
                        let mut items = self.heap.seq_items(id).clone();
                        if let Err(e) = sort_values(&mut items) {
                            return err(e);
                        }
                        *self.heap.seq_items_mut(id) = items;
                        return Ok(Value::Unit);
                    }
                    "join" => {
                        let sep = match args.first() {
                            Some(Value::Str(s)) => s.clone(),
                            Some(other) => {
                                return err(format!(
                                    "join 的分隔符必须是字符串，得到 {}",
                                    other.type_name()
                                ))
                            }
                            None => return err("join 缺少分隔符"),
                        };
                        let items = self.heap.seq_items(id).clone();
                        let parts: Vec<String> = items
                            .iter()
                            .map(|v| display_value(&self.heap, v))
                            .collect();
                        return Ok(Value::Str(parts.join(&sep)));
                    }
                    "copy_from_slice" => {
                        let src = args
                            .first()
                            .ok_or_else(|| Signal::Error("copy_from_slice 缺少参数".to_string()))?;
                        let src_items: Vec<Value> = match src {
                            Value::Array(sid) | Value::Vec(sid) => {
                                self.heap.seq_items(*sid).clone()
                            }
                            other => {
                                return err(format!(
                                    "copy_from_slice 需要切片，得到 {}",
                                    other.type_name()
                                ))
                            }
                        };
                        let dst = self.heap.seq_items_mut(id);
                        let n = dst.len().min(src_items.len());
                        for i in 0..n {
                            dst[i] = src_items[i].clone();
                        }
                        return Ok(Value::Unit);
                    }
                    "get" => {
                        let idx = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("get 缺少下标"),
                        };
                        let item = if idx < 0 {
                            None
                        } else {
                            self.heap.seq_items(id).get(idx as usize).cloned()
                        };
                        return Ok(match item {
                            Some(v) => self.mk_some(v),
                            None => self.mk_none(),
                        });
                    }
                    "insert" => {
                        let idx = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("insert 缺少下标"),
                        };
                        let val = match args.get(1) {
                            Some(v) => v.clone(),
                            None => return err("insert 缺少插入值"),
                        };
                        let len = self.heap.seq_items(id).len() as i64;
                        let at = idx.clamp(0, len) as usize;
                        self.heap.seq_items_mut(id).insert(at, val);
                        return Ok(Value::Unit);
                    }
                    "remove" => {
                        let idx = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("remove 缺少下标"),
                        };
                        let len = self.heap.seq_items(id).len();
                        if idx < 0 || idx as usize >= len {
                            return err(format!("remove 下标越界：{idx}（长度 {len}）"));
                        }
                        let v = self.heap.seq_items_mut(id).remove(idx as usize);
                        return Ok(v);
                    }
                    "swap" => {
                        let i = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("swap 缺少第一个下标"),
                        };
                        let j = match args.get(1) {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("swap 缺少第二个下标"),
                        };
                        let len = self.heap.seq_items(id).len() as i64;
                        if i < 0 || j < 0 || i >= len || j >= len {
                            return err(format!("swap 下标越界：{i},{j}（长度 {len}）"));
                        }
                        self.heap.seq_items_mut(id).swap(i as usize, j as usize);
                        return Ok(Value::Unit);
                    }
                    "truncate" => {
                        let n = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("truncate 缺少长度"),
                        };
                        if n < 0 {
                            return err("truncate 长度不能为负");
                        }
                        self.heap.seq_items_mut(id).truncate(n as usize);
                        return Ok(Value::Unit);
                    }
                    "resize" => {
                        let n = match args.first() {
                            Some(v) => as_int(v).map_err(Signal::Error)?,
                            None => return err("resize 缺少长度"),
                        };
                        let val = match args.get(1) {
                            Some(v) => v.clone(),
                            None => return err("resize 缺少填充值"),
                        };
                        if n < 0 {
                            return err("resize 长度不能为负");
                        }
                        self.heap.seq_items_mut(id).resize(n as usize, val);
                        return Ok(Value::Unit);
                    }
                    "extend" => {
                        let src = match args.first() {
                            Some(Value::Array(sid)) | Some(Value::Vec(sid)) => {
                                if *sid == id {
                                    self.heap.seq_items(id).clone()
                                } else {
                                    self.heap.seq_items(*sid).clone()
                                }
                            }
                            Some(other) => {
                                return err(format!(
                                    "extend 需要数组/Vec，得到 {}",
                                    other.type_name()
                                ))
                            }
                            None => return err("extend 缺少参数"),
                        };
                        self.heap.seq_items_mut(id).extend(src);
                        return Ok(Value::Unit);
                    }
                    "fill" => {
                        let val = match args.first() {
                            Some(v) => v.clone(),
                            None => return err("fill 缺少填充值"),
                        };
                        for item in self.heap.seq_items_mut(id).iter_mut() {
                            *item = val.clone();
                        }
                        return Ok(Value::Unit);
                    }
                    _ => {}
                }
            }
            Value::Map(id) => {
                let id = *id;
                match name {
                    "len" => return Ok(Value::Int(self.heap.map_entries(id).len() as i64)),
                    "is_empty" => return Ok(Value::Bool(self.heap.map_entries(id).is_empty())),
                    "clear" => {
                        self.heap.map_entries_mut(id).clear();
                        return Ok(Value::Unit);
                    }
                    "insert" => {
                        let key = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("insert 缺少键".to_string()))?;
                        let val = args
                            .get(1)
                            .cloned()
                            .ok_or_else(|| Signal::Error("insert 缺少值".to_string()))?;
                        let pos = {
                            let entries = self.heap.map_entries(id);
                            entries
                                .iter()
                                .position(|(k, _)| values_equal(&self.heap, k, &key))
                        };
                        match pos {
                            Some(i) => self.heap.map_entries_mut(id)[i].1 = val,
                            None => self.heap.map_entries_mut(id).push((key, val)),
                        }
                        return Ok(Value::Unit);
                    }
                    "get" => {
                        let key = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("get 缺少键".to_string()))?;
                        let found = {
                            let entries = self.heap.map_entries(id);
                            entries
                                .iter()
                                .find(|(k, _)| values_equal(&self.heap, k, &key))
                                .map(|(_, v)| v.clone())
                        };
                        return Ok(match found {
                            Some(v) => self.mk_some(v),
                            None => self.mk_none(),
                        });
                    }
                    "contains" | "contains_key" => {
                        let key = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error(format!("{name} 缺少键")))?;
                        let found = {
                            let entries = self.heap.map_entries(id);
                            entries
                                .iter()
                                .any(|(k, _)| values_equal(&self.heap, k, &key))
                        };
                        return Ok(Value::Bool(found));
                    }
                    "remove" => {
                        let key = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("remove 缺少键".to_string()))?;
                        let pos = {
                            let entries = self.heap.map_entries(id);
                            entries
                                .iter()
                                .position(|(k, _)| values_equal(&self.heap, k, &key))
                        };
                        if let Some(i) = pos {
                            self.heap.map_entries_mut(id).remove(i);
                        }
                        return Ok(Value::Unit);
                    }
                    "keys" => {
                        let keys: Vec<Value> = self
                            .heap
                            .map_entries(id)
                            .iter()
                            .map(|(k, _)| k.clone())
                            .collect();
                        return Ok(self.mk_vec(keys));
                    }
                    "values" => {
                        let vals: Vec<Value> = self
                            .heap
                            .map_entries(id)
                            .iter()
                            .map(|(_, v)| v.clone())
                            .collect();
                        return Ok(self.mk_vec(vals));
                    }
                    _ => {}
                }
            }
            Value::Set(id) => {
                let id = *id;
                match name {
                    "len" => return Ok(Value::Int(self.heap.set_items(id).len() as i64)),
                    "is_empty" => return Ok(Value::Bool(self.heap.set_items(id).is_empty())),
                    "clear" => {
                        self.heap.set_items_mut(id).clear();
                        return Ok(Value::Unit);
                    }
                    "insert" => {
                        let val = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("insert 缺少元素".to_string()))?;
                        let exists = {
                            let items = self.heap.set_items(id);
                            items.iter().any(|v| values_equal(&self.heap, v, &val))
                        };
                        if !exists {
                            self.heap.set_items_mut(id).push(val);
                        }
                        return Ok(Value::Unit);
                    }
                    "contains" => {
                        let val = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("contains 缺少元素".to_string()))?;
                        let found = {
                            let items = self.heap.set_items(id);
                            items.iter().any(|v| values_equal(&self.heap, v, &val))
                        };
                        return Ok(Value::Bool(found));
                    }
                    "remove" => {
                        let val = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("remove 缺少元素".to_string()))?;
                        let pos = {
                            let items = self.heap.set_items(id);
                            items
                                .iter()
                                .position(|v| values_equal(&self.heap, v, &val))
                        };
                        if let Some(i) = pos {
                            self.heap.set_items_mut(id).remove(i);
                        }
                        return Ok(Value::Unit);
                    }
                    "to_vec" => {
                        let items = self.heap.set_items(id).clone();
                        return Ok(self.mk_vec(items));
                    }
                    _ => {}
                }
            }
            Value::Chan(cid) => {
                let cid = *cid;
                let ch = Self::lookup_chan(cid)?;
                let may_block = self.chan_may_block();
                match name {
                    "send" => {
                        let v = args
                            .first()
                            .cloned()
                            .ok_or_else(|| Signal::Error("send 缺少参数".to_string()))?;
                        ch.send(v, may_block).map_err(Signal::Error)?;
                        return Ok(Value::Unit);
                    }
                    "close" => {
                        ch.close();
                        return Ok(Value::Unit);
                    }
                    "recv" => {
                        return Ok(match ch.recv(may_block) {
                            Some(v) => self.mk_some(v),
                            None => self.mk_none(),
                        });
                    }
                    "len" => return Ok(Value::Int(ch.len() as i64)),
                    "capacity" => return Ok(Value::Int(ch.capacity() as i64)),
                    "is_empty" => return Ok(Value::Bool(ch.is_empty())),
                    _ => {}
                }
            }
            Value::Enum {
                name: ename,
                variant,
                payload,
            } if ename == "Option" => {
                let inner: Option<Value> = match self.heap.payload(*payload) {
                    Payload::Tuple(items) => items.first().cloned(),
                    _ => None,
                };
                let is_some = variant == "Some";
                match name {
                    "is_some" => return Ok(Value::Bool(is_some)),
                    "is_none" => return Ok(Value::Bool(!is_some)),
                    "unwrap" => {
                        return match inner {
                            Some(v) => Ok(v),
                            None => err("Option::unwrap 遇到 None"),
                        }
                    }
                    "expect" => {
                        let msg = args
                            .first()
                            .map(|v| display_value(&self.heap, v))
                            .unwrap_or_else(|| "Option::expect".to_string());
                        return match inner {
                            Some(v) => Ok(v),
                            None => err(msg),
                        };
                    }
                    "unwrap_or" => {
                        return Ok(match inner {
                            Some(v) => v,
                            None => args.first().cloned().unwrap_or(Value::Unit),
                        })
                    }
                    "ok_or" => {
                        let e = args.first().cloned().unwrap_or(Value::Unit);
                        return Ok(match inner {
                            Some(v) => self.mk_ok(v),
                            None => self.mk_err(e),
                        });
                    }
                    _ => {}
                }
            }
            Value::Enum {
                name: ename,
                variant,
                payload,
            } if ename == "Result" => {
                let inner: Option<Value> = match self.heap.payload(*payload) {
                    Payload::Tuple(items) => items.first().cloned(),
                    _ => None,
                };
                let is_ok = variant == "Ok";
                match name {
                    "is_ok" => return Ok(Value::Bool(is_ok)),
                    "is_err" => return Ok(Value::Bool(!is_ok)),
                    "unwrap" => {
                        return match inner {
                            Some(v) if is_ok => Ok(v),
                            _ => err("Result::unwrap 遇到 Err"),
                        }
                    }
                    "expect" => {
                        let msg = args
                            .first()
                            .map(|v| display_value(&self.heap, v))
                            .unwrap_or_else(|| "Result::expect".to_string());
                        return match inner {
                            Some(v) if is_ok => Ok(v),
                            _ => err(msg),
                        };
                    }
                    "unwrap_or" => {
                        return Ok(if is_ok {
                            inner.unwrap_or(Value::Unit)
                        } else {
                            args.first().cloned().unwrap_or(Value::Unit)
                        })
                    }
                    "ok" => {
                        return Ok(match inner {
                            Some(v) if is_ok => self.mk_some(v),
                            _ => self.mk_none(),
                        })
                    }
                    "err" => {
                        return Ok(match inner {
                            Some(v) if !is_ok => self.mk_some(v),
                            _ => self.mk_none(),
                        })
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        let type_name = recv.type_name().to_string();
        let entry = self
            .methods
            .get(&(type_name.clone(), name.to_string()))
            .cloned();
        if let Some(MethodEntry { module, f }) = entry {
            return self.call_method_fn(&module, &f, recv, args);
        }
        err(format!("类型 `{type_name}` 没有方法 `{name}`"))
    }

    fn get_field(&self, base: &Value, name: &str) -> EvalResult<Value> {
        match base {
            Value::Struct { fields, .. } => self
                .heap
                .fields(*fields)
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| {
                    Signal::Error(format!("结构体 `{}` 没有字段 `{name}`", base.type_name()))
                }),
            Value::Enum { payload, .. } => match self.heap.payload(*payload) {
                Payload::Struct(fields) => fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| Signal::Error(format!("枚举变体没有字段 `{name}`"))),
                _ => err(format!("{} 没有字段 `{name}`", base.type_name())),
            },
            other => err(format!("{} 没有字段 `{name}`", other.type_name())),
        }
    }

    fn index_value(&mut self, base: &Value, idx: &Value) -> EvalResult<Value> {
        match base {
            Value::Array(id) | Value::Vec(id) => {
                let id = *id;
                match idx {
                    Value::Int(i) => {
                        let items = self.heap.seq_items(id);
                        if *i < 0 || *i as usize >= items.len() {
                            return err(format!("索引 {i} 越界（长度 {}）", items.len()));
                        }
                        Ok(items[*i as usize].clone())
                    }
                    Value::Range {
                        start,
                        end,
                        inclusive,
                    } => {
                        let slice = {
                            let items = self.heap.seq_items(id);
                            let len = items.len() as i64;
                            let s = (*start).max(0);
                            let mut e = if *inclusive { *end + 1 } else { *end };
                            if e > len {
                                e = len;
                            }
                            if s > e || s > len {
                                Vec::new()
                            } else {
                                items[s as usize..e as usize].to_vec()
                            }
                        };
                        Ok(self.mk_array(slice))
                    }
                    other => err(format!(
                        "数组索引必须是整数或范围，得到 {}",
                        other.type_name()
                    )),
                }
            }
            Value::Str(s) => match idx {
                Value::Int(i) => {
                    let chars: Vec<char> = s.chars().collect();
                    if *i < 0 || *i as usize >= chars.len() {
                        return err(format!("字符串索引 {i} 越界"));
                    }
                    Ok(Value::Char(chars[*i as usize]))
                }
                Value::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    let chars: Vec<char> = s.chars().collect();
                    let len = chars.len() as i64;
                    let s0 = (*start).max(0).min(len) as usize;
                    let e0 = if *inclusive { *end + 1 } else { *end };
                    let e0 = e0.max(0).min(len) as usize;
                    if s0 > e0 {
                        return Ok(Value::Str(String::new()));
                    }
                    Ok(Value::Str(chars[s0..e0].iter().collect()))
                }
                other => err(format!(
                    "字符串索引必须是整数或范围，得到 {}",
                    other.type_name()
                )),
            },
            other => err(format!("{} 不可索引", other.type_name())),
        }
    }

    fn assign_place(&mut self, target: &Expr, op: &str, rhs: Value, env: &Env) -> EvalResult<()> {
        let new_value = |cur: Option<Value>, rhs: Value, this: &mut Interp| -> EvalResult<Value> {
            if op == "=" {
                Ok(rhs)
            } else {
                let cur =
                    cur.ok_or_else(|| Signal::Error(format!("无法读取赋值目标以执行 `{op}`")))?;
                this.apply_binary_op(&op[..op.len() - 1], cur, rhs)
            }
        };
        match target {
            Expr::Path(name) => {
                let cur = if op == "=" {
                    None
                } else {
                    Some(self.eval_path(name, env)?)
                };
                let v = new_value(cur, rhs, self)?;
                env.assign(name, v).map_err(Signal::Error)
            }
            Expr::Field { recv, name } => {
                let base = self.eval_expr(recv, env)?;
                match base {
                    Value::Struct { fields, .. } => {
                        let pos = self
                            .heap
                            .fields(fields)
                            .iter()
                            .position(|(n, _)| n == name)
                            .ok_or_else(|| Signal::Error(format!("结构体没有字段 `{name}`")))?;
                        let cur = if op == "=" {
                            None
                        } else {
                            Some(self.heap.fields(fields)[pos].1.clone())
                        };
                        let v = new_value(cur, rhs, self)?;
                        self.heap.fields_mut(fields)[pos].1 = v;
                        Ok(())
                    }
                    Value::Enum { .. } => {
                        // 原型：枚举载荷对象整体共享，不提供就地字段赋值。
                        err("枚举变体字段暂不支持赋值")
                    }
                    other => err(format!("{} 没有字段 `{name}`", other.type_name())),
                }
            }
            Expr::Index { recv, index } => {
                let mark = self.temps.len();
                let base = self.eval_expr(recv, env)?;
                self.temps.push(base.clone());
                let idx_val = self.eval_expr(index, env)?;
                // 索引求值期间 base 已保活；此后本分支不再分配。
                self.temps.truncate(mark);
                let i = as_int(&idx_val).map_err(Signal::Error)?;
                match base {
                    Value::Array(id) | Value::Vec(id) => {
                        let len = self.heap.seq_items(id).len();
                        if i < 0 || i as usize >= len {
                            return err(format!("索引 {i} 越界（长度 {len}）"));
                        }
                        let cur = if op == "=" {
                            None
                        } else {
                            Some(self.heap.seq_items(id)[i as usize].clone())
                        };
                        let v = new_value(cur, rhs, self)?;
                        self.heap.seq_items_mut(id)[i as usize] = v;
                        Ok(())
                    }
                    other => err(format!("{} 不可按索引赋值", other.type_name())),
                }
            }
            Expr::Unary { op: uop, expr } if uop == "*" => self.assign_place(expr, op, rhs, env),
            _ => err("非法赋值目标"),
        }
    }

    fn apply_binary_op(&mut self, op: &str, l: Value, r: Value) -> EvalResult<Value> {
        match op {
            "==" => return Ok(Value::Bool(values_equal(&self.heap, &l, &r))),
            "!=" => return Ok(Value::Bool(!values_equal(&self.heap, &l, &r))),
            "+" => {
                if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
                    return Ok(Value::Str(format!("{a}{b}")));
                }
            }
            "&&" | "||" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(if op == "&&" { a && b } else { a || b }));
            }
            "=>" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(!a || b));
            }
            "<=>" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(a == b));
            }
            _ => {}
        }

        match (&l, &r) {
            (Value::Int(a), Value::Int(b)) => {
                let out = match op {
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Int(a.wrapping_add(*b)),
                    "-" => Value::Int(a.wrapping_sub(*b)),
                    "*" => Value::Int(a.wrapping_mul(*b)),
                    "/" => {
                        if *b == 0 {
                            return err("整数除以零");
                        }
                        Value::Int(a / b)
                    }
                    "%" => {
                        if *b == 0 {
                            return err("整数取模零");
                        }
                        Value::Int(a % b)
                    }
                    "&" => Value::Int(a & b),
                    "|" => Value::Int(a | b),
                    "^" => Value::Int(a ^ b),
                    "<<" => Value::Int(a.wrapping_shl(*b as u32)),
                    ">>" => Value::Int(a.wrapping_shr(*b as u32)),
                    other => return err(format!("整数不支持运算符 `{other}`")),
                };
                Ok(out)
            }
            (Value::Float(a), Value::Float(b)) => {
                let out = match op {
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(a + b),
                    "-" => Value::Float(a - b),
                    "*" => Value::Float(a * b),
                    "/" => Value::Float(a / b),
                    "%" => Value::Float(a % b),
                    other => return err(format!("浮点数不支持运算符 `{other}`")),
                };
                Ok(out)
            }
            (Value::Int(a), Value::Float(b)) => self.apply_float_op(op, *a as f64, *b),
            (Value::Float(a), Value::Int(b)) => self.apply_float_op(op, *a, *b as f64),
            (Value::Str(a), Value::Str(b)) => match op {
                "<" => Ok(Value::Bool(a < b)),
                "<=" => Ok(Value::Bool(a <= b)),
                ">" => Ok(Value::Bool(a > b)),
                ">=" => Ok(Value::Bool(a >= b)),
                _ => err(format!("字符串不支持运算符 `{op}`")),
            },
            (Value::Char(a), Value::Char(b)) => match op {
                "<" => Ok(Value::Bool(a < b)),
                "<=" => Ok(Value::Bool(a <= b)),
                ">" => Ok(Value::Bool(a > b)),
                ">=" => Ok(Value::Bool(a >= b)),
                _ => err(format!("字符不支持运算符 `{op}`")),
            },
            (Value::Bool(a), Value::Bool(b)) => match op {
                "&" => Ok(Value::Bool(*a & *b)),
                "|" => Ok(Value::Bool(*a | *b)),
                _ => err(format!("布尔值不支持运算符 `{op}`")),
            },
            _ => err(format!(
                "不能对 {} 和 {} 应用 `{op}`",
                l.type_name(),
                r.type_name()
            )),
        }
    }

    fn apply_float_op(&self, op: &str, a: f64, b: f64) -> EvalResult<Value> {
        let out = match op {
            "<" => Value::Bool(a < b),
            "<=" => Value::Bool(a <= b),
            ">" => Value::Bool(a > b),
            ">=" => Value::Bool(a >= b),
            "+" => Value::Float(a + b),
            "-" => Value::Float(a - b),
            "*" => Value::Float(a * b),
            "/" => Value::Float(a / b),
            "%" => Value::Float(a % b),
            other => return err(format!("浮点数不支持运算符 `{other}`")),
        };
        Ok(out)
    }

    fn bind_pattern_into(
        &mut self,
        env: &Env,
        pat: &Pattern,
        value: Value,
        mutable: bool,
    ) -> EvalResult<()> {
        let mut binds = HashMap::new();
        if !match_pattern(pat, &value, &self.heap, &mut binds) {
            return err(format!(
                "模式匹配失败（值：{}）",
                debug_value(&self.heap, &value)
            ));
        }
        for (k, v) in binds {
            env.define(&k, v, mutable);
        }
        Ok(())
    }

    // --------------------------- 字符串插值 ---------------------------

    fn eval_string(&mut self, raw: &str, env: &Env) -> EvalResult<Value> {
        let chars: Vec<char> = raw.chars().collect();
        let mut i = 0usize;
        let mut out = String::new();
        while i < chars.len() {
            let c = chars[i];
            // 字符串转义：`\n`、`\t`、`\r`、`\0`、`\\`、`\"`、`\'`
            if c == '\\' {
                if let Some((esc, next)) = read_escape(&chars, i) {
                    out.push(esc);
                    i = next;
                } else {
                    out.push('\\');
                    i += 1;
                }
                continue;
            }
            if c == '{' {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    out.push('{');
                    i += 2;
                    continue;
                }
                let mut depth = 0usize;
                let mut in_str = false;
                let mut j = i + 1;
                let mut expr_src = String::new();
                let mut closed = false;
                while j < chars.len() {
                    let ch = chars[j];
                    // 外层字符串转义：把 `\"` 还原为嵌套表达式里的 `"`，
                    // 使 `"{s.replace(\"a\", \"b\")}"` 这类插值可直接解析。
                    if ch == '\\' {
                        if let Some((esc, next)) = read_escape(&chars, j) {
                            if in_str && esc == '"' && expr_src.ends_with('\\') {
                                expr_src.push(esc);
                            } else {
                                if !in_str && esc == '"' {
                                    in_str = true;
                                } else if in_str && esc == '"' {
                                    in_str = false;
                                }
                                expr_src.push(esc);
                            }
                            j = next;
                            continue;
                        }
                    }
                    if in_str {
                        expr_src.push(ch);
                        if ch == '"' {
                            in_str = false;
                        }
                        j += 1;
                        continue;
                    }
                    match ch {
                        '"' => {
                            in_str = true;
                            expr_src.push(ch);
                        }
                        '{' => {
                            depth += 1;
                            expr_src.push(ch);
                        }
                        '}' => {
                            if depth == 0 {
                                closed = true;
                                break;
                            }
                            depth -= 1;
                            expr_src.push(ch);
                        }
                        _ => expr_src.push(ch),
                    }
                    j += 1;
                }
                if !closed {
                    return Err(Signal::Error(format!(
                        "字符串插值中的 `{{` 没有闭合：\"{raw}\""
                    )));
                }
                let (expr_part, spec) = split_format_spec(&expr_src);
                let expr = linx_syntax::parse_expr(expr_part.trim()).map_err(|d| {
                    Signal::Error(format!(
                        "插值表达式 `{}` 解析失败（第 {} 行第 {} 列）：{}",
                        expr_part.trim(),
                        d.line,
                        d.col,
                        d.message
                    ))
                })?;
                let val = self.eval_expr(&expr, env)?;
                out.push_str(&format_value(&self.heap, &val, spec.as_deref()));
                i = j + 1;
                continue;
            }
            if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
                out.push('}');
                i += 2;
                continue;
            }
            out.push(c);
            i += 1;
        }
        Ok(Value::Str(out))
    }
}

// ------------------------------- 调试器 -------------------------------

impl Interp {
    /// 安装暂停回调；安装后解释器进入调试模式（维护调用帧、检查断点与单步）。
    pub fn set_debug_hook(&mut self, hook: Box<dyn FnMut(&mut Interp, &Pause) -> Resume>) {
        self.debug = Some(hook);
    }

    pub fn is_debugging(&self) -> bool {
        self.debug.is_some()
    }

    /// 是否在入口处停下（`--stop-on-entry`，或缺省停在 `main` 首条语句）。
    pub fn set_stop_on_entry(&mut self, on: bool) {
        self.stop_on_entry = on;
        self.entry_pending = on;
    }

    /// 用户是否用 `quit` 中止了目标程序。
    pub fn was_debug_quit(&self) -> bool {
        self.debug_quit
    }

    pub fn add_breakpoint(
        &mut self,
        kind: BreakKind,
        condition: Option<String>,
        hit_target: Option<u64>,
    ) -> u32 {
        let id = self.next_bp_id;
        self.next_bp_id += 1;
        self.breakpoints.push(Breakpoint {
            id,
            kind,
            condition,
            hit_target,
            hits: 0,
            enabled: true,
        });
        id
    }

    /// 添加源码行断点（`file` 为相对/绝对路径均可），返回断点编号。
    pub fn add_line_breakpoint(
        &mut self,
        file: &str,
        line: u32,
        condition: Option<String>,
        hit_target: Option<u64>,
    ) -> u32 {
        let canon = fs::canonicalize(file).ok().map(|p| normalize_canon(&p));
        self.add_breakpoint(
            BreakKind::Line {
                file: file.replace('\\', "/"),
                line,
                canon,
            },
            condition,
            hit_target,
        )
    }

    pub fn add_fn_breakpoint(&mut self, name: &str) -> u32 {
        self.add_breakpoint(
            BreakKind::Fn {
                name: name.to_string(),
            },
            None,
            None,
        )
    }

    pub fn delete_breakpoint(&mut self, id: u32) -> bool {
        let before = self.breakpoints.len();
        self.breakpoints.retain(|b| b.id != id);
        self.breakpoints.len() != before
    }

    pub fn clear_breakpoints(&mut self) {
        self.breakpoints.clear();
    }

    pub fn breakpoints(&self) -> &[Breakpoint] {
        &self.breakpoints
    }

    // ---- 调用帧与求值 ----

    pub fn frame_count(&self) -> usize {
        self.call_stack.len()
    }

    /// 调用栈摘要：`#0` 为最内层（当前帧）。
    pub fn frames(&self) -> Vec<FrameInfo> {
        let n = self.call_stack.len();
        self.call_stack
            .iter()
            .enumerate()
            .rev()
            .map(|(i, fr)| FrameInfo {
                index: n - 1 - i,
                fn_name: fr.fn_name.clone(),
                module: fr.module.clone(),
                file: fr.display.clone(),
                line: fr.line,
                tier: fr.tier.clone(),
            })
            .collect()
    }

    fn frame_by_index(&self, idx: usize) -> Option<&CallFrame> {
        let n = self.call_stack.len();
        if idx >= n {
            None
        } else {
            Some(&self.call_stack[n - 1 - idx])
        }
    }

    /// 某一帧的变量绑定（按名字排序，内层遮蔽外层）。
    pub fn frame_bindings(&self, idx: usize) -> Vec<BindingInfo> {
        let fr = match self.frame_by_index(idx) {
            Some(f) => f,
            None => return Vec::new(),
        };
        fr.env
            .visible_bindings()
            .into_iter()
            .map(|(name, v, mutable)| {
                let value = debug_value(&self.heap, &v);
                let type_name = v.type_name().to_string();
                let is_param = fr.param_names.iter().any(|p| p == &name);
                BindingInfo {
                    name,
                    type_name,
                    value,
                    mutable,
                    is_param,
                }
            })
            .collect()
    }

    /// 某一帧源码窗口：`center` 行前后各 `radius` 行（1 起算）。
    pub fn frame_source_window(&self, idx: usize, center: u32, radius: u32) -> Vec<(u32, String)> {
        let fr = match self.frame_by_index(idx) {
            Some(f) => f,
            None => return Vec::new(),
        };
        let lines = match self.sources.get(&fr.file) {
            Some(l) => l,
            None => return Vec::new(),
        };
        if lines.is_empty() {
            return Vec::new();
        }
        let center = if center == 0 { 1 } else { center };
        let start = center.saturating_sub(radius).max(1);
        let end = center.saturating_add(radius).min(lines.len() as u32);
        (start..=end)
            .map(|ln| (ln, lines[ln as usize - 1].clone()))
            .collect()
    }

    /// 在指定帧的作用域里求值表达式（`print` / 条件断点 / 监视共用）。
    ///
    /// 默认只允许无副作用表达式；`allow_call = true` 时允许调用用户函数（等价于 `--allow-call`）。
    /// 返回 `display` 形式的字符串（字符串不加引号）。
    pub fn eval_in_frame(
        &mut self,
        idx: usize,
        src: &str,
        allow_call: bool,
    ) -> Result<String, String> {
        self.eval_in_frame_fmt(idx, src, allow_call, false)
    }

    /// 同 [`Self::eval_in_frame`]，但以 `debug` 形式格式化（字符串带引号，供 `{expr:?}`）。
    pub fn eval_in_frame_debug(
        &mut self,
        idx: usize,
        src: &str,
        allow_call: bool,
    ) -> Result<String, String> {
        self.eval_in_frame_fmt(idx, src, allow_call, true)
    }

    fn eval_in_frame_fmt(
        &mut self,
        idx: usize,
        src: &str,
        allow_call: bool,
        debug: bool,
    ) -> Result<String, String> {
        let env = match self.frame_by_index(idx) {
            Some(f) => f.env.clone(),
            None => return Err(format!("没有帧 #{idx}")),
        };
        let expr = parse_expr(src).map_err(|d| format!("无法解析表达式: {d}"))?;
        if !allow_call {
            check_pure(&expr)?;
        }
        let base = self.temps.len();
        let r = self.eval_expr(&expr, &env);
        self.temps.truncate(base);
        match r {
            Ok(v) => Ok(if debug {
                debug_value(&self.heap, &v)
            } else {
                display_value(&self.heap, &v)
            }),
            Err(Signal::Error(e)) => Err(e),
            Err(_) => Err("求值被中断".to_string()),
        }
    }

    // ---- 执行期钩子 ----

    fn before_stmt(&mut self, line: u32, env: &Env) -> EvalResult<()> {
        if let Some(fr) = self.call_stack.last_mut() {
            fr.line = line;
            fr.env = env.clone();
        }
        if self.debug.is_none() {
            return Ok(());
        }
        // 函数入口断点（只在对应帧的第一条语句触发）
        if let Some((id, d)) = self.pending_fn_bp {
            if d > self.call_stack.len() {
                self.pending_fn_bp = None;
            } else if d == self.call_stack.len() {
                self.pending_fn_bp = None;
                self.entry_pending = false;
                let hits = match self
                    .breakpoints
                    .iter_mut()
                    .find(|b| b.id == id && b.enabled)
                {
                    Some(bp) => {
                        bp.hits += 1;
                        bp.hits
                    }
                    None => 0,
                };
                self.step = StepMode::None;
                return self.pause(PauseKind::Breakpoint { id, hits }, line, env);
            }
        }
        if self.entry_pending {
            self.entry_pending = false;
            self.step = StepMode::None;
            return self.pause(PauseKind::Entry, line, env);
        }
        // 行断点
        if let Some((id, hits)) = self.hit_line_breakpoint(line, env) {
            self.step = StepMode::None;
            return self.pause(PauseKind::Breakpoint { id, hits }, line, env);
        }
        // 单步
        let should_pause = match &self.step {
            StepMode::None => false,
            StepMode::StepIn => true,
            StepMode::Next { depth } => self.call_stack.len() <= *depth,
            StepMode::Finish { depth } => self.call_stack.len() < *depth,
            StepMode::Until {
                file,
                line: l,
                depth,
            } => self.call_stack.len() <= *depth && line == *l && self.cur_frame_file_matches(file),
        };
        if should_pause {
            self.step = StepMode::None;
            return self.pause(PauseKind::Step, line, env);
        }
        Ok(())
    }

    fn hit_line_breakpoint(&mut self, line: u32, env: &Env) -> Option<(u32, u64)> {
        let frame_file = self.call_stack.last()?.file.clone();
        let cands: Vec<(u32, Option<String>, Option<u64>)> = self
            .breakpoints
            .iter()
            .filter(|b| b.enabled)
            .filter_map(|b| match &b.kind {
                BreakKind::Line {
                    file,
                    line: l,
                    canon,
                } if *l == line && file_matches(&frame_file, file, canon) => {
                    Some((b.id, b.condition.clone(), b.hit_target))
                }
                _ => None,
            })
            .collect();
        for (id, cond, hit_target) in cands {
            let cond_ok = match &cond {
                None => true,
                Some(c) => match self.eval_condition(c, env) {
                    Ok(b) => b,
                    Err(e) => {
                        self.stderr
                            .push_str(&format!("breakpoint {id} condition error: {e}\n"));
                        false
                    }
                },
            };
            if !cond_ok {
                continue;
            }
            if let Some(bp) = self.breakpoints.iter_mut().find(|b| b.id == id) {
                bp.hits += 1;
                let hits = bp.hits;
                let stop = match hit_target {
                    Some(n) => hits == n,
                    None => true,
                };
                if stop {
                    return Some((id, hits));
                }
            }
        }
        None
    }

    fn eval_condition(&mut self, src: &str, env: &Env) -> Result<bool, String> {
        let expr = parse_expr(src).map_err(|d| format!("{d}"))?;
        let base = self.temps.len();
        let r = self.eval_expr(&expr, env);
        self.temps.truncate(base);
        match r {
            Ok(v) => as_bool(&v).map_err(|e| e.to_string()),
            Err(Signal::Error(e)) => Err(e),
            Err(_) => Err("条件求值被中断".to_string()),
        }
    }

    fn cur_frame_file_matches(&self, file: &str) -> bool {
        match self.call_stack.last() {
            Some(fr) => file_matches(&fr.file, file, &None),
            None => false,
        }
    }

    fn pause(&mut self, kind: PauseKind, line: u32, env: &Env) -> EvalResult<()> {
        let _ = env;
        let (fn_name, module, display, depth, source) = {
            let fr = match self.call_stack.last() {
                Some(f) => f,
                None => return Ok(()),
            };
            let source = if line >= 1 {
                self.sources
                    .get(&fr.file)
                    .and_then(|ls| ls.get(line as usize - 1))
                    .cloned()
            } else {
                None
            };
            (
                fr.fn_name.clone(),
                fr.module.clone(),
                fr.display.clone(),
                self.call_stack.len(),
                source,
            )
        };
        let pause = Pause {
            kind,
            fn_name,
            module,
            file: display,
            line,
            depth,
            source,
        };
        let mut hook = match self.debug.take() {
            Some(h) => h,
            None => return Ok(()),
        };
        let resume = hook(self, &pause);
        self.debug = Some(hook);
        match resume {
            Resume::Continue => self.step = StepMode::None,
            Resume::StepIn => self.step = StepMode::StepIn,
            Resume::Next => {
                self.step = StepMode::Next {
                    depth: self.call_stack.len(),
                }
            }
            Resume::Finish => {
                self.step = StepMode::Finish {
                    depth: self.call_stack.len(),
                }
            }
            Resume::Until { file, line } => {
                self.step = StepMode::Until {
                    file,
                    line,
                    depth: self.call_stack.len(),
                }
            }
            Resume::Quit => {
                self.debug_quit = true;
                return Err(Signal::DebugQuit);
            }
        }
        Ok(())
    }

    fn push_frame(
        &mut self,
        name: &str,
        module: &str,
        params: &[Param],
        env: &Env,
        line: u32,
    ) -> bool {
        let pnames: Vec<String> = params
            .iter()
            .map(|p| match &p.kind {
                ParamKind::Receiver(_) => "self".to_string(),
                ParamKind::Normal { name, .. } => name.clone(),
            })
            .collect();
        self.push_frame_raw(name, module, pnames, env, line)
    }

    fn push_frame_raw(
        &mut self,
        name: &str,
        module: &str,
        param_names: Vec<String>,
        env: &Env,
        line: u32,
    ) -> bool {
        if self.debug.is_none() {
            return false;
        }
        let file = self.module_files.get(module).cloned().unwrap_or_default();
        let display = short_path(&file);
        let tier = tier_label(&file);
        let depth_after = self.call_stack.len() + 1;
        if let Some(id) = self
            .breakpoints
            .iter()
            .find(|b| b.enabled && matches!(&b.kind, BreakKind::Fn { name: n } if n == name))
            .map(|b| b.id)
        {
            self.pending_fn_bp = Some((id, depth_after));
        }
        self.call_stack.push(CallFrame {
            fn_name: name.to_string(),
            module: module.to_string(),
            file,
            display,
            line,
            env: env.clone(),
            param_names,
            tier,
        });
        true
    }
}

fn file_matches(frame_file: &str, bp_file: &str, canon: &Option<String>) -> bool {
    if let Some(c) = canon {
        if c == frame_file {
            return true;
        }
    }
    let fwd = bp_file.replace('\\', "/");
    if frame_file == fwd || frame_file.ends_with(&format!("/{fwd}")) {
        return true;
    }
    match (
        Path::new(frame_file).file_name().and_then(|s| s.to_str()),
        Path::new(&fwd).file_name().and_then(|s| s.to_str()),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn normalize_canon(path: &Path) -> String {
    let s = path.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.replace('\\', "/")
}

fn short_path(canon: &str) -> String {
    if canon.is_empty() {
        return String::new();
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = normalize_canon(&cwd);
        let prefix = format!("{cwd}/");
        if let Some(rest) = canon.strip_prefix(&prefix) {
            return rest.to_string();
        }
    }
    canon.to_string()
}

fn tier_label(file: &str) -> String {
    if file.ends_with(".linx") {
        ".linx · base".to_string()
    } else if file.ends_with(".lin") {
        ".lin · checked".to_string()
    } else {
        "unknown".to_string()
    }
}

/// 调试 `print` 的副作用检查：默认只允许字面量、局部变量、字段/索引、
/// 纯内建函数/方法；调用用户函数或已知会修改状态的方法需要 `--allow-call`。
fn check_pure(expr: &Expr) -> Result<(), String> {
    match expr {
        Expr::Call { callee, args } => {
            if let Expr::Path(name) = callee.as_ref() {
                const PURE_FUNCS: &[&str] = &[
                    "min", "max", "abs", "Some", "Ok", "Err", "len", "str", "int", "float", "bool",
                ];
                if !PURE_FUNCS.contains(&name.as_str()) {
                    return Err(format!(
                        "调用 `{name}` 可能有副作用；如需在 print 中调用请加 --allow-call"
                    ));
                }
            } else {
                check_pure(callee)?;
            }
            for a in args {
                check_pure(a)?;
            }
            Ok(())
        }
        Expr::MethodCall { recv, name, args } => {
            const IMPURE_METHODS: &[&str] = &[
                "push", "pop", "insert", "remove", "clear", "send", "recv", "close", "push_str",
                "extend", "set", "sort", "write", "append", "truncate",
            ];
            if IMPURE_METHODS.contains(&name.as_str()) {
                return Err(format!(
                    "方法 `{name}` 可能有副作用；如需在 print 中调用请加 --allow-call"
                ));
            }
            check_pure(recv)?;
            for a in args {
                check_pure(a)?;
            }
            Ok(())
        }
        Expr::Spawn(_) | Expr::Unsafe { .. } | Expr::Scope(_) => {
            Err("该表达式可能有副作用；如需在 print 中求值请加 --allow-call".to_string())
        }
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Try(expr) => check_pure(expr),
        Expr::Binary { lhs, rhs, .. } => {
            check_pure(lhs)?;
            check_pure(rhs)
        }
        Expr::Field { recv, .. } | Expr::TupleIndex { recv, .. } => check_pure(recv),
        Expr::Index { recv, index } => {
            check_pure(recv)?;
            check_pure(index)
        }
        Expr::If { cond, then, else_ } => {
            check_pure(cond)?;
            check_pure_block(then)?;
            if let Some(e) = else_ {
                check_pure(e)?;
            }
            Ok(())
        }
        Expr::IfLet {
            value, then, else_, ..
        } => {
            check_pure(value)?;
            check_pure_block(then)?;
            if let Some(e) = else_ {
                check_pure(e)?;
            }
            Ok(())
        }
        Expr::Match { scrutinee, arms } => {
            check_pure(scrutinee)?;
            for a in arms {
                check_pure(&a.body)?;
            }
            Ok(())
        }
        Expr::Array(items) | Expr::Tuple(items) => {
            for i in items {
                check_pure(i)?;
            }
            Ok(())
        }
        Expr::ArrayRepeat { value, len } => {
            check_pure(value)?;
            check_pure(len)
        }
        Expr::StructLit { fields, .. } => {
            for (_, f) in fields {
                if let Some(e) = f {
                    check_pure(e)?;
                }
            }
            Ok(())
        }
        Expr::Closure { body, .. } => check_pure(body),
        Expr::Quant { body, .. } => check_pure(body),
        Expr::Block(b) => check_pure_block(b),
        Expr::Loop(_) => Err(
            "`loop` 是循环；如需在 print 中求值请加 --allow-call".to_string(),
        ),
        Expr::Return(Some(e)) => check_pure(e),
        _ => Ok(()),
    }
}

fn check_pure_block(block: &Block) -> Result<(), String> {
    for s in &block.stmts {
        match &s.stmt {
            Stmt::Let { init, .. } => check_pure(init)?,
            Stmt::Var {
                init: Some(init), ..
            } => check_pure(init)?,
            Stmt::Var { init: None, .. } => {}
            Stmt::Expr(e) => check_pure(e)?,
            _ => {
                return Err(
                    "该代码块包含赋值或循环；如需在 print 中求值请加 --allow-call".to_string(),
                )
            }
        }
    }
    if let Some(tail) = &block.tail {
        check_pure(tail)?;
    }
    Ok(())
}

// ------------------------------- 模式匹配 -------------------------------

fn sort_values(items: &mut [Value]) -> Result<(), String> {
    if items.iter().all(|v| matches!(v, Value::Int(_))) {
        items.sort_by_key(|v| match v {
            Value::Int(i) => *i,
            _ => 0,
        });
        Ok(())
    } else if items.iter().all(|v| matches!(v, Value::Str(_))) {
        items.sort_by(|a, b| match (a, b) {
            (Value::Str(x), Value::Str(y)) => x.cmp(y),
            _ => std::cmp::Ordering::Equal,
        });
        Ok(())
    } else if items.iter().all(|v| matches!(v, Value::Char(_))) {
        items.sort_by(|a, b| match (a, b) {
            (Value::Char(x), Value::Char(y)) => x.cmp(y),
            _ => std::cmp::Ordering::Equal,
        });
        Ok(())
    } else if items.iter().all(|v| matches!(v, Value::Float(_))) {
        items.sort_by(|a, b| match (a, b) {
            (Value::Float(x), Value::Float(y)) => {
                x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
            }
            _ => std::cmp::Ordering::Equal,
        });
        Ok(())
    } else {
        Err("sort 只支持同类型的整数/浮点/字符串/字符序列".to_string())
    }
}

fn match_pattern(
    pat: &Pattern,
    value: &Value,
    heap: &Heap,
    binds: &mut HashMap<String, Value>,
) -> bool {
    match pat {
        Pattern::Wild => true,
        Pattern::Ident(name) => {
            binds.insert(name.clone(), value.clone());
            true
        }
        Pattern::Lit(expr) => match pattern_lit_value(expr) {
            Some(v) => values_equal(heap, &v, value),
            None => false,
        },
        Pattern::Tuple(pats) => match value {
            Value::Tuple(items) => {
                if pats.len() != items.len() {
                    return false;
                }
                let mut local = HashMap::new();
                for (p, v) in pats.iter().zip(items.iter()) {
                    if !match_pattern(p, v, heap, &mut local) {
                        return false;
                    }
                }
                binds.extend(local);
                true
            }
            _ => false,
        },
        Pattern::Variant { path, fields } => match value {
            Value::Enum {
                variant, payload, ..
            } => {
                let want = path.rsplit("::").next().unwrap_or(path);
                if want != variant {
                    return false;
                }
                match (heap.payload(*payload), fields.is_empty()) {
                    (Payload::Unit, true) => true,
                    (Payload::Tuple(items), false) => {
                        if items.len() != fields.len() {
                            return false;
                        }
                        let mut local = HashMap::new();
                        for (p, v) in fields.iter().zip(items.iter()) {
                            if !match_pattern(p, v, heap, &mut local) {
                                return false;
                            }
                        }
                        binds.extend(local);
                        true
                    }
                    (Payload::Struct(fs), false) => {
                        // 元组形式模式匹配结构体变体（少见）：按顺序取字段值
                        if fs.len() != fields.len() {
                            return false;
                        }
                        let mut local = HashMap::new();
                        for (p, (_, v)) in fields.iter().zip(fs.iter()) {
                            if !match_pattern(p, v, heap, &mut local) {
                                return false;
                            }
                        }
                        binds.extend(local);
                        true
                    }
                    (Payload::Tuple(_), true) | (Payload::Struct(_), true) => false,
                    (Payload::Unit, false) => false,
                }
            }
            _ => false,
        },
        Pattern::Struct { path, fields } => {
            let fs: Vec<(String, Value)> = match value {
                Value::Struct { fields, .. } => heap.fields(*fields).clone(),
                Value::Enum {
                    variant, payload, ..
                } => {
                    let want = path.rsplit("::").next().unwrap_or(path);
                    if want != variant {
                        return false;
                    }
                    match heap.payload(*payload) {
                        Payload::Struct(fs) => fs.clone(),
                        _ => return false,
                    }
                }
                _ => return false,
            };
            let mut local = HashMap::new();
            for (fname, opt) in fields {
                let Some((_, fv)) = fs.iter().find(|(n, _)| n == fname) else {
                    return false;
                };
                match opt {
                    Some(p) => {
                        if !match_pattern(p, fv, heap, &mut local) {
                            return false;
                        }
                    }
                    None => {
                        local.insert(fname.clone(), fv.clone());
                    }
                }
            }
            binds.extend(local);
            true
        }
    }
}

fn pattern_lit_value(expr: &Expr) -> Option<Value> {
    match expr {
        Expr::Int(s) => parse_int_lit(s).ok().map(Value::Int),
        Expr::Float(s) => parse_float_lit(s).ok().map(Value::Float),
        Expr::Str(s) => Some(Value::Str(s.clone())),
        Expr::Char(c) => Some(Value::Char(*c)),
        Expr::Bool(b) => Some(Value::Bool(*b)),
        Expr::Unary { op, expr } if op == "-" => match &**expr {
            Expr::Int(s) => parse_int_lit(s).ok().map(|i| Value::Int(-i)),
            Expr::Float(s) => parse_float_lit(s).ok().map(|f| Value::Float(-f)),
            _ => None,
        },
        _ => None,
    }
}

// ------------------------------- 字面量解析 -------------------------------

/// `as` 数值转换语义（对齐 Rust `as`）：宽窄整数截断/符号扩展、整数↔浮点、
/// 浮点→整数向零截断并饱和；非数值或未知目标保持原值（原型宽松）。
fn cast_value(v: &Value, ty: &Type) -> EvalResult<Value> {
    let Type::Named { path, .. } = ty else {
        return Ok(v.clone());
    };
    Ok(cast_numeric(v, path))
}

fn cast_numeric(v: &Value, target: &str) -> Value {
    match (v, target) {
        (Value::Int(i), "f64" | "f32") => Value::Float(*i as f64),
        (Value::Float(f), "f64") => Value::Float(*f),
        (Value::Float(f), "f32") => Value::Float((*f as f32) as f64),
        (Value::Float(f), "i8") => Value::Int(*f as i8 as i64),
        (Value::Float(f), "i16") => Value::Int(*f as i16 as i64),
        (Value::Float(f), "i32") => Value::Int(*f as i32 as i64),
        (Value::Float(f), "i64" | "isize") => Value::Int(*f as i64),
        (Value::Float(f), "u8") => Value::Int(*f as u8 as i64),
        (Value::Float(f), "u16") => Value::Int(*f as u16 as i64),
        (Value::Float(f), "u32") => Value::Int(*f as u32 as i64),
        (Value::Float(f), "u64" | "usize") => Value::Int(*f as u64 as i64),
        (Value::Int(i), "i8") => Value::Int(*i as i8 as i64),
        (Value::Int(i), "i16") => Value::Int(*i as i16 as i64),
        (Value::Int(i), "i32") => Value::Int(*i as i32 as i64),
        (Value::Int(i), "i64" | "i128" | "isize") => Value::Int(*i),
        (Value::Int(i), "u8") => Value::Int(*i as u8 as i64),
        (Value::Int(i), "u16") => Value::Int(*i as u16 as i64),
        (Value::Int(i), "u32") => Value::Int(*i as u32 as i64),
        (Value::Int(i), "u64" | "usize" | "u128") => Value::Int(*i as u64 as i64),
        (Value::Bool(b), "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32"
        | "u64" | "usize") => Value::Int(*b as i64),
        _ => v.clone(),
    }
}

fn parse_int_lit(s: &str) -> Result<i64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let (radix, rest) = if let Some(r) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        (16, r)
    } else if let Some(r) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        (2, r)
    } else if let Some(r) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        (8, r)
    } else {
        (10, t.as_str())
    };
    let suffixes = [
        "i128", "u128", "isize", "usize", "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8",
    ];
    let mut body = rest;
    for suf in suffixes {
        if let Some(cand) = rest.strip_suffix(suf) {
            if !cand.is_empty() && cand.chars().all(|c| c.is_digit(radix)) {
                body = cand;
                break;
            }
        }
    }
    i64::from_str_radix(body, radix).map_err(|e| format!("{e}"))
}

fn parse_float_lit(s: &str) -> Result<f64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let body = t
        .strip_suffix("f32")
        .or_else(|| t.strip_suffix("f64"))
        .unwrap_or(&t);
    body.parse::<f64>().map_err(|e| format!("{e}"))
}

// ------------------------------- 片段辅助 -------------------------------

fn base_type_name(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.clone(),
        Type::Ref { inner, .. } => base_type_name(inner),
        other => linx_syntax::parser::render_type(other),
    }
}

/// 拆分插值表达式与格式说明：`expr:?` -> ("expr", Some("?"))；
/// 注意避免把路径分隔符 `::` 当作格式说明。
fn split_format_spec(content: &str) -> (String, Option<String>) {
    let chars: Vec<char> = content.chars().collect();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' if depth == 0 => {
                let prev = if i > 0 { Some(chars[i - 1]) } else { None };
                let next = chars.get(i + 1).copied();
                if next == Some(':') {
                    i += 2;
                    continue;
                }
                if prev == Some(':') {
                    i += 1;
                    continue;
                }
                let expr: String = chars[..i].iter().collect();
                let spec: String = chars[i + 1..].iter().collect();
                let spec = spec.trim();
                let spec = if spec.is_empty() {
                    None
                } else {
                    Some(spec.to_string())
                };
                return (expr, spec);
            }
            _ => {}
        }
        i += 1;
    }
    (content.to_string(), None)
}

// ----------------------------- REPL 辅助 ------------------------------------

fn looks_like_item(src: &str) -> bool {
    let first = src.split_whitespace().next().unwrap_or("");
    if first.starts_with('@') {
        return true;
    }
    matches!(
        first,
        "fn" | "pub"
            | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "type"
            | "const"
            | "static"
            | "spec"
            | "lemma"
            | "extern"
    )
}

fn format_repl_diag(d: linx_syntax::Diagnostic, offset: u32) -> String {
    let line = d.line.saturating_sub(offset).max(1);
    format!("{}:{}: {}", line, d.col, d.message)
}

fn collect_item_names(kind: &ItemKind, out: &mut Vec<String>) {
    match kind {
        ItemKind::Fn(f) => out.push(f.name.clone()),
        ItemKind::SpecFn(s) => out.push(s.name.clone()),
        ItemKind::Lemma(l) => out.push(l.name.clone()),
        ItemKind::Struct(s) => out.push(s.name.clone()),
        ItemKind::Enum(e) => out.push(e.name.clone()),
        ItemKind::Trait(t) => out.push(t.name.clone()),
        ItemKind::Impl(im) => {
            let ty = base_type_name(&im.self_ty);
            for m in &im.methods {
                out.push(format!("{ty}::{}", m.f.name));
            }
        }
        ItemKind::TypeAlias(t) => out.push(t.name.clone()),
        ItemKind::Const(c) => out.push(c.name.clone()),
        ItemKind::Static(c) => out.push(c.name.clone()),
        ItemKind::ExternBlock(b) => {
            for it in &b.items {
                out.push(it.name.clone());
            }
        }
    }
}

fn last_binding(block: &Block, env: &Env, heap: &Heap) -> Option<String> {
    let last = block.stmts.last()?;
    let name = match &last.stmt {
        Stmt::Let {
            pat: Pattern::Ident(n),
            ..
        }
        | Stmt::Var {
            pat: Pattern::Ident(n),
            ..
        } => n,
        _ => return None,
    };
    let v = env.get(name)?;
    Some(format!("{name} = {}", debug_value(heap, &v)))
}

fn read_escape(chars: &[char], i: usize) -> Option<(char, usize)> {
    let next = *chars.get(i + 1)?;
    let ch = match next {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '0' => '\0',
        '\\' => '\\',
        '"' => '"',
        '\'' => '\'',
        _ => return None,
    };
    Some((ch, i + 2))
}
