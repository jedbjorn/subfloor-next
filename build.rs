fn main() {
    // sqlx::migrate! tracks known files, but a new migration must also trigger a rebuild.
    println!("cargo:rerun-if-changed=migrations");
}
