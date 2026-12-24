//! Compiles the vendored C parts: hslua's object system and list module, and LPeg.

fn main() {
    let include = std::env::var("DEP_LUA_INCLUDE").expect("mlua-sys exports its include directory");
    println!("cargo:rerun-if-changed=vendor");
    let mut b = cc::Build::new();
    b.include(include).include("vendor/lpeg").include("vendor/hslua").warnings(false);
    for dir in ["vendor/hslua", "vendor/lpeg"] {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "c"))
            .collect();
        files.sort();
        b.files(files);
    }
    b.compile("panoxide_lua_vendor");
}
