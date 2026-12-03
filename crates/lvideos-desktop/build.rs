use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Link gtk4 (pulls in libepoxy, used for the mpv GL proc-address hook).
    let gtk = pkg_config::Config::new()
        .atleast_version("4.10")
        .probe("gtk4")
        .expect("gtk4 >= 4.10 required");
    let _ = gtk;

    // libadwaita for linking (widgets are used via the libadwaita crate).
    pkg_config::Config::new()
        .atleast_version("1.5")
        .probe("libadwaita-1")
        .expect("libadwaita >= 1.5 required");

    // libepoxy provides the EGL/GL proc-address hook used by the mpv render API.
    pkg_config::Config::new().probe("epoxy").expect("libepoxy required");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = out_dir.join("lvideos.gresource");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let xml = manifest.join("data/lvideos.gresource.xml");

    let status = Command::new("glib-compile-resources")
        .arg("--sourcedir")
        .arg(manifest.join("data"))
        .arg(&xml)
        .arg("--internal")
        .arg("--target")
        .arg(&target)
        .status()
        .expect("glib-compile-resources must be installed (pacman -S glib2)");
    assert!(status.success(), "glib-compile-resources failed");

    println!("cargo:rerun-if-changed=data/lvideos.gresource.xml");
    println!("cargo:rerun-if-changed=data/icons");
}
