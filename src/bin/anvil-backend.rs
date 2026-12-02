//! Measure two loopback llama.cpp endpoints and report which is faster.
//! Dependency-free, loopback-only. Example:
//!   anvil-backend --cpu http://127.0.0.1:8270/v1/chat/completions --gpu http://127.0.0.1:8290/v1/chat/completions
use anvil::shell::http_probe::HttpProbe;
use std::time::Instant;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    if n == 0 { return 0.0; }
    if n % 2 == 1 { xs[n / 2] } else { (xs[n / 2 - 1] + xs[n / 2]) / 2.0 }
}

fn measure(probe: &HttpProbe, prompt: &str, tok: &mut Vec<f64>, wall: &mut Vec<f64>) -> Result<(), String> {
    let started = Instant::now();
    let answer = probe.probe(prompt)?;
    wall.push(started.elapsed().as_secs_f64() * 1000.0);
    if answer.tok_s > 0.0 { tok.push(answer.tok_s); }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: anvil-backend --cpu <url> --gpu <url> [--model <id>] [--rounds N] [--max-tokens N] [--timeout-ms N]";
    let cpu_url = match flag(&args, "--cpu") { Some(v) => v, None => { eprintln!("{usage}"); std::process::exit(2); } };
    let gpu_url = match flag(&args, "--gpu") { Some(v) => v, None => { eprintln!("{usage}"); std::process::exit(2); } };
    let model = flag(&args, "--model").unwrap_or_else(|| "local".into());
    let rounds = flag(&args, "--rounds").and_then(|v| v.parse::<usize>().ok()).unwrap_or(3).max(1);
    let max_tokens = flag(&args, "--max-tokens").and_then(|v| v.parse::<u32>().ok()).unwrap_or(32);
    let timeout_ms = flag(&args, "--timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(120_000);
    let cpu = match HttpProbe::new(&cpu_url, &model, max_tokens, timeout_ms, 8 << 20) {
        Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(2); }
    };
    let gpu = match HttpProbe::new(&gpu_url, &model, max_tokens, timeout_ms, 8 << 20) {
        Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(2); }
    };
    let prompt = "Reply with the single word: ready.";
    let (mut cpu_tok, mut cpu_wall, mut gpu_tok, mut gpu_wall) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..rounds {
        // ABBA within each round so host drift cancels.
        if let Err(e) = measure(&cpu, prompt, &mut cpu_tok, &mut cpu_wall) { eprintln!("cpu: {e}"); std::process::exit(1); }
        if let Err(e) = measure(&gpu, prompt, &mut gpu_tok, &mut gpu_wall) { eprintln!("gpu: {e}"); std::process::exit(1); }
        if let Err(e) = measure(&gpu, prompt, &mut gpu_tok, &mut gpu_wall) { eprintln!("gpu: {e}"); std::process::exit(1); }
        if let Err(e) = measure(&cpu, prompt, &mut cpu_tok, &mut cpu_wall) { eprintln!("cpu: {e}"); std::process::exit(1); }
    }
    let cpu_speed = median(cpu_tok);
    let gpu_speed = median(gpu_tok);
    let speedup = if cpu_speed > 0.0 { gpu_speed / cpu_speed } else { 0.0 };
    let winner = if speedup >= 1.05 { "vulkan" } else if speedup <= 0.95 { "cpu" } else { "tie" };
    println!(
        "{{\"cpu_tok_s\":{:.3},\"gpu_tok_s\":{:.3},\"speedup\":{:.3},\"cpu_wall_ms\":{:.3},\"gpu_wall_ms\":{:.3},\"winner\":\"{}\"}}",
        cpu_speed, gpu_speed, speedup, median(cpu_wall), median(gpu_wall), winner
    );
}
