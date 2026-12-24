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

use std::collections::VecDeque;

use crate::env::Env;
use crate::value::{ChanState, ClosureObj, Payload, Value};

pub type ObjId = usize;

/// 堆对象种类。
pub enum Obj {
    Array(Vec<Value>),
    Fields(Vec<(String, Value)>),
    Payload(Payload),
    Chan(ChanState),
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
            id
        } else {
            self.slots.push(Some(obj));
            self.marks.push(false);
            self.old.push(false);
            self.slots.len() - 1
        };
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

    pub fn get_mut(&mut self, id: ObjId) -> &mut Obj {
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

    pub fn chan_mut(&mut self, id: ObjId) -> &mut ChanState {
        let kind = obj_kind(self.get(id));
        match self.get_mut(id) {
            Obj::Chan(st) => st,
            _ => panic!("GC: 对象 {id} 不是 Chan（实际 {kind}）"),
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
        Obj::Fields(_) => "Fields",
        Obj::Payload(_) => "Payload",
        Obj::Chan(_) => "Chan",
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
        Obj::Fields(fs) => fs.capacity() * (std::mem::size_of::<Value>() + 24),
        Obj::Payload(p) => payload_size(p),
        Obj::Chan(st) => st.queue.capacity() * std::mem::size_of::<Value>() + 32,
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
/// - 新生代累计分配达到阈值 → 次回收（minor）：标记可达图，清扫未标记的新生代，
///   幸存的新生代晋升到老年代（老年代对象不移动，`ObjId` 稳定）；
/// - 老年代存活字节达到阈值 → 主回收（major）：全局标记-清除并晋升幸存者。
///
/// 说明：为了不引入写屏障，次回收仍从根出发做完整标记（老对象也参与遍历），
/// 但只清扫新生代；这换来实现简单与可对照的统计（minor/major/promoted）。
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
        let mut stats = mark_and_sweep(heap, roots, major, true);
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
        Value::Array(id) | Value::Vec(id) | Value::Chan(id) | Value::Closure(id) => {
            mark_id(*id, marks, work)
        }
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
            Obj::Fields(fs) => {
                for (_, v) in fs {
                    mark_value(v, marks, &mut work);
                }
            }
            Obj::Payload(p) => mark_payload(p, marks, &mut work),
            Obj::Chan(st) => {
                for v in &st.queue {
                    mark_value(v, marks, &mut work);
                }
            }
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

/// 为调试器/统计提供堆摘要（尚未回收的空闲槽不计）。
pub fn heap_summary(heap: &Heap) -> String {
    format!(
        "live={} bytes={} allocs={} threshold={}",
        heap.live, heap.bytes_live, heap.total_allocs, heap.threshold
    )
}

/// 供 `Chan` 状态构造使用（保持与旧值布局一致）。
pub fn empty_chan(cap: usize) -> ChanState {
    ChanState {
        cap,
        queue: VecDeque::new(),
        closed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array_of(n: usize, fill: i64) -> Obj {
        Obj::Array(vec![Value::Int(fill); n])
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
}
