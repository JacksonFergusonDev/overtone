fn main() {
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(3)
        .file("shim/shim.cpp")
        .include("/opt/homebrew/include")
        .compile("kfshim");
    println!("cargo:rerun-if-changed=shim/shim.cpp");
    println!("cargo:rustc-link-search=native=/opt/homebrew/lib");
    println!("cargo:rustc-link-lib=dylib=keyfinder");
    println!("cargo:rustc-link-lib=dylib=c++");
}
