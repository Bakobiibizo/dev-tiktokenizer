fn main() {
    let metadata = cargo_metadata::MetadataCommand::new()
        .exec()
        .expect("cargo metadata");
    let version = metadata
        .packages
        .iter()
        .find(|p| p.name == "tiktoken-rs")
        .map(|p| p.version.to_string())
        .expect("tiktoken-rs dependency");
    println!("cargo:rustc-env=TIKTOKEN_RS_VERSION={version}");
}
