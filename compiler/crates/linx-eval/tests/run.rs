use std::path::Path;

use linx_eval::{Interp, RunOutcome};

fn example_path(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples")
        .join(rel)
}

fn run_full(rel: &str, gc: &str) -> RunOutcome {
    let path = example_path(rel);
    Interp::run_file_with(&path, gc)
        .unwrap_or_else(|e| panic!("运行 {}（gc={gc}）失败: {e}", path.display()))
}

fn run(rel: &str) -> String {
    run_full(rel, "mark-sweep").stdout
}

#[test]
fn runs_hello_go_profile() {
    assert_eq!(run("hello.linx"), "hello, world\nsum = 15\n10 / 2 = 5\n");
}

#[test]
fn runs_ringbuf_structured_concurrency() {
    assert_eq!(run("ringbuf.linx"), "sum of squares = 328350\n");
}

#[test]
fn runs_tour_base_syntax() {
    assert_eq!(run("tour/base.linx"), "hello\nrect 3x4\nanswer = 85\n");
}

#[test]
fn gc_stress_collects_and_preserves_live_data() {
    let out = run_full("gc_stress.linx", "mark-sweep");
    assert_eq!(
        out.stdout,
        "kept = 2000\ntotal = 72000\nfirst = 36\nlast = 36\n"
    );
    let g = &out.gc;
    assert!(g.collections > 0, "压力样例应触发回收: {g:?}");
    assert!(g.collected > 0, "应实际回收垃圾对象: {g:?}");
    // 2000 次迭代每次约 3 个临时对象 + 少量闭包内分配；没有回收会留下数千个存活对象。
    assert!(
        g.live_objects < 500,
        "回收后存活对象应受限，实际 {}: {g:?}",
        g.live_objects
    );
    assert!(g.total_allocs > 2000, "应发生数千次分配: {g:?}");
}

#[test]
fn gc_off_keeps_semantics_but_never_collects() {
    let on = run_full("gc_stress.linx", "mark-sweep");
    let off = run_full("gc_stress.linx", "off");
    assert_eq!(on.stdout, off.stdout, "开/关 GC 语义必须一致");
    assert_eq!(off.gc.collections, 0);
    assert_eq!(off.gc.policy, "off");
    assert!(
        off.gc.live_objects > 2000,
        "关闭回收时对象只增不减: {off:?}"
    );
    assert!(off.gc.bytes_live > on.gc.bytes_live);
}

#[test]
fn generational_gc_matches_mark_sweep_semantics() {
    let ms = run_full("gc_stress.linx", "mark-sweep");
    let gen = run_full("gc_stress.linx", "generational");
    let off = run_full("gc_stress.linx", "off");
    assert_eq!(ms.stdout, gen.stdout, "mark-sweep / generational 输出必须一致");
    assert_eq!(ms.stdout, off.stdout, "开/关 GC 输出必须一致");
    assert_eq!(gen.gc.policy, "generational");
    assert!(gen.gc.collections > 0, "分代策略应触发回收: {:?}", gen.gc);
    assert!(gen.gc.minor_collections > 0, "应发生次回收: {:?}", gen.gc);
    assert!(gen.gc.promoted > 0, "存活对象应晋升老年代: {:?}", gen.gc);
    assert!(gen.gc.collected > 0, "应回收垃圾对象: {:?}", gen.gc);
    assert!(
        gen.gc.live_objects < 500,
        "分代回收后存活对象应受限，实际 {}: {:?}",
        gen.gc.live_objects,
        gen.gc
    );
    assert_eq!(ms.gc.minor_collections, 0);
    assert!(ms.gc.major_collections > 0);
}

