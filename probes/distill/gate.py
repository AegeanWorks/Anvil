# anvil distill stage: gate - score the merged GGUF against the chain-root
# baseline with the standard anvil gate; records the verdict for the adopt stage.
import argparse
import json
import os
import subprocess
import sys
import time
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pipeline import ROOT, load_config, append_state  # noqa: E402

SERVER = (r"E:\CodingWorkspace\ProgramFiles\AIKit\projects\modelduck"
          r"\engines\bin\llama.cpp-vulkan\llama-server.exe")


def health(port, tries=120):
    for _ in range(tries):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=2)
            return True
        except Exception:
            time.sleep(1)
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    ap.add_argument('--batch', type=int, default=1)
    args = ap.parse_args()
    cfg = load_config(args.config)
    state_dir = cfg['paths']['state_dir']
    gguf = cfg['paths']['out_gguf'] + f"-b{args.batch}.gguf"
    if not os.path.exists(gguf):
        raise SystemExit(f"Why: no merged GGUF at {gguf}. Fix: run the merge stage first.")

    with open(os.path.join(ROOT, r"runs\logs\server-distill.log"), "a", encoding="utf-8") as log:
        # hygiene: allow llama-server is long-lived by design; the gate subprocess bounds the run and the finally block kills the server
        p = subprocess.Popen([SERVER, "-m", gguf, "--host", "127.0.0.1",
                              "--port", str(cfg['student']['port'] + 1),
                              "-t", "8", "-np", "1", "-c", "4096", "--no-webui", "-ngl", "99"],
                             stdout=log, stderr=subprocess.STDOUT)
    port_c = cfg['student']['port'] + 1
    if not health(port_c):
        p.kill()
        raise SystemExit("Why: candidate server failed to load. Fix: check runs/logs/server-distill.log")
    try:
        t0 = time.time()
        r = subprocess.run([os.path.join(ROOT, r"target\release\anvil.exe"), "gate",
                            "--exams", cfg['gate']['exams'],
                            "--before-http", f"http://127.0.0.1:{cfg['student']['port']}/v1/chat/completions",
                            "--reuse-before", cfg['gate']['baseline_cache'],
                            "--after-http", f"http://127.0.0.1:{port_c}/v1/chat/completions",
                            "--grader", cfg['gate']['grader'], "--rust-grading", "--jobs", "1",
                            "--baseline-model", cfg['student']['gguf'],
                            "--out", rf"runs\distill\gate-b{args.batch}.json",
                            "--timeout-ms", "300000"],
                           cwd=ROOT, capture_output=True, text=True, timeout=3600)
        wall = time.time() - t0
        if r.returncode != 0:
            raise SystemExit("Why: gate failed. Fix: " + (r.stderr or r.stdout)[-300:])
        with open(os.path.join(ROOT, rf"runs\distill\gate-b{args.batch}.json"), encoding='utf-8') as fh:
            res = json.load(fh)
        deltas = {c['category']: c['delta_pp'] for c in res.get('categories', [])}
        append_state(state_dir, 'gates.jsonl', {"batch": args.batch, "verdict": res.get('verdict'),
                                                "pooled_p": res.get('pooled_p'), "deltas": deltas,
                                                "complete": res.get('complete'), "wall_s": round(wall, 1)})
        print(json.dumps({"batch": args.batch, "verdict": res.get('verdict'),
                          "pooled_p": res.get('pooled_p'), "deltas": deltas,
                          "complete": res.get('complete')}))
    finally:
        p.kill()
        if p.poll() is None:
            p.wait(10)


if __name__ == '__main__':
    main()
