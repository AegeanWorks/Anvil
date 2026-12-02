//! Shotgun screening helper: generate 16-row band specs and rank small probe
//! reports. A screen is a filter, never adoption evidence; only the selected
//! candidate goes on to the serial full gate (docs/SCREENING.md, ADR-169).
use anvil::gguf;
use anvil::json::Json;
use std::fs;
use std::path::PathBuf;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn number(args: &[String], name: &str, default: usize) -> usize {
    flag(args, name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn plan(args: &[String]) -> Result<(), String> {
    let tensor = flag(args, "--tensor").ok_or("Why: plan needs --tensor. Fix: name one tensor.")?;
    let _ = &tensor;
    let layer = number(args, "--layer", 0);
    let matrix = flag(args, "--matrix").unwrap_or_else(|| "down_proj".into());
    let axis = flag(args, "--axis").unwrap_or_else(|| "row".into());
    let start = number(args, "--start", 0);
    let end = number(args, "--end", 176);
    let step = number(args, "--step", 16).max(1);
    // Width is capped at 16 by the edit-spec index limit; step may be smaller
    // so windows overlap and a band boundary cannot hide a productive group.
    let width = number(args, "--width", step).clamp(1, 16);
    let out = PathBuf::from(flag(args, "--out").ok_or("Why: plan needs --out. Fix: give a directory.")?);
    fs::create_dir_all(&out).map_err(|e| format!("Why: could not create {}: {e}.", out.display()))?;
    let mut made = 0usize;
    let mut row = start;
    while row < end {
        let last = (row + width - 1).min(end - 1);
        let indices: Vec<Json> = (row..=last).map(|i| Json::Int(i as i128)).collect();
        let edit = Json::Obj(vec![
            ("layer".into(), Json::Int(layer as i128)),
            ("matrix".into(), Json::Str(matrix.clone())),
            ("axis".into(), Json::Str(axis.clone())),
            ("indices".into(), Json::Arr(indices)),
            ("value".into(), Json::Str("zero".into())),
        ]);
        let spec = Json::Obj(vec![("edits".into(), Json::Arr(vec![edit]))]);
        let name = format!("{axis}-{row:03}-{last:03}.json");
        fs::write(out.join(&name), format!("{}\n", spec.to_text()))
            .map_err(|e| format!("Why: could not write {name}: {e}."))?;
        made += 1;
        row += step;
    }
    println!("{{\"specs\":{made},\"dir\":\"{}\"}}", out.display().to_string().replace('\\', "/"));
    Ok(())
}

/// Write the two same-width bands adjacent to a just-adopted edge band.
fn adjacent(args: &[String]) -> Result<(), String> {
    let rows = flag(args, "--rows").ok_or("Why: adjacent needs --rows START-END. Fix: name the adopted band.")?;
    let (start, end) = rows.split_once('-')
        .ok_or("Why: --rows must be START-END. Fix: e.g. 80-95.")?;
    let start: usize = start.parse().map_err(|_| "Why: --rows start is not a number.")?;
    let end: usize = end.parse().map_err(|_| "Why: --rows end is not a number.")?;
    if end < start { return Err("Why: --rows end is before start.".into()); }
    let layer = number(args, "--layer", 0);
    let matrix = flag(args, "--matrix").unwrap_or_else(|| "down_proj".into());
    let width = number(args, "--width", end - start + 1).clamp(1, 16);
    let out = PathBuf::from(flag(args, "--out").ok_or("Why: adjacent needs --out. Fix: give a directory.")?);
    fs::create_dir_all(&out).map_err(|e| format!("Why: could not create {}: {e}.", out.display()))?;
    let mut made = 0usize;
    let mut write = |first: usize, last: usize| -> Result<(), String> {
        let indices: Vec<Json> = (first..=last).map(|i| Json::Int(i as i128)).collect();
        let edit = Json::Obj(vec![
            ("layer".into(), Json::Int(layer as i128)),
            ("matrix".into(), Json::Str(matrix.clone())),
            ("axis".into(), Json::Str("row".into())),
            ("indices".into(), Json::Arr(indices)),
            ("value".into(), Json::Str("zero".into())),
        ]);
        let spec = Json::Obj(vec![("edits".into(), Json::Arr(vec![edit]))]);
        let name = format!("rows-{first:03}-{last:03}.json");
        fs::write(out.join(&name), format!("{}\n", spec.to_text()))
            .map_err(|e| format!("Why: could not write {name}: {e}."))?;
        made += 1;
        Ok(())
    };
    if start >= width { write(start - width, start - 1)?; }
    write(end + 1, end + width)?;
    println!("{{\"specs\":{made},\"dir\":\"{}\"}}", out.display().to_string().replace('\\', "/"));
    Ok(())
}

/// Sweep every band from 0 to the tensor dimension on one axis.
fn sweep(args: &[String]) -> Result<(), String> {
    let path = flag(args, "--gguf").ok_or("Why: sweep needs --gguf. Fix: name the edge model.")?;
    let tensor = flag(args, "--tensor").ok_or("Why: sweep needs --tensor. Fix: name one tensor.")?;
    let axis = flag(args, "--axis").unwrap_or_else(|| "row".into());
    let bytes = fs::read(&path).map_err(|e| format!("Why: cannot read {path}: {e}."))?;
    let parsed = gguf::parse(&bytes)?;
    let info = parsed.tensors.iter().find(|t| t.name == tensor)
        .ok_or_else(|| format!("Why: tensor {tensor} is not in the model."))?;
    if info.dims.len() != 2 { return Err("Why: sweep only supports 2-D tensors.".into()); }
    let len = match axis.as_str() {
        "row" => info.dims[0],
        "col" => info.dims[1],
        other => return Err(format!("Why: unknown axis {other}. Fix: row or col.")),
    };
    let step = number(args, "--step", 16).max(1);
    let width = number(args, "--width", step).clamp(1, 16);
    let start = number(args, "--start", 0);
    let end = number(args, "--end", len.saturating_sub(1)).min(len.saturating_sub(1));
    if end < start { return Err("Why: sweep end is before start.".into()); }
    let layer = number(args, "--layer", 0);
    let matrix = flag(args, "--matrix").unwrap_or_else(|| "down_proj".into());
    let out = PathBuf::from(flag(args, "--out").ok_or("Why: sweep needs --out. Fix: give a directory.")?);
    fs::create_dir_all(&out).map_err(|e| format!("Why: could not create {}: {e}.", out.display()))?;
    let mut made = 0usize;
    let mut at = start;
    while at <= end {
        let last = (at + width - 1).min(end);
        let indices: Vec<Json> = (at..=last).map(|i| Json::Int(i as i128)).collect();
        let edit = Json::Obj(vec![
            ("layer".into(), Json::Int(layer as i128)),
            ("matrix".into(), Json::Str(matrix.clone())),
            ("axis".into(), Json::Str(axis.clone())),
            ("indices".into(), Json::Arr(indices)),
            ("value".into(), Json::Str("zero".into())),
        ]);
        let spec = Json::Obj(vec![("edits".into(), Json::Arr(vec![edit]))]);
        let name = format!("{axis}-{at:03}-{last:03}.json");
        fs::write(out.join(&name), format!("{}\n", spec.to_text()))
            .map_err(|e| format!("Why: could not write {name}: {e}."))?;
        made += 1;
        at += step;
    }
    println!("{{\"specs\":{made},\"axis\":\"{axis}\",\"extent\":{len},\"dir\":\"{}\"}}", out.display().to_string().replace('\\', "/"));
    Ok(())
}

/// Write dose variants for one band: zero, or a scale factor.
fn dose(args: &[String]) -> Result<(), String> {
    let rows = flag(args, "--rows").ok_or("Why: dose needs --rows A-B.")?;
    let (a, b) = rows.split_once('-').ok_or("Why: --rows must be A-B.")?;
    let start: usize = a.parse().map_err(|_| "Why: bad row start.")?;
    let end: usize = b.parse().map_err(|_| "Why: bad row end.")?;
    let values = flag(args, "--values").unwrap_or_else(|| "0,0.25,0.5,0.75,1".into());
    let layer = number(args, "--layer", 0);
    let matrix = flag(args, "--matrix").unwrap_or_else(|| "down_proj".into());
    let axis = flag(args, "--axis").unwrap_or_else(|| "row".into());
    let out = PathBuf::from(flag(args, "--out").ok_or("Why: dose needs --out.")?);
    fs::create_dir_all(&out).map_err(|e| format!("Why: cannot create {}: {e}.", out.display()))?;
    // --block N splits the band into N-row blocks, one spec per block, so the
    // same command walks a resolution ladder: 16 (whole band), 8, 4, 1 (per node).
    let block = number(args, "--block", end - start + 1).max(1);
    let mut made = 0usize;
    for raw in values.split(',') {
        let raw = raw.trim();
        if raw.is_empty() { continue; }
        let scale: Option<f64> = if raw == "0" { None } else {
            Some(raw.parse().map_err(|_| format!("Why: bad dose {raw}."))?)
        };
        let mut at = start;
        while at <= end {
            let last = (at + block - 1).min(end);
            let value = match scale {
                None => Json::Str("zero".into()),
                Some(s) => Json::Obj(vec![("scale".into(), Json::Num(s))]),
            };
            let indices: Vec<Json> = (at..=last).map(|i| Json::Int(i as i128)).collect();
            let edit = Json::Obj(vec![
                ("layer".into(), Json::Int(layer as i128)),
                ("matrix".into(), Json::Str(matrix.clone())),
                ("axis".into(), Json::Str(axis.clone())),
                ("indices".into(), Json::Arr(indices)),
                ("value".into(), value),
            ]);
            let spec = Json::Obj(vec![("edits".into(), Json::Arr(vec![edit]))]);
            let name = format!("dose-{at:03}-{last:03}-{}.json", raw.replace('.', "p"));
            fs::write(out.join(&name), format!("{}\n", spec.to_text()))
                .map_err(|e| format!("Why: cannot write {name}: {e}."))?;
            made += 1;
            at += block;
        }
    }
    println!("{{\"specs\":{made},\"dir\":\"{}\"}}", out.display().to_string().replace('\\', "/"));
    Ok(())
}

/// Emit specs in real neuron space. GGUF stores dims[0] as the contiguous axis
/// and anvil's row edit moves dims[1] values at a time, so "row 80" is not a
/// neuron: for blk.0.ffn_down.weight (dims 1536x576) eight row edits are three
/// neurons. Targeting in neurons needs this conversion, not a hand-picked row.
fn neurons(args: &[String]) -> Result<(), String> {
    let path = flag(args, "--gguf").ok_or("Why: neurons needs --gguf. Fix: name the model.")?;
    let tensor = flag(args, "--tensor").ok_or("Why: neurons needs --tensor. Fix: name one tensor.")?;
    let bytes = fs::read(&path).map_err(|e| format!("Why: cannot read {path}: {e}."))?;
    let parsed = gguf::parse(&bytes)?;
    let info = parsed.tensors.iter().find(|t| t.name == tensor)
        .ok_or_else(|| format!("Why: tensor {tensor} is not in the model."))?;
    if info.dims.len() != 2 { return Err("Why: neurons only supports 2-D tensors.".into()); }
    let contiguous = info.dims[0];
    let count_axis = info.dims[1];
    let gcd = {
        let (mut a, mut b) = (contiguous, count_axis);
        while b != 0 { let t = a % b; a = b; b = t; }
        a.max(1)
    };
    let unit = count_axis / gcd;
    let count = number(args, "--count", unit).max(1);
    let from = number(args, "--from", 0);
    let to = number(args, "--to", count_axis.saturating_sub(1)).min(count_axis.saturating_sub(1));
    // A start beyond the axis used to emit zero specs with a success exit code,
    // which silently turned a wave into a no-op. Refuse instead.
    if from >= count_axis {
        return Err(format!(
            "Why: --from {from} is outside the {count_axis} neuron axis of {tensor}. Fix: this tensor's neurons are 0..{}. (ffn_up/gate have 1536 units; ffn_down has 576 neurons.)",
            count_axis - 1
        ));
    }
    if from > to { return Err(format!("Why: --from {from} is after --to {to}. Fix: give an ascending range.")); }
    let span = count.checked_mul(contiguous).ok_or("Why: group overflow.")?;
    if span % count_axis != 0 {
        return Err(format!(
            "Why: {count} neurons is not a whole number of row edits ({contiguous} values per neuron, {count_axis} per row edit). Fix: use a multiple of {unit}."
        ));
    }
    let rows_per_group = span / count_axis;
    let value = match flag(args, "--value").as_deref() {
        None | Some("zero") => Json::Str("zero".into()),
        Some(raw) => {
            let scale: f64 = raw.parse().map_err(|_| format!("Why: bad value {raw}. Fix: zero or a scale number."))?;
            Json::Obj(vec![("scale".into(), Json::Num(scale))])
        }
    };
    let layer = number(args, "--layer", 0);
    let matrix = flag(args, "--matrix").unwrap_or_else(|| "down_proj".into());
    let out = PathBuf::from(flag(args, "--out").ok_or("Why: neurons needs --out. Fix: give a directory.")?);
    fs::create_dir_all(&out).map_err(|e| format!("Why: could not create {}: {e}.", out.display()))?;
    let mut made = 0usize;
    let mut n = from;
    while n <= to {
        let last = (n + count - 1).min(to);
        let start_value = n * contiguous;
        let end_value = (last + 1) * contiguous;
        if start_value % count_axis != 0 || end_value % count_axis != 0 {
            return Err(format!(
                "Why: neurons {n}-{last} do not fall on row-edit boundaries. Fix: start at a multiple of {unit} and use a multiple-of-{unit} count."
            ));
        }
        let row_start = start_value / count_axis;
        let row_last = end_value / count_axis - 1;
        let indices: Vec<Json> = (row_start..=row_last).map(|i| Json::Int(i as i128)).collect();
        let edit = Json::Obj(vec![
            ("layer".into(), Json::Int(layer as i128)),
            ("matrix".into(), Json::Str(matrix.clone())),
            ("axis".into(), Json::Str("row".into())),
            ("indices".into(), Json::Arr(indices)),
            ("value".into(), value.clone()),
        ]);
        let spec = Json::Obj(vec![("edits".into(), Json::Arr(vec![edit]))]);
        let name = format!("neurons-{n:03}-{last:03}.json");
        fs::write(out.join(&name), format!("{}\n", spec.to_text()))
            .map_err(|e| format!("Why: could not write {name}: {e}."))?;
        made += 1;
        n += count;
    }
    println!(
        "{{\"specs\":{made},\"tensor\":\"{tensor}\",\"contiguous\":{contiguous},\"count_axis\":{count_axis},\"rows_per_group\":{rows_per_group},\"unit\":{unit},\"dir\":\"{}\"}}",
        out.display().to_string().replace('\\', "/")
    );
    Ok(())
}

fn rank(args: &[String]) -> Result<(), String> {
    let root = PathBuf::from(flag(args, "--root").ok_or("Why: rank needs --root. Fix: give the report directory.")?);
    let mut rows: Vec<(String, usize, usize, f64)> = Vec::new();
    let entries = fs::read_dir(&root).map_err(|e| format!("Why: cannot read {}: {e}.", root.display()))?;
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) { continue; }
        let name = entry.file_name().to_string_lossy().to_string();
        let (mut passed, mut total, mut speeds) = (0usize, 0usize, Vec::new());
        if let Ok(files) = fs::read_dir(entry.path()) {
            for file in files.flatten() {
                if file.path().extension().and_then(|e| e.to_str()) != Some("json") { continue; }
                let Ok(text) = fs::read_to_string(file.path()) else { continue; };
                let Ok(root) = Json::parse(&text) else { continue; };
                passed += root.get("checks_passed").and_then(Json::as_u64).unwrap_or(0) as usize;
                total += root.get("checks_total").and_then(Json::as_u64).unwrap_or(0) as usize;
                if let Some(speed) = root.get("median_tok_s").and_then(Json::as_f64) {
                    if speed > 0.0 { speeds.push(speed); }
                }
            }
        }
        if total == 0 { continue; }
        speeds.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = if speeds.is_empty() { 0.0 } else { speeds[speeds.len() / 2] };
        rows.push((name, passed, total, median));
    }
    rows.sort_by(|a, b| {
        let ra = a.1 as f64 / a.2 as f64;
        let rb = b.1 as f64 / b.2 as f64;
        rb.partial_cmp(&ra).unwrap_or(std::cmp::Ordering::Equal)
    });
    if args.iter().any(|arg| arg == "--json") {
        let items: Vec<Json> = rows.iter().map(|(name, passed, total, speed)| Json::Obj(vec![
            ("candidate".into(), Json::Str(name.clone())),
            ("passed".into(), Json::Int(*passed as i128)),
            ("total".into(), Json::Int(*total as i128)),
            ("rate".into(), Json::Num(100.0 * *passed as f64 / *total as f64)),
            ("median_tok_s".into(), Json::Num(*speed)),
        ])).collect();
        println!("{}", Json::Arr(items).to_text());
        return Ok(());
    }
    println!("| candidate | passed | total | rate | median tok/s |");
    println!("|---|---:|---:|---:|---:|");
    for (name, passed, total, speed) in rows {
        println!("| {name} | {passed} | {total} | {:.1}% | {speed:.1} |", 100.0 * passed as f64 / total as f64);
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: shotgun plan [...] | shotgun sweep --gguf <model> --tensor <name> --axis row|col [--step 16 --width 16 --out DIR] | shotgun adjacent --rows A-B [...] | shotgun neurons --gguf <model> --tensor <name> [--count N --from A --to B --value zero|0.5 --out DIR] | shotgun dose --rows A-B [--block N] --values 0,0.25,0.5,0.75,1 [...] | shotgun rank --root DIR";
    let result = match args.get(1).map(String::as_str) {
        Some("plan") => plan(&args),
        Some("rank") => rank(&args),
        Some("adjacent") => adjacent(&args),
        Some("sweep") => sweep(&args),
        Some("dose") => dose(&args),
        Some("neurons") => neurons(&args),
        _ => { eprintln!("{usage}"); std::process::exit(2); }
    };
    if let Err(error) = result { eprintln!("{error}"); std::process::exit(2); }
}
