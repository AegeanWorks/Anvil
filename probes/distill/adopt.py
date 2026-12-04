# anvil distill stage: adopt - only Adopt-grade gate evidence may enter the
# chain (G-010 enforced by edge_chain set itself; this stage verifies the
# no-regression rule across protected families first).
import argparse
import json
import os
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pipeline import ROOT, load_config, append_state  # noqa: E402

SACRIFICEABLE = {"context"}  # user decision wave46: context-general may decline
REGRESS_PP = -3.0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    ap.add_argument('--batch', type=int, default=1)
    args = ap.parse_args()
    cfg = load_config(args.config)
    gate_path = os.path.join(ROOT, rf"runs\distill\gate-b{args.batch}.json")
    with open(gate_path, encoding='utf-8') as fh:
        res = json.load(fh)
    verdict = res.get('verdict')
    deltas = {c['category']: c['delta_pp'] for c in res.get('categories', [])}
    complete = res.get('complete', False)
    pooled_p = res.get('pooled_p')

    protected = {k: v for k, v in deltas.items() if k not in SACRIFICEABLE}
    regress = [k for k, v in protected.items() if v <= REGRESS_PP]
    gains = {k: v for k, v in deltas.items() if v and v > 0}

    if verdict != 'Adopt':
        raise SystemExit(f"Why: gate verdict is {verdict}, not Adopt. Fix: no adoption; "
                         "the incumbent stays. Run more batches or close with an ADR.")
    if not complete:
        raise SystemExit("Why: gate incomplete (some categories under the 30-item floor). "
                         "Fix: confirm on a full exam before adoption.")
    if regress:
        raise SystemExit(f"Why: protected-family regression {regress}. Fix: no adoption; "
                         "tune the merge scale or reject the batch.")
    if not gains:
        raise SystemExit("Why: no positive category delta to adopt on. "
                         "Fix: no adoption; the incumbent stays.")
    best = max(gains, key=gains.get)
    if gains[best] < 8.0:
        raise SystemExit(f"Why: best gain {best} {gains[best]:.1f}pp is under the +8pp bar. "
                         "Fix: no adoption.")

    gguf = cfg['paths']['out_gguf'] + f"-b{args.batch}.gguf"
    r = subprocess.run([os.path.join(ROOT, r"target\release\edge_chain.exe"), "set",
                        "--model", gguf, "--experiment", cfg['chain']['experiment'],
                        "--evidence", os.path.relpath(gate_path, ROOT)],
                       cwd=ROOT, capture_output=True, text=True, timeout=600)
    if r.returncode != 0:
        raise SystemExit("Why: edge_chain refused the new root (G-010). Fix: " + (r.stderr or r.stdout)[-250:])
    append_state(cfg['paths']['state_dir'], 'adoptions.jsonl',
                 {"batch": args.batch, "model": gguf, "experiment": cfg['chain']['experiment'],
                  "verdict": verdict, "pooled_p": pooled_p, "deltas": deltas, "best": best})
    print(json.dumps({"adopted": gguf, "best": best, "deltas": deltas, "pooled_p": pooled_p}))


if __name__ == '__main__':
    main()
