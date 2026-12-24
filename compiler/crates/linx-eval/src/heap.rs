//! 托管堆与可插拔 GC 策略（M1 原型：基线为非移动 mark-sweep）。
//!
//! 设计要点（与 RFC/`docs/03-core-ir.md` 的 GC 边界对应）：
//! - 运行时值不再用 `Rc` 共享，而是通过 `ObjId` 引用堆对象；堆对象可被回收，
//!   且当前基线 GC **不移动**对象，因此 `.lin` 借用视图在 `.linx` 调用期间地址稳定。
//! - 回收策略实现 [`GcPolicy`]：`mark-sweep` 是缺省基线，`off` 关闭回收（用于对照与调试）。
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

/// 一次回收的统计。
#[derive(Debug, Clone, Copy, Default)]
pub struct CollectStats {
    pub collected: usize,
    pub live: usize,
    pub bytes_live: usize,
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

/// 托管堆：槽位数组 + 空闲链表 + 标记位。
pub struct Heap {
    slots: Vec<Option<Obj>>,
    marks: Vec<bool>,
    free: Vec<ObjId>,
    pub live: usize,
    pub bytes_live: usize,
    pub bytes_since_gc: usize,
    pub total_allocs: u64,
    pub threshold: usize,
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
            free: Vec::new(),
            live: 0,
            bytes_live: 0,
            bytes_since_gc: 0,
            total_allocs: 0,
            threshold: MIN_THRESHOLD,
        }
    }

    pub fn alloc(&mut self, obj: Obj) -> ObjId {
        let size = obj_size(&obj);
        let id = if let Some(id) = self.free.pop() {
            self.slots[id] = Some(obj);
            self.marks[id] = false;
            id
        } else {
            self.slots.push(Some(obj));
            self.marks.push(false);
            self.slots.len() - 1
        };
        self.live += 1;
        self.bytes_live += size;
        self.bytes_since_gc += size;
        self.total_allocs += 1;
        id
    }

    pub fn is_live(&self, id: ObjId) -> bool {
        self.slots.get(id).map_or(false, |s| s.is_some())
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
        let stats = mark_sweep(heap, roots);
        // 自适应阈值：至少保留 MIN_THRESHOLD，约为存活量的两倍，避免抖动。
        heap.threshold = (heap.bytes_live.saturating_mul(2)).max(MIN_THRESHOLD);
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
fn mark_sweep(heap: &mut Heap, roots: &Roots<'_>) -> CollectStats {
    let slots = &mut heap.slots;
    let marks = &mut heap.marks;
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
    for i in 0..slots.len() {
        if slots[i].is_none() {
            continue;
        }
        if marks[i] {
            marks[i] = false;
        } else {
            if let Some(obj) = slots[i].take() {
                freed_bytes += obj_size(&obj);
            }
            marks[i] = false;
            free.push(i);
            collected += 1;
        }
    }
    heap.live = heap.live.saturating_sub(collected);
    heap.bytes_live = heap.bytes_live.saturating_sub(freed_bytes);
    heap.bytes_since_gc = 0;
    CollectStats {
        collected,
        live: heap.live,
        bytes_live: heap.bytes_live,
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
