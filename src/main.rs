//! Punto de entrada del binario: toda la lógica vive en la librería.

fn main() {
    let code = synget::cli::main();
    std::process::exit(code);
}
