//! 托管堆与可插拔 GC 策略（运行时边界，`linx-runtime`）。
//!
//! 设计要点（与 RFC/`docs/03-core-ir.md` 的 GC 边界对应）：
//! - 运行时值不再用 `Rc` 共享，而是通过 `ObjId` 引用堆对象；堆对象可被回收，
//!   且所有基线策略都**不移动**对象，因此 `.lin` 借用视图在 `.linx` 调用期间地址稳定。
//! - 回收策略实现 [`GcPolicy`]：
//!   - `mark-sweep`（缺省基线）：全局非移动标记-清除；
//!   - `generational`（分代对照）：非移动分代标记-清除，新生代幸存者晋升老年代，
//!     年轻代满触发次回收（只清扫新生代），老年代满触发主回收（全局清扫）；
//!   - `off`：关闭回收（用于对照与调试）。
//! - 根集合由解释器提供：[`Roots`] 列出活跃环境栈与求值临时值。
//!   （M1 原型尚未实现 `.lin` 的显式借用/区域，根集合仅这些。）


use crate::env::Env;
use std::time::{Duration, Instant};

use crate::value::{ClosureObj, Payload, Value};

pub type ObjId = usize;

/// 堆对象种类。
pub enum Obj {
    Array(Vec<Value>),
    /// 插入有序的键值表（`Map`；键值比较用值相等语义）。
    Map(Vec<(Value, Value)>),
    /// 插入有序的去重集合（`Set`）。
    Set(Vec<Value>),
    Fields(Vec<(String, Value)>),
    Payload(Payload),
    Closure(ClosureObj),
}

/// 一次回收的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectKind {
    /// 次回收（只清扫新生代）。
    Minor,
    /// 主回收 / 全量回收（清扫全部代）。
    Major,
    /// 未执行回收（`off`）。
    Off,
}

impl Default for CollectKind {
    fn default() -> Self {
        CollectKind::Major
    }
}

impl CollectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CollectKind::Minor => "minor",
            CollectKind::Major => "major",
            CollectKind::Off => "off",
        }
    }
}

/// 一次回收的统计。
#[derive(Debug, Clone, Copy, Default)]
pub struct CollectStats {
    pub collected: usize,
    pub live: usize,
    pub bytes_live: usize,
    /// 本次回收中从新生代晋升到老年代的对象数。
    pub promoted: usize,
    pub kind: CollectKind,
}

/// 根集合：GC 从这些位置出发追踪可达对象。
pub struct Roots<'a> {
    pub envs: &'a [Env],
    pub values: &'a [Value],
}

/// 可插拔回收策略接口。
pub trait GcPolicy {
    fn name(&self) -> &'static str;
    /// 本轮分配累计是否达到触发阈值。
    fn due(&self, heap: &Heap) -> bool;
    /// 执行一次回收。
    fn collect(&mut self, heap: &mut Heap, roots: &Roots<'_>) -> CollectStats;
    /// 暂停时间统计 `(上次暂停 us, 最大暂停 us, 分片数)`；非增量策略恒为 0。
    fn pause_stats(&self) -> (u64, u64, u64) {
        (0, 0, 0)
    }
}

const MIN_THRESHOLD: usize = 4 * 1024;
/// 分代策略：新生代触发下限（与基线一致）。
const MIN_YOUNG: usize = 4 * 1024;
/// 分代策略：老年代触发下限。
const MIN_OLD: usize = 16 * 1024;

/// 托管堆：槽位数组 + 空闲链表 + 标记位 + 分代标记。
pub struct Heap {
    slots: Vec<Option<Obj>>,
    marks: Vec<bool>,
    /// 是否已晋升到老年代（`false` = 新生代）。
    old: Vec<bool>,
    /// 写屏障记忆集：老对象被可变访问后置位，次回收时据此扫描其年轻引用。
    remembered: Vec<bool>,
    // ---- 增量三色标记 ----
    /// 灰色（已发现、待扫描子引用）位；marks 表示黑色（已扫描完成）。
    gray: Vec<bool>,
    gray_queue: Vec<ObjId>,
    incremental_active: bool,
    sweep_cursor: usize,
    free: Vec<ObjId>,
    pub live: usize,
    pub bytes_live: usize,
    pub bytes_since_gc: usize,
    pub total_allocs: u64,
    /// `mark-sweep` 的触发阈值。
    pub threshold: usize,
    // ---- 分代策略计数 ----
    pub young_live: usize,
    pub old_live: usize,
    pub young_bytes: usize,
    pub old_bytes: usize,
    pub young_since_gc: usize,
    pub young_threshold: usize,
    pub old_threshold: usize,
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

impl Heap {
    pub fn new() -> Self {
        Heap {
            slots: Vec::new(),
            marks: Vec::new(),
            old: Vec::new(),
            remembered: Vec::new(),
            gray: Vec::new(),
            gray_queue: Vec::new(),
            incremental_active: false,
            sweep_cursor: 0,
            free: Vec::new(),
            live: 0,
            bytes_live: 0,
            bytes_since_gc: 0,
            total_allocs: 0,
            threshold: MIN_THRESHOLD,
            young_live: 0,
            old_live: 0,
            young_bytes: 0,
            old_bytes: 0,
            young_since_gc: 0,
            young_threshold: MIN_YOUNG,
            old_threshold: MIN_OLD,
        }
    }

