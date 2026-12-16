fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("models/extract.json");
    hirara_tools::train_extract_model(&path).expect("write model");
    println!("wrote {}", path.display());
}
