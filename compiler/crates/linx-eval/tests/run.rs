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