    pub fn alloc(&mut self, obj: Obj) -> ObjId {
        let size = obj_size(&obj);
        let id = if let Some(id) = self.free.pop() {
            self.slots[id] = Some(obj);
            self.marks[id] = false;
            self.old[id] = false;
            self.remembered[id] = false;
            self.gray[id] = false;
            id
        } else {
            self.slots.push(Some(obj));
            self.marks.push(false);
            self.old.push(false);
            self.remembered.push(false);
            self.gray.push(false);
            self.slots.len() - 1
        };
        // 增量三色标记采用「分配即黑」：标记/清扫进行期间新分配的对象会被后续清扫
        // 扫到，若不预先标记就会被误回收（根集合只在开启一轮时着色一次）。
        if self.incremental_active {
            self.marks[id] = true;
        }
        self.live += 1;
        self.bytes_live += size;
        self.bytes_since_gc += size;
        self.total_allocs += 1;
        self.young_live += 1;
        self.young_bytes += size;
        self.young_since_gc += size;
        id
    }

    pub fn is_live(&self, id: ObjId) -> bool {
        self.slots.get(id).map_or(false, |s| s.is_some())
    }

    /// 对象是否已晋升到老年代（仅分代策略有意义；基线策略恒为 `false`）。
    pub fn is_old(&self, id: ObjId) -> bool {
        self.old.get(id).copied().unwrap_or(false)
    }

    pub fn get(&self, id: ObjId) -> &Obj {
        self.slots
            .get(id)
            .and_then(|s| s.as_ref())
            .expect("GC: 访问了已回收的堆对象（根集合漏标）")
    }

    /// 写屏障：对老对象的任何可变访问都保守置位记忆集。
    pub fn write_barrier(&mut self, id: ObjId) {
        if self.remembered.get(id).is_some() && self.old.get(id).copied().unwrap_or(false) {
            self.remembered[id] = true;
        }
        // 增量三色标记的增量更新写屏障：黑对象被修改时重新置灰，
        // 保证其新写入的子引用不会被漏标。
        if self.incremental_active
            && self.marks.get(id).copied().unwrap_or(false)
            && self.slots.get(id).map_or(false, |s| s.is_some())
        {
            self.marks[id] = false;
            self.gray[id] = true;
            self.gray_queue.push(id);
        }
    }

    /// 开启一轮增量标记：把根集合置灰，不一次性遍历全堆。
    pub fn begin_incremental(&mut self, roots: &Roots<'_>) {
        self.incremental_active = true;
        self.sweep_cursor = 0;
        self.gray_queue.clear();
        self.gray.resize(self.slots.len(), false);
        for g in &mut self.gray {
            *g = false;
        }
        for m in &mut self.marks {
            *m = false;
        }
        fn shade(v: &Value, heap: &mut Heap) {
            let mut ids = Vec::new();
            collect_child_ids(v, &mut ids);
            for id in ids {
                heap.shade_gray(id);
            }
        }
        for env in roots.envs {
            env.for_each_value(&mut |v| shade(v, self));
        }
        for v in roots.values {
            shade(v, self);
        }
    }

    fn shade_gray(&mut self, id: ObjId) {
        if self.slots.get(id).map_or(false, |s| s.is_some())
            && !self.marks.get(id).copied().unwrap_or(true)
            && !self.gray.get(id).copied().unwrap_or(true)
        {
            self.gray[id] = true;
            self.gray_queue.push(id);
        }
    }

    /// 有界标记步：最多处理 `budget` 个灰对象，且不超过 `deadline` 时间预算。
    pub fn incremental_mark_step(&mut self, budget: usize, deadline: Duration) -> usize {
        let start = Instant::now();
        let mut steps = 0usize;
        while steps < budget && !self.gray_queue.is_empty() {
            if start.elapsed() >= deadline {
                break;
            }
            let id = self.gray_queue.pop().unwrap();
            if self.slots.get(id).map_or(false, |s| s.is_some()) && self.gray[id] {
                let mut children = Vec::new();
                if let Some(obj) = self.slots[id].as_ref() {
                    for_each_child_id(obj, &mut children);
                }
                for c in children {
                    self.shade_gray(c);
                }
                self.gray[id] = false;
                self.marks[id] = true;
            }
            steps += 1;
        }
        steps
    }

    /// 有界清扫步：从 `sweep_cursor` 起最多处理 `budget` 个槽位。
    /// 返回 `(扫描槽位数, 回收对象数)`。
    pub fn incremental_sweep_step(&mut self, budget: usize, deadline: Duration) -> (usize, usize) {
        let start = Instant::now();
        let mut steps = 0usize;
        let mut collected = 0usize;
        while steps < budget && self.sweep_cursor < self.slots.len() {
            if start.elapsed() >= deadline {
                break;
            }
            let i = self.sweep_cursor;
            self.sweep_cursor += 1;
            if self.slots[i].is_none() {
                continue;
            }
            if self.marks[i] {
                self.marks[i] = false;
                self.old[i] = false;
                self.remembered[i] = false;
            } else {
                if let Some(obj) = self.slots[i].take() {
                    let size = obj_size(&obj);
                    self.bytes_live = self.bytes_live.saturating_sub(size);
                    self.young_live = self.young_live.saturating_sub(1);
                    self.young_bytes = self.young_bytes.saturating_sub(size);
                }
                self.marks[i] = false;
                self.old[i] = false;
                self.remembered[i] = false;
                self.free.push(i);
                collected += 1;
            }
            steps += 1;
        }
        (steps, collected)
    }

