use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let out_res = out_dir.join("app.res");

    // 交叉编译时优先使用 mingw 的 windres，找不到再退回默认 windres。
    let candidates = ["x86_64-w64-mingw32-windres", "windres"];
    let mut ok = false;
    for bin in candidates {
        let status = Command::new(bin)
            .args(["-I", ".", "res/app.rc", "-O", "coff", "-o"])
            .arg(&out_res)
            .status();
        if let Ok(s) = status {
            if s.success() {
                ok = true;
                break;
            }
        }
    }
    if !ok {
        println!("cargo:warning=windres unavailable, icon/version resource skipped");
        return;
    }
    println!("cargo:rustc-link-arg={}", out_res.display());
}
