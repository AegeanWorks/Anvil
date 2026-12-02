# Offline per-head attention-activation rank (ADR-190 protocol, attention class).
# Layer-0 input proxy identical to the FFN rank that found gate unit 196:
#   x_t = RMSNorm(e_t) over the last-24 token embeddings of each prompt,
# per-head causal attention from q/k/v, head contribution |O_h @ Wo[:, head_h]|.
# Validation: the same script recomputes the FFN unit rank on the same prompts
# and must put SmolLM2-135M layer-0 gate unit 196 first (ADR-190: 924.4).
# Usage: python probes/attention_rank.py [--model <gguf>] [--tokenizer <dir>]
#        [--prompts runs/prompts.json] [--n 40] [--out runs/attention_rank.json]
import argparse
import json
import math
import sys

import numpy as np

DEFAULT_GGUF = r"E:\CodingWorkspace\AI-Models\Anvil-Models\base-smollm2-135m-instruct-q8_0.gguf"
DEFAULT_TOKDIR = r"runs/lora/merged-coding"


def dequant_q8_0(data: np.ndarray, n_elems: int) -> np.ndarray:
    # q8_0: blocks of 32 = 2-byte fp16 scale + 32 int8
    n_blocks = data.size // 34
    blocks = data[: n_blocks * 34].reshape(n_blocks, 34)
    scales = blocks[:, :2].copy().view(np.float16).astype(np.float32).ravel()
    qs = blocks[:, 2:].astype(np.int8).astype(np.float32)
    return (qs * scales[:, None]).reshape(-1)[:n_elems]


def read_tensor(reader, name):
    matches = [t for t in reader.tensors if t.name == name]
    if not matches:
        raise SystemExit(f"Why: GGUF has no tensor {name}. Fix: check the tensor list.")
    t = matches[0]
    raw = np.frombuffer(t.data, dtype=np.uint8)
    n_elems = int(np.prod(t.shape))
    tt = t.tensor_type.name.upper()
    if tt == 'Q8_0':
        return dequant_q8_0(raw, n_elems)
    if tt in ('F16',):
        return raw.view(np.float16).astype(np.float32)
    if tt in ('F32',):
        return raw.view(np.float32)
    if tt == 'BF16':
        return (raw.view(np.uint16).astype(np.uint32) << 16).view(np.float32)
    raise SystemExit(f"Why: unsupported tensor dtype {tt} for {name}. Fix: extend the probe dequantizer.")


def w_out_in(reader, name, out_dim, in_dim):
    # GGUF ne = [in, out] (fastest first); C-order reshape gives (out, in).
    data = read_tensor(reader, name)
    return data.reshape(out_dim, in_dim)


def rope(theta, pos, d):
    inv = 1.0 / (theta ** (np.arange(0, d, 2, dtype=np.float32) / d))
    f = np.asarray(pos, dtype=np.float32)[:, None] * inv[None, :]
    cos, sin = np.cos(f), np.sin(f)
    out = np.empty((len(pos), d), dtype=np.float32)
    out[:, 0::2] = cos
    out[:, 1::2] = sin
    return cos, sin, out