    pub fn gray_queue_is_empty(&self) -> bool {
        self.gray_queue.is_empty()
    }

    pub fn slots_len(&self) -> usize {
        self.slots.len()
    }

    pub fn incremental_finished(&self) -> bool {
        !self.incremental_active
    }

    pub fn finish_incremental(&mut self) {
        self.incremental_active = false;
        self.gray_queue.clear();
        self.sweep_cursor = 0;
        for g in &mut self.gray {
            *g = false;
        }
        self.bytes_since_gc = 0;
    }

    pub fn get_mut(&mut self, id: ObjId) -> &mut Obj {
        self.write_barrier(id);
        self.slots
            .get_mut(id)
            .and_then(|s| s.as_mut())
            .expect("GC: 访问了已回收的堆对象（根集合漏标）")
    }

    // ------------------------- 类型化访问（辅助） -------------------------

    /// Array 与 Vec 共用 `Obj::Array` 槽位，统一顺序序列访问。
    pub fn seq_items_mut(&mut self, id: ObjId) -> &mut Vec<Value> {
        self.array_items_mut(id)
    }

    pub fn seq_items(&self, id: ObjId) -> &Vec<Value> {
        match self.get(id) {
            Obj::Array(items) => items,
            other => panic!("GC: 对象 {id} 不是序列（实际 {}）", obj_kind(other)),
        }
    }

    pub fn array_items(&self, id: ObjId) -> &Vec<Value> {
        match self.get(id) {
            Obj::Array(items) => items,
            other => panic!("GC: 对象 {id} 不是 Array（实际 {}）", obj_kind(other)),
        }
    }

    pub fn array_items_mut(&mut self, id: ObjId) -> &mut Vec<Value> {
        let kind = obj_kind(self.get(id));
        match self.get_mut(id) {
            Obj::Array(items) => items,
            _ => panic!("GC: 对象 {id} 不是 Array（实际 {kind}）"),
        }
    }

    pub fn fields(&self, id: ObjId) -> &Vec<(String, Value)> {
        match self.get(id) {
            Obj::Fields(fs) => fs,
            other => panic!("GC: 对象 {id} 不是 Fields（实际 {}）", obj_kind(other)),
        }
    }

    pub fn fields_mut(&mut self, id: ObjId) -> &mut Vec<(String, Value)> {
        let kind = obj_kind(self.get(id));
        match self.get_mut(id) {
            Obj::Fields(fs) => fs,
            _ => panic!("GC: 对象 {id} 不是 Fields（实际 {kind}）"),
        }
    }

    pub fn payload(&self, id: ObjId) -> &Payload {
        match self.get(id) {
            Obj::Payload(p) => p,
            other => panic!("GC: 对象 {id} 不是 Payload（实际 {}）", obj_kind(other)),
        }
    }

    pub fn map_entries(&self, id: ObjId) -> &Vec<(Value, Value)> {
        match self.get(id) {
            Obj::Map(entries) => entries,
            other => panic!("GC: 对象 {id} 不是 Map（实际 {}）", obj_kind(other)),
        }
    }

    pub fn map_entries_mut(&mut self, id: ObjId) -> &mut Vec<(Value, Value)> {
        let kind = obj_kind(self.get(id));
        match self.get_mut(id) {
            Obj::Map(entries) => entries,
            _ => panic!("GC: 对象 {id} 不是 Map（实际 {kind}）"),
        }
    }

    pub fn set_items(&self, id: ObjId) -> &Vec<Value> {
        match self.get(id) {
            Obj::Set(items) => items,
            other => panic!("GC: 对象 {id} 不是 Set（实际 {}）", obj_kind(other)),
        }
    }

    pub fn set_items_mut(&mut self, id: ObjId) -> &mut Vec<Value> {
        let kind = obj_kind(self.get(id));
        match self.get_mut(id) {
            Obj::Set(items) => items,
            _ => panic!("GC: 对象 {id} 不是 Set（实际 {kind}）"),
        }
    }

    pub fn closure(&self, id: ObjId) -> &ClosureObj {
        match self.get(id) {
            Obj::Closure(c) => c,
            other => panic!("GC: 对象 {id} 不是 Closure（实际 {}）", obj_kind(other)),
        }
    }
}

fn obj_kind(obj: &Obj) -> &'static str {
    match obj {
        Obj::Array(_) => "Array",
        Obj::Map(_) => "Map",
        Obj::Set(_) => "Set",
        Obj::Fields(_) => "Fields",
        Obj::Payload(_) => "Payload",
        Obj::Closure(_) => "Closure",
    }
}

fn payload_size(p: &Payload) -> usize {
    match p {
        Payload::Unit => 16,
        Payload::Tuple(items) => 24 + items.capacity() * std::mem::size_of::<Value>(),
        Payload::Struct(fs) => 24 + fs.capacity() * (std::mem::size_of::<Value>() + 24),
    }
}

fn obj_size(obj: &Obj) -> usize {
    let base = std::mem::size_of::<Obj>();
    base + match obj {
        Obj::Array(items) => items.capacity() * std::mem::size_of::<Value>(),
        Obj::Map(entries) => entries.capacity() * std::mem::size_of::<(Value, Value)>(),
        Obj::Set(items) => items.capacity() * std::mem::size_of::<Value>(),
        Obj::Fields(fs) => fs.capacity() * (std::mem::size_of::<Value>() + 24),
        Obj::Payload(p) => payload_size(p),
        Obj::Closure(_) => 64,
    }
}

// ------------------------------- 策略：mark-sweep ---------------------------

/// 缺省基线：非移动 mark-sweep。
#[derive(Default)]
pub struct MarkSweep;

impl GcPolicy for MarkSweep {
    fn name(&self) -> &'static str {
        "mark-sweep"
    }

