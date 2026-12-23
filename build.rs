//! On Windows the app's icon goes in the program itself, where Explorer and the taskbar look for it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=packaging/windows/icon.ico");
        println!("cargo:rerun-if-changed=packaging/windows/oskl.rc");
        embed_resource::compile("packaging/windows/oskl.rc", embed_resource::NONE).manifest_optional().expect("the icon");
    }
}
