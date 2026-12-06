use std::process::Command;

fn main() {
    let sdk = Command::new("xcrun")
        .arg("--show-sdk-path")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .expect("xcrun --show-sdk-path failed; install the Xcode command line tools");
    println!("cargo:rustc-link-search=framework={sdk}/System/Library/PrivateFrameworks");
    println!("cargo:rerun-if-changed=build.rs");
}
