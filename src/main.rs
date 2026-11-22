use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Err(message) = anvil::shell::run(&args) {
        eprintln!("{message}");
        std::process::exit(2);
    }
}