    fn due(&self, heap: &Heap) -> bool {
        heap.bytes_since_gc >= heap.threshold
    }

    fn collect(&mut self, heap: &mut Heap, roots: &Roots<'_>) -> CollectStats {
        let mut stats = mark_and_sweep(heap, roots, true, false);
        // 自适应阈值：至少保留 MIN_THRESHOLD，约为存活量的两倍，避免抖动。
        heap.threshold = (heap.bytes_live.saturating_mul(2)).max(MIN_THRESHOLD);
        stats.kind = CollectKind::Major;
        stats
    }
}

// ----------------------------- 策略：generational ---------------------------

/// 非移动分代 mark-sweep：
/// - 新对象分配到新生代；
/// - 新生代累计分配达到阈值 → 次回收（minor）：从根 + **记忆集**追踪新生代可达图，
///   只清扫未标记的新生代，幸存者晋升到老年代（老年代对象不移动，`ObjId` 稳定）；
/// - 老年代存活字节达到阈值 → 主回收（major）：全局标记-清除并晋升幸存者。
///
/// 写屏障与记忆集：`Heap::get_mut` 在修改老对象时置位 `remembered[id]`（写屏障，
/// 保守地把整个对象标记为"可能含年轻引用"）。次回收从根 + 记忆集追踪：遇到老对象
/// 时只有 `remembered[id]` 为真才扫描其直接年轻引用，否则跳过，不遍历老→老边；
/// 晋升/清扫/主回收后清除对应位。
#[derive(Default)]
pub struct Generational;

impl GcPolicy for Generational {
    fn name(&self) -> &'static str {
        "generational"
    }

    fn due(&self, heap: &Heap) -> bool {
        heap.young_since_gc >= heap.young_threshold || heap.old_bytes >= heap.old_threshold
    }

    fn collect(&mut self, heap: &mut Heap, roots: &Roots<'_>) -> CollectStats {
        let major = heap.old_bytes >= heap.old_threshold;
        let mut stats = if major {
            mark_and_sweep(heap, roots, true, true)
        } else {
            collect_young(heap, roots)
        };
        heap.young_threshold = (heap.young_bytes.saturating_mul(2)).max(MIN_YOUNG);
        // 老年代阈值只在主回收后重算：若每次次回收都按当前老年代字节翻倍，
        // 阈值会随晋升同步增长，导致主回收永远不触发。
        if major {
            heap.old_threshold = (heap.old_bytes.saturating_mul(2)).max(MIN_OLD);
        }
        stats.kind = if major {
            CollectKind::Major
        } else {
            CollectKind::Minor
        };
        stats
    }
}

/// 关闭回收（对照/调试用）：保留分配计数，不回收。
#[derive(Default)]
pub struct NoGc;

impl GcPolicy for NoGc {
    fn name(&self) -> &'static str {
        "off"
    }

    fn due(&self, _heap: &Heap) -> bool {
        false
    }

    fn collect(&mut self, heap: &mut Heap, _roots: &Roots<'_>) -> CollectStats {
        CollectStats {
            collected: 0,
            live: heap.live,
            bytes_live: heap.bytes_live,
            promoted: 0,
            kind: CollectKind::Off,
        }
    }
}

/// 增量三色标记-清扫：在 safepoint 分片执行，单步暂停受 `step_budget` 与 `max_pause_us` 约束。
/// 写屏障在黑对象被修改时重新置灰，维持三色不变式；所有对象均为非移动，句柄稳定。
pub struct Incremental {
    pub step_budget: usize,
    pub max_pause_us: u64,
    marking: bool,
    pub last_pause_us: u64,
    pub max_observed_pause_us: u64,
    pub slices: u64,
}

impl Incremental {
    pub fn new(step_budget: usize, max_pause_us: u64) -> Self {
        Self {
            step_budget: step_budget.max(1),
            max_pause_us,
            marking: false,
            last_pause_us: 0,
            max_observed_pause_us: 0,
            slices: 0,
        }
    }
}

impl Default for Incremental {
    fn default() -> Self {
        Self::new(64, 200)
    }
}

