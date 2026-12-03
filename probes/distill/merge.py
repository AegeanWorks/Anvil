# anvil distill stage: merge - adapter -> merged HF -> GGUF.
# Merge is linear (base + scale*BA); scale 0.5 fallback per wave125 precedent.
import argparse
import os
import sys

import torch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, load_config, atomic_write_json  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    ap.add_argument('--batch', type=int, default=1)
    args = ap.parse_args()
    cfg = load_config(args.config)
    state_dir = cfg['paths']['state_dir']
    adapter = os.path.join(state_dir, f"adapter-b{args.batch}")
    if not os.path.exists(adapter):
        raise SystemExit(f"Why: no adapter at {adapter}. Fix: run the train stage first.")

    from transformers import AutoModelForCausalLM, AutoTokenizer
    from peft import PeftModel

    torch.set_num_threads(8)
    mdl = AutoModelForCausalLM.from_pretrained(cfg['student']['hf_name'], torch_dtype=torch.float32)
    pm = PeftModel.from_pretrained(mdl, adapter)
    scale = cfg.get('merge_scale', 1.0)
    if scale != 1.0:
        # wave125 fallback: halving the delta halves the forgetting too
        for mod in pm.base_model.named_modules():
            pass
        for name, mod in pm.base_model.named_modules():
            if hasattr(mod, 'scaling'):
                sc = mod.scaling
                if isinstance(sc, dict):
                    sc['default'] = sc.get('default', 1.0) * scale
                else:
                    mod.scaling = mod.scaling * scale
    merged = pm.merge_and_unload(safe_merge=True)
    merged.config.use_cache = True
    merged.eval()
    merged_dir = os.path.join(state_dir, f"merged-b{args.batch}")
    merged.save_pretrained(merged_dir)
    tok = AutoTokenizer.from_pretrained(cfg['student']['hf_name'])
    tok.save_pretrained(merged_dir)  # conversion needs the fast tokenizer files

    conv = cfg['paths']['convert_script']
    out_gguf = cfg['paths']['out_gguf'] + f"-b{args.batch}.gguf"
    r = subprocess_run = None
    import subprocess
    r = subprocess.run([sys.executable, conv, merged_dir, '--outfile', out_gguf, '--outtype', 'q8_0'],
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("Why: GGUF conversion failed. Fix: " + (r.stderr or r.stdout)[-300:])
    atomic_write_json(os.path.join(state_dir, f"merge-b{args.batch}.json"),
                      {"batch": args.batch, "merged_dir": merged_dir, "gguf": out_gguf})
    print(f"GGUF written: {out_gguf}", flush=True)


if __name__ == '__main__':
    main()
