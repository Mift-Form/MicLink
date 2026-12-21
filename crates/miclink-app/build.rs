fn main() {
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    let _ = embed_resource::compile("icon.rc", embed_resource::NONE);
}