impl GcPolicy for Incremental {
    fn name(&self) -> &'static str {
        "incremental"
    }

    fn pause_stats(&self) -> (u64, u64, u64) {
        (self.last_pause_us, self.max_observed_pause_us, self.slices)
    }

    fn due(&self, heap: &Heap) -> bool {
        self.marking || heap.bytes_since_gc >= heap.threshold
    }

    fn collect(&mut self, heap: &mut Heap, roots: &Roots<'_>) -> CollectStats {
        let start = Instant::now();
        let deadline = Duration::from_micros(self.max_pause_us);
        let mut collected = 0usize;
        if !self.marking {
            heap.begin_incremental(roots);
            self.marking = true;
            heap.bytes_since_gc = 0;
        }
        if !heap.gray_queue_is_empty() {
            heap.incremental_mark_step(self.step_budget, deadline);
        } else {
            // 标记完成后进入有界清扫；循环直到本片预算耗尽或清扫结束。
            while start.elapsed() < deadline {
                let before = heap.sweep_cursor;
                let (n, freed) = heap.incremental_sweep_step(self.step_budget, deadline);
                collected += freed;
                if n == 0 || heap.sweep_cursor == before || heap.incremental_finished() {
                    break;
                }
            }
            if heap.sweep_cursor >= heap.slots_len() {
                heap.finish_incremental();
                self.marking = false;
            }
        }
        self.last_pause_us = start.elapsed().as_micros() as u64;
        self.max_observed_pause_us = self.max_observed_pause_us.max(self.last_pause_us);
        self.slices += 1;
        CollectStats {
            collected,
            live: heap.live,
            bytes_live: heap.bytes_live,
            promoted: 0,
            kind: CollectKind::Major,
        }
    }
}

fn mark_id(id: ObjId, marks: &mut [bool], work: &mut Vec<ObjId>) {
    if let Some(m) = marks.get_mut(id) {
        if !*m {
            *m = true;
            work.push(id);
        }
    }
}

fn mark_value(v: &Value, marks: &mut [bool], work: &mut Vec<ObjId>) {
    match v {
        Value::Array(id) | Value::Vec(id) | Value::Closure(id) => {
            mark_id(*id, marks, work)
        }
        Value::Map(id) | Value::Set(id) => mark_id(*id, marks, work),
        Value::Struct { fields, .. } => mark_id(*fields, marks, work),
        Value::Enum { payload, .. } => mark_id(*payload, marks, work),
        Value::Tuple(items) => {
            for x in items {
                mark_value(x, marks, work);
            }
        }
        _ => {}
    }
}

fn mark_payload(p: &Payload, marks: &mut [bool], work: &mut Vec<ObjId>) {
    match p {
        Payload::Unit => {}
        Payload::Tuple(items) => {
            for v in items {
                mark_value(v, marks, work);
            }
        }
        Payload::Struct(fs) => {
            for (_, v) in fs {
                mark_value(v, marks, work);
            }
        }
    }
}

/// 标记-清除：先标根可达闭包（工作栈迭代，避免深递归），再线性清扫。
///
/// - `collect_old = false`：只清扫新生代（老年代未标记对象保留）；
/// - `promote = true`：幸存的新生代晋升为老年代。
fn mark_and_sweep(
    heap: &mut Heap,
    roots: &Roots<'_>,
    collect_old: bool,
    promote: bool,
) -> CollectStats {
    let slots = &mut heap.slots;
    let marks = &mut heap.marks;
    let old = &mut heap.old;
    let free = &mut heap.free;
    let mut work: Vec<ObjId> = Vec::new();

    for env in roots.envs {
        env.for_each_value(&mut |v| mark_value(v, marks, &mut work));
    }
    for v in roots.values {
        mark_value(v, marks, &mut work);
    }

    while let Some(id) = work.pop() {
        let Some(obj) = &slots[id] else { continue };
        match obj {
            Obj::Array(items) => {
                for v in items {
                    mark_value(v, marks, &mut work);
                }
            }
            Obj::Map(entries) => {
                for (k, v) in entries {
                    mark_value(k, marks, &mut work);
                    mark_value(v, marks, &mut work);
                }
            }
            Obj::Set(items) => {
                for v in items {
                    mark_value(v, marks, &mut work);
                }
            }
            Obj::Fields(fs) => {
                for (_, v) in fs {
                    mark_value(v, marks, &mut work);
                }
            }
            Obj::Payload(p) => mark_payload(p, marks, &mut work),
            Obj::Closure(c) => {
                c.env
                    .for_each_value(&mut |v| mark_value(v, marks, &mut work));
            }
        }
    }

    let mut collected = 0usize;
    let mut freed_bytes = 0usize;
    let mut promoted = 0usize;
    let mut promoted_bytes = 0usize;
    for i in 0..slots.len() {
        if slots[i].is_none() {
            continue;
        }
        if marks[i] {
            marks[i] = false;
            if promote && !old[i] {
                if let Some(obj) = slots[i].as_ref() {
                    promoted_bytes += obj_size(obj);
                }
                old[i] = true;
                promoted += 1;
            }
        } else if !old[i] || collect_old {
            let was_old = old[i];
            if let Some(obj) = slots[i].take() {
                let size = obj_size(&obj);
                freed_bytes += size;
                if was_old {
                    heap.old_live = heap.old_live.saturating_sub(1);
                    heap.old_bytes = heap.old_bytes.saturating_sub(size);
                } else {
                    heap.young_live = heap.young_live.saturating_sub(1);
                    heap.young_bytes = heap.young_bytes.saturating_sub(size);
                }
            }
            marks[i] = false;
            old[i] = false;
            heap.remembered[i] = false;
            free.push(i);
            collected += 1;
        } else {
            // 次回收：不可达的老对象保留，等主回收处理。
            marks[i] = false;
        }
    }
    if promoted > 0 {
        heap.young_live = heap.young_live.saturating_sub(promoted);
        heap.young_bytes = heap.young_bytes.saturating_sub(promoted_bytes);
        heap.old_live += promoted;
        heap.old_bytes += promoted_bytes;
    }
    // 主回收后所有幸存者都已晋升/保持老年代，不再有年轻引用，清空记忆集。
    for r in heap.remembered.iter_mut() {
        *r = false;
    }
    heap.live = heap.live.saturating_sub(collected);
    heap.bytes_live = heap.bytes_live.saturating_sub(freed_bytes);
    heap.bytes_since_gc = 0;
    heap.young_since_gc = 0;
    CollectStats {
        collected,
        live: heap.live,
        bytes_live: heap.bytes_live,
        promoted,
        kind: CollectKind::Major,
    }
}