#[test]
fn generational_gc_major_collects_retained_growth() {
    let dir = std::env::temp_dir().join(format!("linx_gen_keep_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("gen_keep.linx");
    std::fs::write(
        &path,
        r#"module gen_keep

fn main() {
    var keep: Vec<Vec<i64>> = Vec::new()
    var i = 0
    while i < 2500 {
        var v: Vec<i64> = Vec::new()
        var j = 0
        while j < 64 {
            v.push(j)
            j += 1
        }
        keep.push(v)
        i += 1
    }
    let n = keep.len()
    println("kept={n}")
}
"#,
    )
    .unwrap();
    let ms = Interp::run_file_with(&path, "mark-sweep").expect("mark-sweep 运行");
    let gen = Interp::run_file_with(&path, "generational").expect("generational 运行");
    assert_eq!(ms.stdout, "kept=2500\n");
    assert_eq!(ms.stdout, gen.stdout);
    assert!(
        gen.gc.major_collections > 0,
        "老年代增长应触发主回收: {:?}",
        gen.gc
    );
    assert!(gen.gc.minor_collections > 0, "应发生次回收: {:?}", gen.gc);
    assert!(gen.gc.promoted > 0, "应有对象晋升: {:?}", gen.gc);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unknown_gc_policy_is_rejected() {
    let err = Interp::with_gc("bogus").err().expect("未知策略应报错");
    assert!(
        err.contains("mark-sweep") && err.contains("generational") && err.contains("off"),
        "{err}"
    );
}

#[test]
fn bounded_chan_enforces_capacity_and_reports_state() {
    let dir = std::env::temp_dir().join(format!("linx_chan_cap_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("chan_cap.linx");
    std::fs::write(
        &path,
        r#"module chan_cap

fn main() {
    let ch: Chan<i64> = Chan::new(2)
    println("cap={ch.capacity()} empty={ch.is_empty()}")
    ch.send(1)
    ch.send(2)
    println("len={ch.len()} empty={ch.is_empty()}")
    println("first={ch.recv().unwrap_or(-1)}")
    ch.close()
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "mark-sweep").expect("容量内运行应成功");
    assert_eq!(out.stdout, "cap=2 empty=true\nlen=2 empty=false\nfirst=1\n");

    let full_path = dir.join("chan_full.linx");
    std::fs::write(
        &full_path,
        r#"module chan_full

fn main() {
    let ch: Chan<i64> = Chan::new(1)
    ch.send(1)
    ch.send(2)
}
"#,
    )
    .unwrap();
    let err = Interp::run_file_with(&full_path, "mark-sweep")
        .err()
        .expect("满容量 send 应报运行时错误");
    assert!(
        err.contains("已满") && err.contains("容量 1"),
        "错误信息应说明容量：{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_and_write_file_builtins() {
    let dir = std::env::temp_dir().join(format!("linx_io_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("io_data.txt");
    let data_s = data.to_string_lossy().replace('\\', "/");
    let src_path = dir.join("io_prog.linx");
    std::fs::write(
        &src_path,
        format!(
            r#"module io_prog

fn main() {{
    let w = write_file("{data_s}", "hello io")
    match w {{
        Ok(_) => println("wrote"),
        Err(e) => println("werr={{e}}"),
    }}
    let r = read_file("{data_s}")
    match r {{
        Ok(s) => println("read={{s}}"),
        Err(e) => println("rerr={{e}}"),
    }}
    match read_file("{data_s}.missing") {{
        Ok(_) => println("unexpected"),
        Err(_) => println("missing-err"),
    }}
}}
"#
        ),
    )
    .unwrap();
    let out = Interp::run_file_with(&src_path, "mark-sweep").expect("IO 测试运行");
    assert_eq!(out.stdout, "wrote\nread=hello io\nmissing-err\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spawn_runs_concurrently_with_bounded_chan_backpressure() {
    let dir = std::env::temp_dir().join(format!("linx_spawn_bp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("spawn_bp.linx");
    std::fs::write(
        &path,
        r#"module spawn_bp

fn producer(n: i64, ch: Chan<i64>) {
    for i in 0..n {
        ch.send(i * i)
    }
    ch.close()
}

fn main() {
    // 容量 1：send 满时挂起，主任务 for v in ch 腾出空间后唤醒
    let ch: Chan<i64> = Chan::new(1)
    scope {
        spawn producer(100, ch)
        var total: i64 = 0
        for v in ch {
            total += v
        }
        println("sum of squares = {total}")
    }
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "mark-sweep").expect("并发背压应成功");
    assert_eq!(out.stdout, "sum of squares = 328350\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spawn_scope_joins_children_and_merges_output() {
    let dir = std::env::temp_dir().join(format!("linx_spawn_join_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("spawn_join.linx");
    std::fs::write(
        &path,
        r#"module spawn_join

fn worker(id: i64, ch: Chan<i64>) {
    for k in 0..20 {
        ch.send(id * 100 + k)
    }
    println("worker {id} done")
}

fn main() {
    let ch: Chan<i64> = Chan::new(2)
    scope {
        spawn worker(1, ch)
        spawn worker(2, ch)
        spawn worker(3, ch)
        var count = 0
        var sum = 0
        while count < 60 {
            let opt = ch.recv()
            match opt {
                Some(v) => {
                    count += 1
                    sum += v
                }
                None => {}
            }
        }
        println("count={count} sum={sum}")
    }
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "generational").expect("多任务汇合应成功");
    let mut lines: Vec<&str> = out.stdout.lines().collect();
    lines.sort();
    assert_eq!(lines.len(), 4, "{}", out.stdout);
    assert_eq!(lines[0], "count=60 sum=12570", "{}", out.stdout);
    assert_eq!(lines[1], "worker 1 done");
    assert_eq!(lines[2], "worker 2 done");
    assert_eq!(lines[3], "worker 3 done");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spawn_error_propagates_on_scope_exit() {
    let dir = std::env::temp_dir().join(format!("linx_spawn_err_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("spawn_err.linx");
    std::fs::write(
        &path,
        r#"module spawn_err

fn bad() {
    missing_fn()
}

fn main() {
    scope {
        spawn bad()
    }
    println("unreachable")
}
"#,
    )
    .unwrap();
    let err = Interp::run_file_with(&path, "mark-sweep")
        .err()
        .expect("子任务错误应在 scope 退出时传播");
    assert!(err.contains("未定义的函数"), "应报子任务错误：{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shared_chan_rejects_non_portable_heap_values() {
    let dir = std::env::temp_dir().join(format!("linx_chan_port_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("chan_port.linx");
    std::fs::write(
        &path,
        r#"module chan_port

fn main() {
    let ch: Chan<Vec<i64>> = Chan::new(1)
    scope {
        spawn {
            let v: Vec<i64> = Vec::new()
            ch.send(v)
        }
    }
}
"#,
    )
    .unwrap();
    let err = Interp::run_file_with(&path, "mark-sweep")
        .err()
        .expect("跨任务发送堆对象应报错");
    assert!(err.contains("跨任务 Chan"), "错误信息应说明限制：{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vm_string_literals_unescape_braces_and_interpolation() {
    let dir = std::env::temp_dir().join(format!("linx_brace_escape_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("brace_escape.linx");
    std::fs::write(
        &path,
        r#"module brace_escape
fn close_pair() -> string {
    return "}}"
}
fn wrap(n: i64) -> string {
    return "{{x}}={n}"
}
fn main() {
    let a = close_pair()
    let b = "}}"
    println("{a.len()} {b.len()} {a}{b}")
    println(wrap(7))
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "mark-sweep").expect("字符串转义运行应成功");
    assert_eq!(out.stdout, "1 1 }}\n{x}=7\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn incremental_gc_matches_mark_sweep_and_reports_pause_budget() {
    let dir = std::env::temp_dir().join(format!("linx_inc_gc_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inc_gc.linx");
    std::fs::write(
        &path,
        r#"module inc_gc

fn main() {
    var kept: Vec<i64> = Vec::new()
    var i = 0
    while i < 400 {
        var tmp: Vec<i64> = Vec::new()
        var j = 0
        while j < 16 {
            tmp.push(i * 100 + j)
            j += 1
        }
        if i % 4 == 0 {
            kept.push(tmp[0] + tmp[15])
        }
        i += 1
    }
    let n = kept.len()
    let total = kept[0] + kept[n - 1]
    println("kept={n} sum={total}")
}
"#,
    )
    .unwrap();
    let base = Interp::run_file_with(&path, "mark-sweep").expect("mark-sweep 应成功");
    let inc = Interp::run_file_with(&path, "incremental").expect("incremental 应成功");
    assert_eq!(base.stdout, inc.stdout);
    assert_eq!(inc.gc.policy, "incremental");
    assert!(inc.gc.gc_slices > 0, "应记录增量分片数：{:?}", inc.gc);
    assert!(inc.gc.max_pause_us > 0, "应记录最大暂停时长：{:?}", inc.gc);
    assert!(
        inc.gc.max_pause_us < 100_000,
        "单步暂停应受预算约束：{:?}",
        inc.gc
    );
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn float_math_cast_and_builtins() {
    let dir = std::env::temp_dir().join(format!("linx_float_math_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("float_math.linx");
    std::fs::write(
        &path,
        r#"module float_math

fn atan_inv(k: i64, n: i64) -> f64 {
    let inv = 1.0 / k as f64
    let sq = inv * inv
    var term = inv
    var sum = inv
    var i = 1
    var den = 3.0
    var sign = -1.0
    while i < n {
        term = term * sq
        sum += sign * term / den
        den += 2.0
        sign = -sign
        i += 1
    }
    return sum
}

fn main() {
    let a = 3.7 as i64
    let b = (-3.7) as i64
    let c = 7 as f64 / 2.0
    let d = (-1) as u8
    let e = 300 as i8
    let f = 255.9 as u8
    let g = 16.0.sqrt()
    let h = 2.0.pow(10)
    let r = 2.5.round()
    let fl = 2.9.floor()
    let ce = 2.1.ceil()
    let ab = abs(-3.5)
    let mn = min(2.5, 1.0)
    let mx = max(2.0, 3.5)
    let nan = 0.0 / 0.0
    let isn = nan.is_nan()
    let fin = 1.0.is_finite()
    let pi = 16.0 * atan_inv(5, 200) - 4.0 * atan_inv(239, 200)
    let chk = (pi * 1000000000.0) as i64
    println("{a} {b} {c} {d} {e} {f}")
    println("{g} {h} {r} {fl} {ce} {ab} {mn} {mx}")
    println("{isn} {fin} {chk}")
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "mark-sweep").expect("浮点方法/转换运行应成功");
    assert_eq!(
        out.stdout,
        "3 -3 3.5 255 44 255\n4 1024 3 2 3 3.5 1 3.5\ntrue true 3141592653\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn float_cast_edge_cases_follow_rust_as() {
    let dir = std::env::temp_dir().join(format!("linx_float_cast_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("float_cast.linx");
    std::fs::write(
        &path,
        r#"module float_cast

fn main() {
    let inf = 1.0 / 0.0
    let nan = 0.0 / 0.0
    let a = inf as i64
    let b = (-1.0 / 0.0) as i64
    let c = nan as i64
    let d = 130 as i8
    let e = 300 as u8
    let f = 1.0e20 as i64
    println("{a} {b} {c} {d} {e} {f}")
}
"#,
    )
    .unwrap();
    let out = Interp::run_file_with(&path, "mark-sweep").expect("极端浮点转换应成功");
    assert_eq!(out.stdout, "9223372036854775807 -9223372036854775808 0 -126 44 9223372036854775807\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn map_and_set_collections_work() {
    assert_eq!(
        run("map_set.linx"),
        "map len=2 alice=95 carol=-1 bob=true after_remove=1\nkeys=alice vals=95\nset len=3 has1=true after_remove=2 first=1 second=2\ngroup odd len=2 first=1\n"
    );
}

#[test]
fn map_and_set_survive_all_gc_policies() {
    let dir = std::env::temp_dir().join(format!("linx_map_gc_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map_gc.linx");
    std::fs::write(
        &path,
        r#"module map_gc

fn main() {
    var m: Map<i64, Vec<i64>> = Map::new()
    var i = 0
    while i < 800 {
        var v: Vec<i64> = Vec::new()
        v.push(i)
        v.push(i * 2)
        m.insert(i, v)
        i += 1
    }
    var s: Set<i64> = Set::new()
    var j = 0
    while j < 800 {
        s.insert(j % 200)
        j += 1
    }
    let first = m.get(0).unwrap_or(Vec::new())
    println("{m.len()} {s.len()} {first[0]} {first[1]}")
}
"#,
    )
    .unwrap();
    for gc in ["mark-sweep", "generational", "incremental"] {
        let out = Interp::run_file_with(&path, gc)
            .unwrap_or_else(|e| panic!("Map/Set 压力在 gc={gc} 下失败: {e}"));
        assert_eq!(out.stdout, "800 200 0 0\n", "gc={gc}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vm_hot_loop_with_slice_allocations_survives_all_gc_policies() {
    let dir = std::env::temp_dir().join(format!("linx_vm_gc_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vm_gc.linx");
    std::fs::write(
        &path,
        r#"module vm_gc

fn churn(n: i64) -> i64 {
    var v: Vec<i64> = Vec::new()
    var i = 0
    while i < 10 {
        v.push(i)
        i += 1
    }
    var total = 0
    var k = 0
    while k < n {
        let part = v[2..5]
        total += part.len()
        k += 1
    }
    return total + v.len()
}

fn main() {
    let r = churn(6000)
    println("{r}")
}
"#,
    )
    .unwrap();
    for gc in ["mark-sweep", "generational", "incremental"] {
        let out = Interp::run_file_with(&path, gc)
            .unwrap_or_else(|e| panic!("VM 切片分配压力在 gc={gc} 下失败: {e}"));
        assert_eq!(out.stdout, "18010\n", "gc={gc}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
