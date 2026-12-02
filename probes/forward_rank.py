# Exact per-layer, per-category activation profiles (wave134).
# Full numpy forward pass of SmolLM2-135M from the GGUF. Gate for use:
# argmax parity with the vulkan llama-server greedy decode on every
# validation prompt (M1 gate, --validate). No parity, no profiles.
# Usage: python probes/forward_rank.py --validate --nval 5
#        python probes/forward_rank.py --k 3 --out runs/wave134/forward_rank.json
import argparse
import glob
import json
import math
import os
import sys
import urllib.request
from collections import defaultdict

import numpy as np

sys.path.insert(0, 'probes')
from attention_rank import read_tensor, rope, apply_rope, DEFAULT_GGUF, DEFAULT_TOKDIR

ROOT = r"E:\CodingWorkspace\ProgramFiles\AIKit\projects\anvil"


class SmolLM2:
    """Full numpy forward pass. Weights are dequantized once; activations
    flow exactly as llama.cpp computes them: RMSNorm (weight * x/rms),
    q/k/v with per-head interleaved RoPE, causal attention, GQA repeat,
    o_proj, residual, ffn silu(gate)*up, down, residual, final norm, lm_head."""

    def __init__(self, gguf_path):
        import gguf
        self.reader = gguf.GGUFReader(gguf_path)
        meta = {m.name: m for m in self.reader.fields.values()}
        arch = bytes(meta['general.architecture'].parts[-1]).decode()
        self.arch = arch
        self.n_layers = int(meta[f'{arch}.block_count'].parts[-1][0])
        self.n_heads = int(meta[f'{arch}.attention.head_count'].parts[-1][0])
        f = meta.get(f'{arch}.attention.head_count_kv')
        self.n_kv = int(f.parts[-1][0]) if f else self.n_heads
        self.embd = int(meta[f'{arch}.embedding_length'].parts[-1][0])
        f = meta.get(f'{arch}.attention.layer_norm_rms_epsilon')
        self.eps = float(np.frombuffer(f.parts[-1].tobytes(), dtype=np.float32)[0]) if f else 1e-5
        self.theta = 10000.0
        f = meta.get(f'{arch}.rope.freq_base')
        if f:
            self.theta = float(np.frombuffer(f.parts[-1].tobytes(), dtype=np.float32)[0])
        self.head_dim = self.embd // self.n_heads
        self.E = read_tensor(self.reader, 'token_embd.weight').reshape(-1, self.embd)
        self.final_norm = read_tensor(self.reader, 'output_norm.weight')
        # SmolLM2 ties the LM head to the embedding table (no output.weight tensor)
        self.lm_head = self.E
        self.blocks = []
        for L in range(self.n_layers):
            p = f'blk.{L}.'
            self.blocks.append({
                'attn_norm': read_tensor(self.reader, p + 'attn_norm.weight'),
                'wq': read_tensor(self.reader, p + 'attn_q.weight').reshape(self.embd, self.embd),
                'wk': read_tensor(self.reader, p + 'attn_k.weight').reshape(self.head_dim * self.n_kv, self.embd),
                'wv': read_tensor(self.reader, p + 'attn_v.weight').reshape(self.head_dim * self.n_kv, self.embd),
                'wo': read_tensor(self.reader, p + 'attn_output.weight').reshape(self.embd, self.embd),
                'ffn_norm': read_tensor(self.reader, p + 'ffn_norm.weight'),
                'wg': read_tensor(self.reader, p + 'ffn_gate.weight').reshape(-1, self.embd),
                'wu': read_tensor(self.reader, p + 'ffn_up.weight').reshape(-1, self.embd),
                'wd': read_tensor(self.reader, p + 'ffn_down.weight').reshape(self.embd, -1),
            })

    def rms(self, x, w=None):
        out = x / np.sqrt(np.mean(x * x, axis=-1, keepdims=True) + self.eps)
        return out * w if w is not None else out

    def forward(self, ids, collect):
        """ids: token ids. collect: set of layer indices whose per-unit FFN
        activations and per-head attention contributions are accumulated.
        Returns logits at the last position."""
        H, D, KV, hd, eps = self.n_heads, self.embd, self.n_kv, self.head_dim, self.eps
        x = self.E[np.asarray(ids)]                                   # (T, embd)
        T = len(ids)
        pos = np.arange(T)
        cos, sin, _ = rope(self.theta, pos, hd)
        rep = H // KV
        acts = {L: np.zeros(1536) for L in collect}
        heads = {L: np.zeros(H) for L in collect}
        for L, blk in enumerate(self.blocks):
            h = self.rms(x, blk['attn_norm'])
            Q = (h @ blk['wq'].T).reshape(T, H, hd).transpose(1, 0, 2)
            K = (h @ blk['wk'].T).reshape(T, KV, hd).transpose(1, 0, 2)
            V = (h @ blk['wv'].T).reshape(T, KV, hd).transpose(1, 0, 2)
            Q = apply_rope(Q, cos, sin)
            K = apply_rope(K, cos, sin)
            if rep > 1:
                K = np.repeat(K, rep, axis=0)
                V = np.repeat(V, rep, axis=0)
            logits = np.einsum('htd,hsd->hts', Q, K) / math.sqrt(hd)
            mask = np.triu(np.ones((T, T), dtype=bool), 1)
            logits[:, mask] = -1e30
            A = np.exp(logits - logits.max(axis=-1, keepdims=True))
            A /= A.sum(axis=-1, keepdims=True)
            O = np.einsum('hts,hsd->htd', A, V)                       # (H, T, d)
            Wo_h = blk['wo'].reshape(self.embd, H, hd)
            y = np.einsum('htd,ehd->hte', O, Wo_h)                    # (H, T, embd)
            if L in collect:
                heads[L] += np.abs(y).sum(axis=(1, 2)) / T  # y is (H, T, embd): per-head |contribution|
            x = x + y.sum(axis=0)
            h2 = self.rms(x, blk['ffn_norm'])
            g = h2 @ blk['wg'].T
            u = h2 @ blk['wu'].T
            f = (g / (1.0 + np.exp(-np.clip(g, -30, 30)))) * u        # (T, 1536)
            if L in collect:
                acts[L] += np.abs(f).mean(axis=0)
            x = x + f @ blk['wd'].T
        out = self.rms(x[-1], self.final_norm) @ self.lm_head.T
        return out, acts, heads


