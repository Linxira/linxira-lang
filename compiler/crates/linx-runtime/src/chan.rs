//! 线程安全的 `Chan` 与全局通道表。
//!
//! `Value::Chan(u64)` 持有全局唯一的通道句柄；通道状态由 `Arc<SharedChan>` 共享，
//! 因此 `spawn` 出的任务线程与主任务可以通过同一个通道通信，并在满/空时挂起与唤醒。
//! 通道本身不依赖某个解释器的堆（不同任务有各自的堆与 GC），故跨任务只能传递
//! 不引用堆对象的「可移植值」（标量、范围、Tuple、Chan 句柄）。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::value::Value;

pub struct ChanState {
    pub cap: usize,
    pub queue: VecDeque<Value>,
    pub closed: bool,
    /// 该通道是否已被跨任务共享（用于限制只传递可移植值）。
    pub shared: bool,
}

/// 带条件变量的共享通道：`cap > 0` 时有界（满时 send 挂起、空时 recv 挂起）。
pub struct SharedChan {
    state: Mutex<ChanState>,
    not_empty: Condvar,
    not_full: Condvar,
}

impl SharedChan {
    pub fn new(cap: usize) -> Self {
        Self {
            state: Mutex::new(ChanState {
                cap,
                queue: VecDeque::new(),
                closed: false,
                shared: false,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
        }
    }

    pub fn mark_shared(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).shared = true;
    }

    pub fn is_shared(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).shared
    }

    /// 发送一个值。`may_block` 为 true 时满队列挂起等待 `recv` 唤醒；
    /// 否则满队列立即报错（保持单线程原型语义）。
    pub fn send(&self, v: Value, may_block: bool) -> Result<(), String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.shared && !is_portable(&v) {
            return Err("跨任务 Chan 只能传递标量/字符串/范围/元组/Chan 句柄（不能转移堆对象）".to_string());
        }
        loop {
            if st.closed {
                return Err("向已关闭的 chan 发送".to_string());
            }
            if st.cap == 0 || st.queue.len() < st.cap {
                st.queue.push_back(v);
                self.not_empty.notify_one();
                return Ok(());
            }
            if !may_block {
                let cap = st.cap;
                return Err(format!(
                    "向已满的 chan 发送（容量 {cap}；同步单线程原型不挂起，请先 recv 或增大容量）"
                ));
            }
            st = self.not_full.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// 接收一个值。`may_block` 为 true 且队列空、未关闭时挂起等待 `send`/`close` 唤醒。
    pub fn recv(&self, may_block: bool) -> Option<Value> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(v) = st.queue.pop_front() {
                self.not_full.notify_one();
                return Some(v);
            }
            if st.closed || !may_block {
                return None;
            }
            st = self.not_empty.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn close(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }

    pub fn len(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).queue.len()
    }

    pub fn capacity(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).cap
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed
    }
}

/// 值是否不引用任何解释器本地堆对象，可安全跨任务传递。
pub fn is_portable(v: &Value) -> bool {
    match v {
        Value::Unit
        | Value::Int(_)
        | Value::Float(_)
        | Value::Bool(_)
        | Value::Char(_)
        | Value::Str(_)
        | Value::Range { .. }
        | Value::Chan(_) => true,
        Value::Tuple(items) => items.iter().all(is_portable),
        _ => false,
    }
}

/// 全局共享通道表。通道句柄跨解释器/任务稳定，关闭后仍保留（避免句柄复用导致悬垂）。
pub struct ChanRegistry {
    next: AtomicU64,
    chans: Mutex<HashMap<u64, Arc<SharedChan>>>,
}

impl ChanRegistry {
    fn new() -> Self {
        Self {
            next: AtomicU64::new(1),
            chans: Mutex::new(HashMap::new()),
        }
    }

    pub fn create(&self, cap: usize) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut map = self.chans.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(id, Arc::new(SharedChan::new(cap)));
        id
    }

    pub fn get(&self, id: u64) -> Option<Arc<SharedChan>> {
        self.chans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
    }
}

pub fn chan_registry() -> &'static ChanRegistry {
    static REGISTRY: OnceLock<ChanRegistry> = OnceLock::new();
    REGISTRY.get_or_init(ChanRegistry::new)
}
