use std::{env, path::PathBuf, process::Command};

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/main.slint", config).expect("compile native UI");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rerun-if-changed=assets/icons/SkillDeck-Cat.ico");
        println!("cargo:rerun-if-changed=scripts/skilldeck.rc");
        println!("cargo:rerun-if-env-changed=RC");
        let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("skilldeck.res");
        let status = Command::new(env::var_os("RC").unwrap_or_else(|| "rc.exe".into()))
            .args(["/nologo", "/fo"])
            .arg(&res)
            .arg("scripts/skilldeck.rc")
            .status()
            .expect("Windows SDK rc.exe required. Run in Developer PowerShell or set RC.");
        assert!(status.success(), "failed to compile SkillDeck icon");
        println!("cargo:rustc-link-arg-bin=skilldeck={}", res.display());
    }
}
