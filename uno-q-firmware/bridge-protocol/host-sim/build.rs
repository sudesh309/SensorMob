fn main() {
    let c = "../c";
    println!("cargo:rerun-if-changed={c}/sb_bridge.c");
    println!("cargo:rerun-if-changed={c}/sb_bridge.h");
    println!("cargo:rerun-if-changed=glue.c");
    cc::Build::new()
        .files([format!("{c}/sb_bridge.c"), "glue.c".into()])
        .include(c)
        .std("c99")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Werror")
        .compile("sb_bridge");
}
