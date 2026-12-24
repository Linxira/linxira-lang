//! 双档基本语言形式：`examples/forms/gc/*.linx`（GC 档）与
//! `examples/forms/nogc/*.lin`（无 GC 档）成对运行，输出必须一致。

use std::path::{Path, PathBuf};

use linx_eval::{Interp, RunOutcome};

fn forms_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../examples/forms")
        .canonicalize()
        .expect("定位 examples/forms")
}

fn run_file(path: &Path, gc: &str) -> RunOutcome {
    Interp::run_file_with(path, gc)
        .unwrap_or_else(|e| panic!("运行 {}（gc={gc}）失败: {e}", path.display()))
}

fn expected(stem: &str) -> &'static str {
    match stem {
        "f01_values" => {
            "sum=12 prod=35 quot=7 rem=0 masked=3 shifted=16 flag=true neg=-7\n\
             ch=L half=1.75 limit=100 name=linxira\n\
             score=42\n\
             tuple=1,2\n\
             shadow=2\n"
        }
        "f02_control" => {
            "total=10 k=3 csum=10 skips=9\n\
             labels=neg,zero,pos\n\
             countdown=0\n"
        }
        "f03_functions" => {
            "square=81 gcd=6 fib=55\n\
             even=true odd=true sum_to=5050\n"
        }
        "f04_structs_enums" => {
            "p=(3,-4) manhattan=7\n\
             p=(4,0) manhattan=4\n\
             dot area=0\n\
             circle 2 area=12\n\
             rect 3x5 area=15\n\
             if-let r=7\n"
        }
        "f05_collections_strings" => {
            "sum=100 ssum=50 zeros=[0, 7, 0]\n\
             v=[1, 3, 5] first=1 popped=9 has3=true\n\
             trim=Linxira,Lang joined=a-b-c upper=ABC lower=abc\n\
             has=true starts=true ends=true rep=ababab parsed=42 bad=-1\n"
        }
        "f06_generics_closures" => {
            "p=(1,one) q=(one,1)\n\
             id_i=7 id_s=hi\n\
             add3=7 apply=16 composed=16\n\
             counter=42\n"
        }
        "f07_option_result" => {
            "ok:7\n\
             err:not positive\n\
             err:nan\n\
             first_even=4\n\
             none=true some=true\n\
             fallback=7\n\
             ok=true err=true\n\
             count=5\n"
        }
        "f08_refs_slices" => {
            "sum=10\n\
             data=[7, 7, 7]\n\
             get=3 oob=-1\n\
             first=1\n"
        }
        "f09_traits" => {
            "rect area=12\n\
             square area=25\n\
             total=37\n"
        }
        "f10_patterns" => {
            "total=4\n\
             origin\n\
             x-axis 3\n\
             y-axis 4\n\
             diagonal 2\n\
             point 1,5\n\
             destructure 8,9\n\
             msg=odd\n"
        }
        "f11_control_ext" => {
            "loop sum=25 n=9\n\
             popped=10 stack_left=0\n\
             v=[9, 1, 3, 7, 8] removed=2 filled=[4, 4]\n\
             trim=[Linxira Lang] found=Some(8) sub=Linxira rep=Linxira Compiler at=Some('L')\n\
             chars=['a', 'b'] lines=2 words=3 nested=linx_ok\n\
             escape=[line1\nline2\t\"q\"]\n"
        }
        other => panic!("缺少 {other} 的期望输出"),
    }
}

#[test]
fn all_paired_forms_run_and_match_across_tiers() {
    let gc_dir = forms_dir().join("gc");
    let mut stems: Vec<String> = std::fs::read_dir(&gc_dir)
        .expect("读取 forms/gc")
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension().and_then(|x| x.to_str()) == Some("linx"))
                .then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    stems.sort();
    assert!(stems.len() >= 11, "双档基本形式示例数量不足：{stems:?}");

    for stem in &stems {
        let gc_path = gc_dir.join(format!("{stem}.linx"));
        let ng_path = forms_dir().join("nogc").join(format!("{stem}.lin"));
        assert!(ng_path.exists(), "缺少无 GC 对应示例：{}", ng_path.display());

        let gc = run_file(&gc_path, "mark-sweep");
        let ng = run_file(&ng_path, "off");

        assert_eq!(gc.stdout, expected(stem), "{stem}.linx 输出不符");
        assert_eq!(ng.stdout, gc.stdout, "{stem}: 双档输出必须一致");
        assert_eq!(ng.gc.policy, "off", "{stem}.lin 应无 GC");
        assert_eq!(ng.gc.collections, 0, "{stem}.lin 不应触发回收");
        assert!(
            gc.gc.collections <= gc.gc.total_allocs,
            "{stem}.linx 的 GC 统计应自洽"
        );
    }
}

#[test]
fn nogc_stress_does_not_collect_while_gc_does() {
    // 同一个会反复分配的循环：GC 档会回收，无 GC 档只增不减。
    let dir = std::env::temp_dir();
    let src = "module nogc_stress\n\nfn main() {\n    var total = 0\n    var i = 0\n    while i < 500 {\n        let a = [i, i + 1, i + 2]\n        total += a[0]\n        i += 1\n    }\n    println(\"total={total}\")\n}\n";
    let lin_path = dir.join(format!("linx_forms_stress_{}.lin", std::process::id()));
    let linx_path = dir.join(format!("linx_forms_stress_{}.linx", std::process::id()));
    std::fs::write(&lin_path, src).unwrap();
    std::fs::write(&linx_path, src).unwrap();

    let ng = run_file(&lin_path, "off");
    let gc = run_file(&linx_path, "mark-sweep");
    assert_eq!(ng.stdout, "total=124750\n");
    assert_eq!(gc.stdout, ng.stdout);
    assert_eq!(ng.gc.collections, 0);
    assert!(gc.gc.collections > 0, "GC 档应触发回收：{:?}", gc.gc);
    assert!(
        ng.gc.live_objects > gc.gc.live_objects,
        "无 GC 档对象只增不减：ng={:?} gc={:?}",
        ng.gc,
        gc.gc
    );

    let _ = std::fs::remove_file(&lin_path);
    let _ = std::fs::remove_file(&linx_path);
}