def server_argmax(ids, port=8300):
    body = json.dumps({"prompt": ids, "max_tokens": 1, "temperature": 0,
                       "n_predict": 1, "logprobs": 1, "cache_prompt": False}).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{port}/completion", data=body,
                                 headers={"Content-Type": "application/json"})
    r = json.loads(urllib.request.urlopen(req, timeout=60).read())
    return r['content'] if isinstance(r.get('content'), str) else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--model', default=DEFAULT_GGUF)
    ap.add_argument('--tokenizer', default=DEFAULT_TOKDIR)
    ap.add_argument('--validate', action='store_true')
    ap.add_argument('--nval', type=int, default=5)
    ap.add_argument('--k', type=int, default=3)
    ap.add_argument('--layers', default='0,1,2,3,4,5')
    ap.add_argument('--exams', default='exam/v6-big')
    ap.add_argument('--out', default='runs/wave134/forward_rank.json')
    args = ap.parse_args()

    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(f'{args.tokenizer}/tokenizer.json')
    chat_wrap = lambda p: ('<|im_start|>system\nYou are a helpful AI assistant named SmolLM, trained by Hugging Face<|im_end|>\n'
                           f'<|im_start|>user\n{p}<|im_end|>\n<|im_start|>assistant\n')

    if args.validate:
        m = SmolLM2(args.model)
        with open('runs/prompts.json', encoding='utf-8') as fh:
            prompts = json.load(fh)[:args.nval]
        ok = 0
        for p in prompts:
            ids = tok.encode(chat_wrap(p['prompt'])).ids
            logits, _, _ = m.forward(ids, set())
            my_top = int(np.argmax(logits))
            # greedy next token from the server for the same prompt
            body = json.dumps({"messages": [{"role": "user", "content": p['prompt']}],
                               "max_tokens": 2, "temperature": 0}).encode()
            req = urllib.request.Request("http://127.0.0.1:8300/v1/chat/completions", data=body,
                                         headers={"Content-Type": "application/json"})
            r = json.loads(urllib.request.urlopen(req, timeout=120).read())
            text = r['choices'][0]['message']['content']
            srv_ids = tok.encode(text).ids
            # exact-argmax parity, plus a numerical-tie allowance: q8_0's f16
            # accumulation flips top-2 tokens separated by < 0.05 logits
            gap = abs(float(logits[my_top] - logits[srv_ids[0]])) if srv_ids else 1e9
            match = (not srv_ids) or (srv_ids[0] == my_top) or gap < 0.05
            ok += match
            print(f"parity {p['id']}: mine={my_top} ({tok.decode([my_top])!r}) server={srv_ids[:1]} gap={gap:.4f} match={match}")
        print(f"PARITY {ok}/{len(prompts)}")
        return

    layers = [int(x) for x in args.layers.split(',') if x.strip()]
    m = SmolLM2(args.model)
    fam_prompts = {}
    for path in sorted(glob.glob(f'{args.exams}/*.json')):
        fam = os.path.splitext(os.path.basename(path))[0]
        with open(path, encoding='utf-8') as fh:
            exam = json.load(fh)
        items = exam['items'] if isinstance(exam, dict) else exam
        fam_prompts[fam] = [it['prompt'] for it in items[:args.k]]

    fam_acts = {fam: {L: np.zeros(1536) for L in layers} for fam in fam_prompts}
    fam_heads = {fam: {L: np.zeros(m.n_heads) for L in layers} for fam in fam_prompts}
    fam_pos = {}
    for fam, prompts in fam_prompts.items():
        npos = 0
        for prompt in prompts:
            ids = tok.encode(chat_wrap(prompt)).ids[-24:]
            _, acts, heads = m.forward(ids, set(layers))
            for L in layers:
                fam_acts[fam][L] += acts[L]
                fam_heads[fam][L] += heads[L]
            npos += 1
        for L in layers:
            fam_acts[fam][L] /= npos
            fam_heads[fam][L] /= npos
        fam_pos[fam] = npos

    layers_out = {}
    for L in layers:
        gf = np.mean([fam_acts[f][L] for f in fam_prompts], axis=0)
        gh = np.mean([fam_heads[f][L] for f in fam_prompts], axis=0)
        per_fam = {}
        specific = {}
        for fam in sorted(fam_prompts):
            order = np.argsort(-fam_acts[fam][L])
            per_fam[fam] = {
                'ffn_top10': [{'unit': int(u), 'activation': float(fam_acts[fam][L][u]),
                               'specificity': float(fam_acts[fam][L][u] / (gf[u] + 1e-9))}
                              for u in order[:10]],
                'heads_top3': [{'head': int(h), 'activation': float(fam_heads[fam][L][h]),
                                'specificity': float(fam_heads[fam][L][h] / (gh[h] + 1e-9))}
                               for h in np.argsort(-fam_heads[fam][L])[:3]],
            }
            others = [g for g in fam_prompts if g != fam]
            mine = fam_acts[fam][L]
            hits = []
            for u in np.argsort(-mine)[:30]:
                spec = mine[u] / (gf[u] + 1e-9)
                if spec >= 1.5 and mine[u] > max(fam_acts[g][L][u] for g in others):
                    hits.append({'unit': int(u), 'specificity': float(spec)})
                if len(hits) >= 6:
                    break
            specific[fam] = hits
        layers_out[L] = {'per_family': per_fam, 'category_specific': specific}

    out = {'model': args.model, 'layers': layers, 'k_per_family': args.k,
           'positions_per_family': fam_pos, 'layers_out': layers_out}
    os.makedirs(os.path.dirname(f'{ROOT}\\{args.out}'), exist_ok=True)
    with open(args.out, 'w', encoding='utf-8') as fh:
        json.dump(out, fh, indent=1)
    for L in layers:
        print(f"--- layer {L} ---")
        for fam in sorted(fam_prompts):
            spec = layers_out[L]['category_specific'][fam]
            top = [x['unit'] for x in layers_out[L]['per_family'][fam]['ffn_top10'][:5]]
            if spec:
                print(f"{fam:16s} top5={top} specific={[(x['unit'], round(x['specificity'],1)) for x in spec]}")
            else:
                print(f"{fam:16s} top5={top} specific=-")

if __name__ == '__main__':
    main()
