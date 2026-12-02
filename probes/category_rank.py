# Per-category neuron/head activation profiles (user proposal, wave133).
# For each exam family: take the first K items, compute the ADR-190 layer-0
# proxy (x_t = RMS(e_t), validated: unit 196 ranks 1 on context prompts),
# accumulate per-unit |silu(g*x)*(u*x)| and per-head attention contribution,
# then report per-family top lists and category-specific neurons
# (high in one family, low elsewhere) to target next.
# Usage: python probes/category_rank.py [--k 4] [--layer 0]
#        [--out runs/wave133/category_rank.json]
import argparse
import json
import math
import sys
from collections import defaultdict

import numpy as np

sys.path.insert(0, 'probes')
from attention_rank import (read_tensor, rope, apply_rope,
                            DEFAULT_GGUF, DEFAULT_TOKDIR)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--model', default=DEFAULT_GGUF)
    ap.add_argument('--tokenizer', default=DEFAULT_TOKDIR)
    ap.add_argument('--exams', default='exam/v6-big')
    ap.add_argument('--k', type=int, default=4)
    ap.add_argument('--layers', default='0')
    ap.add_argument('--theta', type=float, default=10000.0)
    ap.add_argument('--last', type=int, default=24)
    ap.add_argument('--out', default='runs/wave133/category_rank.json')  # layer tag appended per --layers
    args = ap.parse_args()

    import gguf
    reader = gguf.GGUFReader(args.model)
    meta = {m.name: m for m in reader.fields.values()}
    arch = bytes(meta['general.architecture'].parts[-1]).decode()
    f = meta.get(f'{arch}.attention.head_count')
    n_heads = int(f.parts[-1][0])
    f = meta.get(f'{arch}.attention.head_count_kv')
    n_kv = int(f.parts[-1][0]) if f else n_heads
    f = meta.get(f'{arch}.embedding_length')
    embd = int(f.parts[-1][0])
    f = meta.get(f'{arch}.attention.layer_norm_rms_epsilon')
    eps = float(np.frombuffer(f.parts[-1].tobytes(), dtype=np.float32)[0]) if f else 1e-5
    layers = [int(x) for x in args.layers.split(',') if x.strip()]
    head_dim = embd // n_heads
    kv_dim = head_dim * n_kv
    E = read_tensor(reader, 'token_embd.weight').reshape(-1, embd)

    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(f'{args.tokenizer}/tokenizer.json')
    chat_wrap = lambda p: f'<|im_start|>user\n{p}<|im_end|>\n<|im_start|>assistant\n'

    import glob, os
    fam_prompts = {}
    for path in sorted(glob.glob(f'{args.exams}/*.json')):
        fam = os.path.splitext(os.path.basename(path))[0]
        with open(path, encoding='utf-8') as handle:
            exam = json.load(handle)
        items = exam['items'] if isinstance(exam, dict) else exam
        fam_prompts[fam] = [it['prompt'] for it in items[:args.k]]

    def silu(v):
        return v / (1.0 + np.exp(-np.clip(v, -30, 30)))

    fam_ffn = {}
    fam_head = {}
    fam_pos = {}
    for fam, prompts in fam_prompts.items():
        acc = np.zeros(1536, dtype=np.float64)
        hacc = np.zeros(n_heads, dtype=np.float64)
        npos = 0
        for prompt in prompts:
            ids = tok.encode(chat_wrap(prompt)).ids[-args.last:]
            pos = list(range(len(ids)))
            X = E[np.asarray(ids)]
            X = X / np.sqrt(np.mean(X * X, axis=-1, keepdims=True) + eps)
            T = len(ids)
            cos, sin, _ = rope(args.theta, pos, head_dim)
            for L in layers:
                Wq = read_tensor(reader, f'blk.{L}.attn_q.weight').reshape(embd, embd)
                Wk = read_tensor(reader, f'blk.{L}.attn_k.weight').reshape(kv_dim, embd)
                Wv = read_tensor(reader, f'blk.{L}.attn_v.weight').reshape(kv_dim, embd)
                Wo = read_tensor(reader, f'blk.{L}.attn_output.weight').reshape(embd, embd)
                Wg = read_tensor(reader, f'blk.{L}.ffn_gate.weight').reshape(-1, embd)
                Wu = read_tensor(reader, f'blk.{L}.ffn_up.weight').reshape(-1, embd)
                Hg = silu(X @ Wg.T) * (X @ Wu.T)
                acc += np.abs(Hg).sum(axis=0)
                Q = apply_rope((X @ Wq.T).reshape(T, n_heads, head_dim).transpose(1, 0, 2), cos, sin)
                K = apply_rope((X @ Wk.T).reshape(T, n_kv, head_dim).transpose(1, 0, 2), cos, sin)
                V = (X @ Wv.T).reshape(T, n_kv, head_dim).transpose(1, 0, 2)
                rep = n_heads // n_kv
                if rep > 1:
                    K = np.repeat(K, rep, axis=0)
                    V = np.repeat(V, rep, axis=0)
                logits = np.einsum('htd,hsd->hts', Q, K) / math.sqrt(head_dim)
                mask = np.triu(np.ones((T, T), dtype=bool), 1)
                logits[:, mask] = -1e30
                A = np.exp(logits - logits.max(axis=-1, keepdims=True))
                A /= A.sum(axis=-1, keepdims=True)
                O = np.einsum('hts,hsd->htd', A, V)
                Wo_h = Wo.reshape(embd, n_heads, head_dim)
                contrib = np.einsum('htd,ehd->hte', O, Wo_h)
                hacc += np.abs(contrib).sum(axis=(1, 2))
            npos += T
        fam_ffn[fam] = acc / (npos * len(layers))
        fam_head[fam] = hacc / (npos * len(layers))
        fam_pos[fam] = npos

    families = sorted(fam_ffn)
    global_ffn = np.mean([fam_ffn[f] for f in families], axis=0)
    global_head = np.mean([fam_head[f] for f in families], axis=0)

    out = {'model': args.model, 'layers': layers, 'k_per_family': args.k,
           'families': families, 'positions_per_family': fam_pos, 'per_family': {}}
    for fam in families:
        order = np.argsort(-fam_ffn[fam])
        top = [{'unit': int(u), 'activation': float(fam_ffn[fam][u]),
                'specificity': float(fam_ffn[fam][u] / (global_ffn[u] + 1e-9))}
               for u in order[:20]]
        horder = np.argsort(-fam_head[fam])
        htop = [{'head': int(h), 'activation': float(fam_head[fam][h]),
                 'specificity': float(fam_head[fam][h] / (global_head[h] + 1e-9))}
                for h in horder[:5]]
        out['per_family'][fam] = {'ffn_top20': top, 'heads_top5': htop}

    # category-specific neurons: top-3 activation in exactly one family and
    # specificity >= 1.5 there, below-median elsewhere
    specific = {}
    for fam in families:
        others = [g for g in families if g != fam]
        mine = fam_ffn[fam]
        cand = np.argsort(-mine)[:30]
        hits = []
        for u in cand:
            spec = mine[u] / (global_ffn[u] + 1e-9)
            other_max = max(fam_ffn[g][u] for g in others)
            if spec >= 1.5 and mine[u] > other_max:
                hits.append({'unit': int(u), 'activation': float(mine[u]), 'specificity': float(spec)})
            if len(hits) >= 8:
                break
        specific[fam] = hits
    out['category_specific'] = specific
    with open(args.out, 'w', encoding='utf-8') as handle:
        if len(layers) > 1:
            args.out = args.out.replace('.json', f'-l{layers[0]}-{layers[-1]}.json')
        json.dump(out, handle, indent=1)

    for fam in families:
        t = out['per_family'][fam]['ffn_top20'][:5]
        heads = [h['head'] for h in out['per_family'][fam]['heads_top5'][:3]]
        print(f"{fam:16s} ffn_top5={[x['unit'] for x in t]} heads_top3={heads}")
        if specific[fam]:
            print(f"{'':16s} specific: {[(x['unit'], round(x['specificity'],1)) for x in specific[fam][:5]]}")

if __name__ == '__main__':
    main()
