//! Writes the starting corpus of every fuzz target.
//!
//! ```text
//! cargo run --manifest-path fuzz/Cargo.toml --example seed -- fuzz/corpus
//! ```
//!
//! makes `fuzz/corpus/<target>/<seed>` for `cargo fuzz run <target>`.

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .expect("usage: seed <corpus folder>");
    let root = std::path::PathBuf::from(root);
    let mut count = 0;
    for seed in manguebyte_fuzz::seeds::all() {
        let folder = root.join(seed.target);
        std::fs::create_dir_all(&folder).expect("a corpus folder");
        std::fs::write(folder.join(&seed.name), &seed.bytes).expect("a seed");
        count += 1;
    }
    println!("{count} seeds in {}", root.display());
}
