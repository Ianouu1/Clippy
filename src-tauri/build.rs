fn main() {
    println!("cargo:rerun-if-changed=icons"); // sinon une nouvelle icône n'entre pas dans l'exe
    tauri_build::build()
}
