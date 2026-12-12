fn main() {
    // Native media layer: AVFoundation / Core Image / AppKit.
    println!("cargo:rerun-if-changed=native/editainative.m");
    println!("cargo:rerun-if-changed=native/editainative.h");
    cc::Build::new()
        .file("native/editainative.m")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .flag("-mmacosx-version-min=13.0")
        .flag_if_supported("-Wno-deprecated-declarations")
        .flag_if_supported("-Wno-unused-parameter")
        .compile("editainative");
    for f in ["AVFoundation", "CoreImage", "CoreGraphics", "ImageIO", "CoreVideo", "CoreMedia", "Foundation", "AppKit", "QuartzCore"] {
        println!("cargo:rustc-link-lib=framework={f}");
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