def apply_rope(x, cos, sin):
    # x: (H, T, d) with even/odd interleaved rotation pairs along the last axis
    x_even, x_odd = x[..., 0::2], x[..., 1::2]
    out = np.empty_like(x)
    out[..., 0::2] = x_even * cos - x_odd * sin
    out[..., 1::2] = x_even * sin + x_odd * cos
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--model', default=DEFAULT_GGUF)
    ap.add_argument('--tokenizer', default=DEFAULT_TOKDIR)
    ap.add_argument('--prompts', default='runs/prompts.json')
    ap.add_argument('--n', type=int, default=40)
    ap.add_argument('--layer', type=int, default=0)
    ap.add_argument('--last', type=int, default=24)
    ap.add_argument('--theta', type=float, default=10000.0)
    ap.add_argument('--out', default='runs/attention_rank.json')
    args = ap.parse_args()

    import gguf
    reader = gguf.GGUFReader(args.model)
    meta = {m.name: m for m in reader.fields.values()}

    def scalar(name):
        f = meta.get(name)
        return None if f is None else int(f.parts[-1][0])

    arch = bytes(meta['general.architecture'].parts[-1]).decode()
    n_heads = scalar(f'{arch}.attention.head_count')
    n_kv = scalar(f'{arch}.attention.head_count_kv') or n_heads
    embd = scalar(f'{arch}.embedding_length')
    eps_f = meta.get(f'{arch}.attention.layer_norm_rms_epsilon')
    eps = float(np.frombuffer(eps_f.parts[-1].tobytes(), dtype=np.float32)[0]) if eps_f else 1e-5
    L = args.layer
    head_dim = embd // n_heads
    kv_dim = head_dim * n_kv
    print(f'arch={arch} heads={n_heads} kv={n_kv} embd={embd} head_dim={head_dim}', file=sys.stderr)

    Wq = read_tensor(reader, f'blk.{L}.attn_q.weight').reshape(embd, embd)          # (out, in)
    Wk = read_tensor(reader, f'blk.{L}.attn_k.weight').reshape(kv_dim, embd)        # (kv_out, in)
    Wv = read_tensor(reader, f'blk.{L}.attn_v.weight').reshape(kv_dim, embd)
    Wo = read_tensor(reader, f'blk.{L}.attn_output.weight').reshape(embd, embd)          # (out, in=attn dims)
    E = read_tensor(reader, 'token_embd.weight').reshape(-1, embd)                  # (vocab, embd)
    attn_norm = read_tensor(reader, f'blk.{L}.attn_norm.weight')
    Wg = read_tensor(reader, f'blk.{L}.ffn_gate.weight').reshape(-1, embd)          # (ffn, embd)
    Wu = read_tensor(reader, f'blk.{L}.ffn_up.weight').reshape(-1, embd)
    n_ffn = Wg.shape[0]

    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(f'{args.tokenizer}/tokenizer.json')
    chat_wrap = lambda p: f'<|im_start|>user\n{p}<|im_end|>\n<|im_start|>assistant\n'

    with open(args.prompts, encoding="utf-8") as f:
        prompts = json.load(f)
    seen, sel = set(), []
    for p in prompts:
        if p['id'] in seen:
            continue
        seen.add(p['id'])
        sel.append(p['prompt'])
        if len(sel) >= args.n:
            break

    head_acc = np.zeros(n_heads, dtype=np.float64)   # |O_h @ Wo[:, head_h]| summed
    head_val = np.zeros(n_heads, dtype=np.float64)   # |O_h| (value path only)
    pos_total = 0
    ffn_acc = np.zeros(n_ffn, dtype=np.float64)      # validation: FFN unit rank

    for prompt in sel:
        ids = tok.encode(chat_wrap(prompt)).ids
        ids = ids[-args.last:]
        pos = list(range(len(ids)))
        X = E[np.asarray(ids)]
        X = X / np.sqrt(np.mean(X * X, axis=-1, keepdims=True) + eps)   # pure RMS, no norm weight (matches ADR-190)
        Q = X @ Wq.T
        K = X @ Wk.T
        V = X @ Wv.T
        T = len(ids)
        cos, sin, _ = rope(args.theta, pos, head_dim)
        Q = Q.reshape(T, n_heads, head_dim).transpose(1, 0, 2)      # (H, T, d)
        K = K.reshape(T, n_kv, head_dim).transpose(1, 0, 2)
        V = V.reshape(T, n_kv, head_dim).transpose(1, 0, 2)
        Q = apply_rope(Q, cos, sin)
        K = apply_rope(K, cos, sin)
        rep = n_heads // n_kv
        if rep > 1:
            K = np.repeat(K, rep, axis=0)
            V = np.repeat(V, rep, axis=0)
        logits = np.einsum('htd,hsd->hts', Q, K) / math.sqrt(head_dim)
        mask = np.triu(np.ones((T, T), dtype=bool), 1)
        logits[:, mask] = -1e30
        A = np.exp(logits - logits.max(axis=-1, keepdims=True))
        A /= A.sum(axis=-1, keepdims=True)
        O = np.einsum('hts,hsd->htd', A, V)                          # (H, T, d)
        Wo_h = Wo.reshape(embd, n_heads, head_dim)                   # out, H, d_in
        contrib = np.einsum('htd,ehd->hte', O, Wo_h)                 # (H, T, out)
        head_acc += np.abs(contrib).sum(axis=(1, 2))
        head_val += np.abs(O).sum(axis=(1, 2))
        pos_total += T
        Hg = X @ Wg.T
        U = X @ Wu.T
        F = Hg * (1.0 / (1.0 + np.exp(-np.clip(Hg, -30, 30)))) * U
        ffn_acc += np.abs(F).sum(axis=0)

    head_mean = head_acc / pos_total
    head_val_mean = head_val / pos_total
    order = np.argsort(-head_mean)
    rank = [{'head': int(h),
             'mean_abs_contrib': float(head_mean[h]),
             'value_path': float(head_val_mean[h])} for h in order]
    top16 = [int(h) for h in order[:16]]

    ffn_mean = ffn_acc / pos_total
    ffn_order = np.argsort(-ffn_mean)
    ffn_top = [{'unit': int(u), 'activation': float(ffn_mean[u])} for u in ffn_order[:5]]

    result = {
        'model': args.model, 'layer': L, 'prompts': len(sel), 'positions': pos_total,
        'heads': n_heads, 'kv_heads': n_kv, 'head_dim': head_dim,
        'head_rank': rank, 'top16_heads': top16,
        'ffn_validation_top5': ffn_top,
        'ffn_unit196_activation': float(ffn_mean[196]) if len(ffn_mean) > 196 else None,
        'ffn_unit196_rank': int(np.where(ffn_order == 196)[0][0]) if 196 in ffn_order else None,
    }
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(result, f, indent=1)
    print(f"top heads: {top16[:8]}")
    print(f"ffn validation: unit 196 rank {result['ffn_unit196_rank']}, activation {result['ffn_unit196_activation']:.1f} (ADR-190: rank 1, 924.4 on 5 context prompts)")
    print("ffn top5:", [(t['unit'], round(t['activation'], 1)) for t in ffn_top])

if __name__ == '__main__':
    main()
