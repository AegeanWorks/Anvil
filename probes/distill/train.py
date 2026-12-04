# anvil distill stage: train - batched CPU LoRA on the student HF model.
# Config-driven port of the wave125 recipe. Resumable per batch: adapter
# checkpoint per batch under state_dir/adapter-b<N>.
import argparse
import json
import os
import random
import sys

import torch
from torch.utils.data import DataLoader

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pipeline import ROOT, load_config, atomic_write_json  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    ap.add_argument('--batch', type=int, default=1)
    args = ap.parse_args()
    cfg = load_config(args.config)
    state_dir = cfg['paths']['state_dir']
    rows_path = os.path.join(state_dir, 'distill-rows.jsonl')

    with open(rows_path, encoding='utf-8') as fh:
        rows = [json.loads(l) for l in fh if l.strip()]
    train = [r for r in rows if r.get('donor_pass') and not r.get('student_pass')]
    replay = [r for r in rows if r.get('donor_pass') and r.get('student_pass')]
    if not train:
        raise SystemExit("Why: no training rows (student-fail). Fix: run the synth stage first.")
    random.Random(cfg.get('seed', 47)).shuffle(train)
    n = cfg['train']['batch_rows']
    batch = train[(args.batch - 1) * n: args.batch * n]
    if not batch:
        raise SystemExit(f"Why: batch {args.batch} is empty ({len(train)} total rows). "
                         "Fix: lower --batch or generate more rows.")
    # replay buffer: fold in student-passed rows to protect strong families
    data = batch + replay
    print(f"batch {args.batch}: {len(batch)} train + {len(replay)} replay rows", flush=True)

    from transformers import AutoModelForCausalLM, AutoTokenizer
    from peft import LoraConfig, get_peft_model

    torch.set_num_threads(8)
    random.seed(cfg.get('seed', 47))
    torch.manual_seed(cfg.get('seed', 47))

    name = cfg['student']['hf_name']
    tok = AutoTokenizer.from_pretrained(name)
    if tok.pad_token_id is None:
        tok.pad_token = tok.eos_token
    mdl = AutoModelForCausalLM.from_pretrained(name, torch_dtype=torch.float32)
    mdl.eval()

    modules = cfg['train'].get('modules',
                               ["q_proj", "k_proj", "v_proj", "o_proj",
                                "gate_proj", "up_proj", "down_proj"])
    peft_cfg = LoraConfig(r=cfg['train']['r'], lora_alpha=cfg['train']['alpha'],
                          lora_dropout=0.05, target_modules=modules,
                          task_type="CAUSAL_LM")
    mdl = get_peft_model(mdl, peft_cfg)
    mdl.print_trainable_parameters()

    opt = torch.optim.AdamW([p for p in mdl.parameters() if p.requires_grad],
                            lr=cfg['train']['lr'])
    epochs = cfg['train']['epochs']

    def encode(row):
        text = tok.apply_chat_template(row['messages'], tokenize=False)
        ids = tok(text, return_tensors='pt', truncation=True, max_length=1024)
        return ids

    prompt_lens = [tok(r['messages'][0]['content'], return_tensors='pt')['input_ids'].shape[1]
                   for r in data]

    class DS(torch.utils.data.Dataset):
        def __len__(self):
            return len(data)

        def __getitem__(self, i):
            return encode(data[i]), prompt_lens[i]

    def collate(b):
        import torch as T
        maxlen = max(x[0]['input_ids'].shape[1] for x in b)
        input_ids = T.stack([T.nn.functional.pad(x[0]['input_ids'][0], (0, maxlen - x[0]['input_ids'].shape[1]),
                                                 value=tok.pad_token_id or 0) for x in b])
        attn = T.stack([T.nn.functional.pad(x[0]['attention_mask'][0], (0, maxlen - x[0]['attention_mask'].shape[1]),
                                            value=0) for x in b])
        labels = input_ids.clone()
        labels[attn == 0] = -100
        # mask the prompt tokens: train on assistant tokens only
        for i, (_, plen) in enumerate(b):
            labels[i, :min(plen, maxlen)] = -100
        return {"input_ids": input_ids, "attention_mask": attn, "labels": labels}

    dl = DataLoader(DS(), batch_size=4, shuffle=True, collate_fn=collate)
    out_dir = os.path.join(state_dir, f"adapter-b{args.batch}")
    for epoch in range(epochs):
        mdl.train()
        total = 0.0
        for step, batch_d in enumerate(dl):
            out = mdl(**batch_d)
            out.loss.backward()
            opt.step()
            opt.zero_grad()
            total += float(out.loss)
        print(f"epoch {epoch + 1}/{epochs}: loss {total / max(1, step + 1):.4f}", flush=True)
    mdl.save_pretrained(out_dir)
    atomic_write_json(os.path.join(state_dir, f"train-b{args.batch}.json"),
                      {"batch": args.batch, "rows": len(data), "train_rows": len(batch),
                       "replay_rows": len(replay), "epochs": epochs, "loss_last": total / max(1, step + 1),
                       "adapter": out_dir})
    print(f"adapter saved: {out_dir}", flush=True)


if __name__ == '__main__':
    main()
