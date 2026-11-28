fn main() {
    // `sqlx::migrate!` embeds `migrations/`; rebuild when a file is added or
    // removed there, not only when an embedded one changes.
    println!("cargo:rerun-if-changed=../../migrations");
}
