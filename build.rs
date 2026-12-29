fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        println!("cargo:rerun-if-changed=icons/app.rc");
        embed_resource::compile("icons/app.rc", embed_resource::NONE)
            .manifest_required()
            .expect("编译应用图标失败");
    }
}
