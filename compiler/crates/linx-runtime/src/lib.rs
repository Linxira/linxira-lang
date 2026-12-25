//! Linxira 托管运行时：值表示、环境、托管堆与可插拔 GC 策略。
//!
//! 与解释器（`linx-eval`）分离，作为独立的运行时边界：
//! - [`value`]：运行时值（聚合对象用 `ObjId` 句柄引用堆对象）；
//! - [`env`]：作用域链与绑定可变性；
//! - [`heap`]：托管堆、[`GcPolicy`] 接口与策略实现：
//!   - `mark-sweep`（缺省基线，非移动）
//!   - `generational`（非移动分代 mark-sweep：新生代晋升 + 次/主回收）
//!   - `off`（关闭回收，对照用）

pub mod chan;
pub mod env;
pub mod heap;
pub mod value;

pub use chan::{chan_registry, is_portable, ChanState, SharedChan};
pub use heap::{
    CollectKind, CollectStats, GcPolicy, Generational, Heap, Incremental, MarkSweep, NoGc, Obj,
    ObjId, Roots,
};
