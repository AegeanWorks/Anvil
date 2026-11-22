use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("help") | Some("--help") | Some("-h") | None => {
            println!("anvil 0.1.0 — fast manual weight editing");
            println!("commands: plan (validate an edit spec), judge (compare arms), help");
        }
        Some(other) => {
            eprintln!("Why: unknown command {other:?}. Fix: run `cargo run -- help`.");
            std::process::exit(2);
        }
    }
}