/// 直接访问堆对象的子值（供记忆集重建与年轻代追踪复用）。
fn each_child(obj: &Obj, f: &mut dyn FnMut(&Value)) {
    match obj {
        Obj::Array(items) => {
            for v in items {
                f(v);
            }
        }
        Obj::Map(entries) => {
            for (k, v) in entries {
                f(k);
                f(v);
            }
        }
        Obj::Set(items) => {
            for v in items {
                f(v);
            }
        }
        Obj::Fields(fs) => {
            for (_, v) in fs {
                f(v);
            }
        }
        Obj::Payload(p) => match p {
            Payload::Unit => {}
            Payload::Tuple(items) => {
                for v in items {
                    f(v);
                }
            }
            Payload::Struct(fs) => {
                for (_, v) in fs {
                    f(v);
                }
            }
        },
        Obj::Closure(c) => c.env.for_each_value(&mut |v| f(v)),
    }
}

/// 收集单个堆对象直接引用的全部子对象 id。
fn for_each_child_id(obj: &Obj, out: &mut Vec<ObjId>) {
    match obj {
        Obj::Array(items) => {
            for v in items {
                collect_child_ids(v, out);
            }
        }
        Obj::Map(entries) => {
            for (k, v) in entries {
                collect_child_ids(k, out);
                collect_child_ids(v, out);
            }
        }
        Obj::Set(items) => {
            for v in items {
                collect_child_ids(v, out);
            }
        }
        Obj::Fields(fs) => {
            for (_, v) in fs {
                collect_child_ids(v, out);
            }
        }
        Obj::Payload(p) => match p {
            Payload::Unit => {}
            Payload::Tuple(items) => {
                for v in items {
                    collect_child_ids(v, out);
                }
            }
            Payload::Struct(fs) => {
                for (_, v) in fs {
                    collect_child_ids(v, out);
                }
            }
        },
        Obj::Closure(c) => c.env.for_each_value(&mut |v| collect_child_ids(v, out)),
    }
}

/// 收集值直接引用的所有堆对象 id（含老对象；由 `TraceCtx::touch` 再按代过滤）。
fn collect_child_ids(v: &Value, out: &mut Vec<ObjId>) {
    match v {
        Value::Array(id)
        | Value::Vec(id)
        | Value::Closure(id)
        | Value::Struct { fields: id, .. }
        | Value::Enum { payload: id, .. } => out.push(*id),
        Value::Map(id) | Value::Set(id) => out.push(*id),
        Value::Tuple(items) => {
            for x in items {
                collect_child_ids(x, out);
            }
        }
        _ => {}
    }
}

struct TraceCtx<'a> {
    slots: &'a [Option<Obj>],
    old: &'a [bool],
    remembered: &'a [bool],
    marks: Vec<bool>,
    work: Vec<ObjId>,
    scanned_old: Vec<bool>,
}

impl<'a> TraceCtx<'a> {
    fn touch_value(&mut self, v: &Value) {
        match v {
            Value::Array(id)
            | Value::Vec(id)
            | Value::Closure(id)
            | Value::Struct { fields: id, .. }
            | Value::Enum { payload: id, .. } => self.touch(*id),
            Value::Map(id) | Value::Set(id) => self.touch(*id),
            Value::Tuple(items) => {
                for x in items {
                    self.touch_value(x);
                }
            }
            _ => {}
        }
    }

    fn touch(&mut self, id: ObjId) {
        if id >= self.slots.len() || self.slots[id].is_none() {
            return;
        }
        if self.old.get(id).copied().unwrap_or(false) {
            // 老对象：只有写屏障置位记忆集的对象才需要扫描年轻引用（且只扫一次）。
            if !self.remembered.get(id).copied().unwrap_or(false) || self.scanned_old[id] {
                return;
            }
            self.scanned_old[id] = true;
            let mut children: Vec<ObjId> = Vec::new();
            if let Some(obj) = &self.slots[id] {
                each_child(obj, &mut |v| collect_child_ids(v, &mut children));
            }
            for c in children {
                self.touch(c);
            }
            return;
        }
        if !self.marks[id] {
            self.marks[id] = true;
            self.work.push(id);
        }
    }
}

