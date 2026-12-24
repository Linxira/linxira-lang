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
fn unknown_gc_policy_is_rejected() {
    let err = Interp::with_gc("bogus").err().expect("未知策略应报错");
    assert!(err.contains("mark-sweep") && err.contains("off"), "{err}");
}
