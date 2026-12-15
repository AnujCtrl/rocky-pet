//! A release that passes every check before it is installed and then dies at once: run.sh
//! publishes it as RockyPet.exe. `ROCKYPET_VERSION` is the version it claims to be.

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("RockyPet {}", env!("ROCKYPET_VERSION"));
        return;
    }
    std::process::exit(3);
}