/// 次回收：根 + 写屏障记忆集 → 只追踪新生代可达图 → 清扫新生代并晋升幸存者。
fn collect_young(heap: &mut Heap, roots: &Roots<'_>) -> CollectStats {
    let len = heap.slots.len();
    let mut ctx = TraceCtx {
        slots: &heap.slots,
        old: &heap.old,
        remembered: &heap.remembered,
        marks: vec![false; len],
        work: Vec::new(),
        scanned_old: vec![false; len],
    };
    for env in roots.envs {
        env.for_each_value(&mut |v| ctx.touch_value(v));
    }
    for v in roots.values {
        ctx.touch_value(v);
    }
    while let Some(id) = ctx.work.pop() {
        let mut children: Vec<ObjId> = Vec::new();
        if let Some(obj) = &ctx.slots[id] {
            each_child(obj, &mut |v| collect_child_ids(v, &mut children));
        }
        for c in children {
            ctx.touch(c);
        }
    }
    let marks = ctx.marks;

    let mut collected = 0usize;
    let mut freed_bytes = 0usize;
    let mut promoted = 0usize;
    let mut promoted_bytes = 0usize;
    for i in 0..len {
        heap.marks[i] = false;
        if heap.slots[i].is_none() {
            heap.remembered[i] = false;
            continue;
        }
        if marks[i] && !heap.old[i] {
            if let Some(obj) = &heap.slots[i] {
                promoted_bytes += obj_size(obj);
            }
            heap.old[i] = true;
            heap.remembered[i] = false;
            promoted += 1;
        } else if !marks[i] && !heap.old[i] {
            if let Some(obj) = heap.slots[i].take() {
                let size = obj_size(&obj);
                freed_bytes += size;
                heap.young_live = heap.young_live.saturating_sub(1);
                heap.young_bytes = heap.young_bytes.saturating_sub(size);
            }
            heap.remembered[i] = false;
            heap.free.push(i);
            collected += 1;
        }
        // 存活老对象保持不变（记忆集位保留，供下次次回收继续使用）。
    }
    if promoted > 0 {
        heap.young_live = heap.young_live.saturating_sub(promoted);
        heap.young_bytes = heap.young_bytes.saturating_sub(promoted_bytes);
        heap.old_live += promoted;
        heap.old_bytes += promoted_bytes;
    }
    heap.live = heap.live.saturating_sub(collected);
    heap.bytes_live = heap.bytes_live.saturating_sub(freed_bytes);
    heap.bytes_since_gc = 0;
    heap.young_since_gc = 0;
    CollectStats {
        collected,
        live: heap.live,
        bytes_live: heap.bytes_live,
        promoted,
        kind: CollectKind::Minor,
    }
}

