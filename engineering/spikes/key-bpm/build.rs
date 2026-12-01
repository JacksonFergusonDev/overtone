fn main() {
    let qm = std::env::var("QM_DSP_DIR").expect("set QM_DSP_DIR to a built qm-dsp checkout");
    let brew = "/opt/homebrew";
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(3)
        .file("shim/shim.cpp")
        .include(format!("{brew}/include"))
        .include(&qm)
        .compile("spikeshim");
    println!("cargo:rerun-if-changed=shim/shim.cpp");
    println!("cargo:rustc-link-search=native={qm}");
    println!("cargo:rustc-link-lib=static=qm-dsp");
    println!("cargo:rustc-link-search=native={brew}/lib");
    println!("cargo:rustc-link-lib=dylib=keyfinder");
    println!("cargo:rustc-link-lib=dylib=fftw3");
    println!("cargo:rustc-link-lib=dylib=aubio");
    println!("cargo:rustc-link-lib=dylib=c++");
}
