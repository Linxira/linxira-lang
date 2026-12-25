use std::path::Path;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_linx")
}

fn fixture(name: &str, body: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("linx_verify_{}_{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.lin"));
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn verify_proves_kernel_arithmetic_without_trust() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples/proved_arith.lin");
    let out = Command::new(bin())
        .args(["verify", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "stdout={stdout}");
    assert!(stdout.contains("proved=7 admitted=0 failed=0 unsupported=0"), "{stdout}");
    assert!(!stdout.contains("trust:"), "{stdout}");

    let json_out = Command::new(bin())
        .args(["verify", "--format=json", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(json_out.status.success());
    let s = String::from_utf8_lossy(&json_out.stdout);
    assert!(s.contains("\"ok\":true"), "{s}");
    assert!(s.contains("\"tier\":\"proved\""), "{s}");
}

#[test]
fn verify_rejects_false_obligation_without_admit() {
    let p = fixture(
        "bad",
        r#"module bad @tier(proved)
pub fn wrong(x: i64) -> i64
    requires x >= 0
    ensures result > x
{
    return x
}
"#,
    );
    let out = Command::new(bin())
        .args(["verify", p.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("E-PROVE-UNPROVED"), "{stdout}");

    let json_out = Command::new(bin())
        .args(["verify", "--format=json", p.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&json_out.stdout);
    assert!(s.contains("\"code\":\"E-PROVE-UNPROVED\""), "{s}");
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn verify_admit_is_explicit_in_trust_ledger() {
    let p = fixture(
        "admit",
        r#"module admit @tier(proved)
pub lemma hard(a: int)
    ensures a > 0
proof {
    admit
}
"#,
    );
    let out = Command::new(bin())
        .args(["verify", p.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("admitted=1"), "{stdout}");
    assert!(stdout.contains("trust: admit: lemma hard"), "{stdout}");
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn verify_instantiates_quantifiers() {
    let p = fixture(
        "quant",
        r#"module quant @tier(proved)
pub spec fn pos_all(x: i64) -> Prop {
    forall |i: int| i >= 0 => x + i >= x
}
pub lemma l(a: int)
    ensures pos_all(a)
{
}
"#,
    );
    let out = Command::new(bin())
        .args(["verify", p.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("proved=1 admitted=0 failed=0 unsupported=0"), "{stdout}");
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn verify_proves_quantifiers_spec_fns_and_sequence_congruence() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples/proved_quant.lin");
    let out = Command::new(bin())
        .args(["verify", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("proved=5 admitted=0 failed=0 unsupported=0"), "{stdout}");
    assert!(!stdout.contains("trust:"), "{stdout}");
}

#[test]
fn verify_proves_loop_induction_without_trust_ledger() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples/proved_loop.lin");
    let out = Command::new(bin())
        .args(["verify", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("proved=8 admitted=0 failed=0 unsupported=0"), "{stdout}");
    assert!(!stdout.contains("trust:"), "{stdout}");
}
