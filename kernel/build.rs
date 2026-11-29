// The kernel always links the translator: the top-level Makefile builds libxlat.a for the
// target and names its directory here.
fn main() {
    println!("cargo:rerun-if-env-changed=XLAT_LIB_DIR");
    let dir = std::env::var("XLAT_LIB_DIR").expect("set XLAT_LIB_DIR via the top-level Makefile");
    println!("cargo:rerun-if-changed={dir}/libxlat.a");
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=xlat");
}
