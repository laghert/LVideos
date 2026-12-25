use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("out dir"));
    let data = manifest.join("data");

    println!("cargo:rerun-if-changed=data/icons");
    println!("cargo:rerun-if-changed=data/lvideos.gresource.xml");

    let status = Command::new("glib-compile-resources")
        .arg("--sourcedir")
        .arg(&data)
        .arg("--target")
        .arg(out.join("lvideos.gresource"))
        .arg(data.join("lvideos.gresource.xml"))
        .status()
        .expect("glib-compile-resources is required to build LVideos");
    assert!(status.success(), "glib-compile-resources failed");
}
