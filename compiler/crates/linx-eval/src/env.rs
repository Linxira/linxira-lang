//! 运行时环境：作用域链 + 绑定可变性。
//!
//! 作用域用 `Rc<RefCell<HashMap>>` 组成不可变栈（`child()` 返回新栈），
//! 这样闭包捕获环境时只是克隆一份作用域句柄，块退出后仍能安全持有。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::value::Value;

#[derive(Clone)]
pub struct Binding {
    pub value: Value,
    pub mutable: bool,
}

#[derive(Clone)]
pub struct Env {
    scopes: Vec<Rc<RefCell<HashMap<String, Binding>>>>,
    /// 当前代码所属模块，用于解析非限定函数名与常量。
    pub module: String,
}

impl Env {
    pub fn new(module: &str) -> Self {
        Self {
            scopes: vec![Rc::new(RefCell::new(HashMap::new()))],
            module: module.to_string(),
        }
    }

    pub fn child(&self) -> Self {
        let mut scopes = self.scopes.clone();
        scopes.push(Rc::new(RefCell::new(HashMap::new())));
        Self {
            scopes,
            module: self.module.clone(),
        }
    }

    pub fn define(&self, name: &str, value: Value, mutable: bool) {
        if let Some(scope) = self.scopes.last() {
            scope
                .borrow_mut()
                .insert(name.to_string(), Binding { value, mutable });
        }
    }

    /// 遍历当前环境链中所有绑定值（供 GC 标记根集合使用）。
    pub fn for_each_value(&self, f: &mut dyn FnMut(&Value)) {
        for scope in &self.scopes {
            for b in scope.borrow().values() {
                f(&b.value);
            }
        }
    }

    /// 当前可见的绑定（内层遮蔽外层），按名字排序，供调试器 `locals`/`args` 使用。
    pub fn visible_bindings(&self) -> Vec<(String, Value, bool)> {
        let mut map: HashMap<String, (Value, bool)> = HashMap::new();
        for scope in &self.scopes {
            for (k, b) in scope.borrow().iter() {
                map.insert(k.clone(), (b.value.clone(), b.mutable));
            }
        }
        let mut out: Vec<(String, Value, bool)> =
            map.into_iter().map(|(k, (v, m))| (k, v, m)).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.borrow().get(name) {
                return Some(b.value.clone());
            }
        }
        None
    }

    pub fn assign(&self, name: &str, value: Value) -> Result<(), String> {
        for scope in self.scopes.iter().rev() {
            let mut map = scope.borrow_mut();
            if let Some(b) = map.get_mut(name) {
                if !b.mutable {
                    return Err(format!("变量 `{name}` 不可变（由 let 绑定）"));
                }
                b.value = value;
                return Ok(());
            }
        }
        Err(format!("未定义的变量 `{name}`"))
    }
}