/// 为调试器/统计提供堆摘要（尚未回收的空闲槽不计）。
pub fn heap_summary(heap: &Heap) -> String {
    format!(
        "live={} bytes={} allocs={} threshold={}",
        heap.live, heap.bytes_live, heap.total_allocs, heap.threshold
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array_of(n: usize, fill: i64) -> Obj {
        Obj::Array(vec![Value::Int(fill); n])
    }

    #[test]
    fn incremental_write_barrier_regrays_mutated_black_object() {
        let mut heap = Heap::new();
        let root = heap.alloc(Obj::Array(vec![Value::Int(1)]));
        let child = heap.alloc(array_of(4, 7));
        let fresh = heap.alloc(array_of(4, 9));
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root)],
        };
        heap.begin_incremental(&roots);
        // 扫描根使其变黑；child/fresh 尚未被引用，保持白色。
        while !heap.gray_queue_is_empty() {
            heap.incremental_mark_step(16, Duration::from_millis(10));
        }
        assert!(heap.marks[root] && !heap.marks[child]);
        // 黑对象被修改指向白色对象：写屏障应重新置灰根，避免漏标 child。
        heap.array_items_mut(root)[0] = Value::Array(child);
        assert_eq!(heap.gray_queue.len(), 1, "写屏障应重新置灰被修改的黑对象");
        while !heap.gray_queue_is_empty() {
            heap.incremental_mark_step(16, Duration::from_millis(10));
        }
        assert!(heap.marks[child], "写屏障保护的新引用应被标黑");
        heap.incremental_sweep_step(64, Duration::from_millis(10));
        heap.finish_incremental();
        assert!(heap.is_live(root) && heap.is_live(child), "可达对象必须存活");
        assert!(!heap.is_live(fresh), "不可达对象应被回收");
    }

    #[test]
    fn incremental_keeps_objects_allocated_during_cycle() {
        let mut heap = Heap::new();
        let root = heap.alloc(Obj::Array(vec![Value::Int(1)]));
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root)],
        };
        heap.begin_incremental(&roots);
        while !heap.gray_queue_is_empty() {
            heap.incremental_mark_step(16, Duration::from_millis(10));
        }
        // 标记完成、清扫尚未开始时新分配的对象采用「分配即黑」，不能被同轮清扫误回收。
        let late = heap.alloc(array_of(8, 5));
        assert!(heap.marks[late], "增量周期内新分配对象应直接置黑");
        for _ in 0..10 {
            heap.incremental_sweep_step(64, Duration::from_millis(10));
        }
        heap.finish_incremental();
        assert!(
            heap.is_live(root) && heap.is_live(late),
            "周期内新分配对象必须存活"
        );
    }

    #[test]
    fn map_and_set_children_are_traced_by_gc() {
        let mut heap = Heap::new();
        let mut gc = MarkSweep;
        let val = heap.alloc(array_of(8, 3));
        let mp = heap.alloc(Obj::Map(vec![(
            Value::Str("k".to_string()),
            Value::Array(val),
        )]));
        let st = heap.alloc(Obj::Set(vec![Value::Array(val)]));
        let garbage = heap.alloc(array_of(8, 4));
        let roots = Roots {
            envs: &[],
            values: &[Value::Map(mp), Value::Set(st)],
        };
        let stats = gc.collect(&mut heap, &roots);
        assert!(
            heap.is_live(mp) && heap.is_live(st) && heap.is_live(val),
            "Map 键值 / Set 元素必须被 GC 追踪"
        );
        assert!(!heap.is_live(garbage), "不可达对象应被回收");
        assert_eq!(stats.collected, 1);
    }

    #[test]
    fn generational_minor_collects_young_and_promotes_survivors() {
        let mut heap = Heap::new();
        let mut gc = Generational;
        // 每个对象 128 个 Value，确保很快超过 4KB 阈值。
        let root = heap.alloc(array_of(128, 1));
        let garbage: Vec<ObjId> = (0..100).map(|_| heap.alloc(array_of(128, 2))).collect();
        assert!(gc.due(&heap), "新生代分配应触发回收");
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root)],
        };
        let stats = gc.collect(&mut heap, &roots);
        assert_eq!(stats.kind, CollectKind::Minor);
        assert!(stats.collected >= 90, "应回收大部分垃圾: {stats:?}");
        assert_eq!(stats.promoted, 1, "唯一幸存者应晋升: {stats:?}");
        assert!(heap.is_live(root) && heap.is_old(root));
        assert!(!heap.is_live(garbage[0]));
        assert_eq!(heap.young_live, 0);
        assert_eq!(heap.old_live, 1);
        assert_eq!(heap.live, 1);
        assert!(heap.young_bytes == 0 && heap.old_bytes > 0);
    }

    #[test]
    fn generational_major_collects_unreachable_old_objects() {
        let mut heap = Heap::new();
        let mut gc = Generational;
        let root = heap.alloc(array_of(128, 1));
        let old_garbage = heap.alloc(array_of(128, 2));
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root), Value::Array(old_garbage)],
        };
        let _ = gc.collect(&mut heap, &roots); // 次回收：两个都晋升
        assert!(heap.is_old(root) && heap.is_old(old_garbage));

        // 下一轮：old_garbage 不再可达，且强制触发主回收。
        heap.old_threshold = 1;
        let young_garbage = heap.alloc(array_of(128, 3));
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root)],
        };
        let stats = gc.collect(&mut heap, &roots);
        assert_eq!(stats.kind, CollectKind::Major);
        assert!(heap.is_live(root));
        assert!(!heap.is_live(old_garbage), "主回收应清扫不可达老对象");
        assert!(!heap.is_live(young_garbage));
        assert_eq!(heap.live, 1);
        assert_eq!(heap.old_live, 1);
        assert_eq!(heap.young_live, 0);
    }

    #[test]
    fn mark_sweep_keeps_working_after_extraction() {
        let mut heap = Heap::new();
        let mut gc = MarkSweep;
        let root = heap.alloc(array_of(128, 1));
        let garbage = heap.alloc(array_of(128, 2));
        let roots = Roots {
            envs: &[],
            values: &[Value::Array(root)],
        };
        let stats = gc.collect(&mut heap, &roots);
        assert_eq!(stats.kind, CollectKind::Major);
        assert_eq!(stats.collected, 1);
        assert!(heap.is_live(root) && !heap.is_live(garbage));
        assert_eq!(heap.young_live, 1, "基线策略不做分代晋升");
    }

    #[test]
    fn generational_minor_uses_remembered_set_for_old_to_young_edges() {
        let mut heap = Heap::new();
        let mut gc = Generational;
        // 1) 先构造并晋升一个老对象（字段初始为标量）。
        let holder = heap.alloc(Obj::Fields(vec![("x".to_string(), Value::Int(0))]));
        let roots = Roots {
            envs: &[],
            values: &[Value::Struct {
                name: "Holder".to_string(),
                fields: holder,
            }],
        };
        let _ = gc.collect(&mut heap, &roots);
        assert!(heap.is_old(holder), "首轮次回收应晋升 holder");

        // 2) 分配两个新生代对象：young 被写入老对象字段（模拟写屏障缺失，由记忆集重建发现），
        //    garbage 只在局部（无根）。
        let young = heap.alloc(array_of(128, 7));
        let garbage = heap.alloc(array_of(128, 8));
        heap.fields_mut(holder)[0].1 = Value::Array(young);
        assert!(gc.due(&heap));
        let stats = gc.collect(&mut heap, &roots);
        assert_eq!(stats.kind, CollectKind::Minor);
        assert!(heap.is_live(young), "老对象字段引用的新生代必须通过记忆集存活");
        assert!(heap.is_old(young), "幸存新生代应晋升");
        assert!(!heap.is_live(garbage), "不可达新生代应被次回收清扫");
        assert_eq!(heap.old_live, 2);
        assert_eq!(heap.live, 2);
        let _ = garbage;
    }
}
