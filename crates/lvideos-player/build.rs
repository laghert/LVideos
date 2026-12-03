fn main() {
    // Link against libmpv (client + render API) via pkg-config.
    let lib = pkg_config::Config::new()
        .atleast_version("2.0")
        .probe("mpv")
        .expect("libmpv >= 2.0 required (pacman -S mpv)");
    for inc in lib.include_paths {
        println!("cargo:include={}", inc.display());
    }
}
