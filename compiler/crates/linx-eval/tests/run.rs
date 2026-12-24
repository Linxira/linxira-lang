use std::path::Path;

use linx_eval::Interp;

fn run(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples")
        .join(rel);
    Interp::run_file(&path)
        .unwrap_or_else(|e| panic!("运行 {} 失败: {e}", path.display()))
        .stdout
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
