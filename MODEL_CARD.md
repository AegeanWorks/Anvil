# Anvil-adopted SmolLM2-135M-Instruct

A SmolLM2-135M-Instruct Q8_0 model whose weights were edited by Anvil, a tool for
proposing and measuring exact tensor edits, and adopted only where a fresh-seed
confirmation beat the model it replaced. The edits and every claim below are
recorded in the project's ADR register (`.aikit/decisions.md`), and the last edit
is verifiable byte for byte.

## Model identity

| | |
|---|---|
| File | `adopt-current.gguf` (138 MB) |
| Architecture | Llama (SmolLM2), 135M parameters, 30 layers, 576 hidden, 1536 FFN |
| Quantization | Q8_0, GGUF v3, 272 tensors |
| Base model | `HuggingFaceTB/SmolLM2-135M-Instruct-GGUF`, file `SmolLM2-135M-Instruct-Q8_0.gguf` |
| Base quantization provenance | built with an importance matrix (`quantize.imatrix.file = /models_out/SmolLM2-135M-Instruct-GGUF/SmolLM2-135M-Instruct.imatrix`, `calibration_datav3.txt`) |
| License of the base | **Apache-2.0** (from the GGUF metadata field `general.license`) |
| Changes | weight-only edits; no retraining, no tokenizer, vocabulary, or architecture change |
| Chat template | unchanged from the base |

## Changes made to the base weights

All three edits were adopted on fresh-seed, deterministic evidence against the
model they replaced. Rows are indexed on `dims[0]`; `blk.N` is the transformer
layer.

| # | Tensor | Shape | Edit | Adopted on |
|---|---|---|---|---|
| 1 | `blk.0.ffn_down.weight` | 1536 x 576 Q8_0 | set rows 72-95 to zero | comprehension +38.5pp (ADR-033) |
| 2 | `blk.0.ffn_down.weight` | 1536 x 576 Q8_0 | set rows 144-159 to zero | small gain, replicated on a fresh seed (ADR-048) |
| 3 | `blk.1.ffn_down.weight` | 1536 x 576 Q8_0 | multiply rows 72-87 by 0.5 | generated code-long 100 -> 158 of 240, +24.167pp, Holm p=0.000002 (ADR-149) |

## Verify the last edit yourself

The tool compares two GGUFs by tensor and maps differing bytes back to rows:

```
python scripts/verify-adopted.py \
    adopt-plus-r144.gguf adopt-current.gguf \
    --expect "blk.1.ffn_down.weight:72-87"
```

Recorded output: `blk.1.ffn_down.weight  288  rows 72-87`, "OK every tensor
difference lies inside the declared row ranges". 288 bytes is exactly 16 rows x 18
Q8_0 blocks per row, and they are the blocks' scale bytes — what halving a row
does. Every other tensor and metadata value is byte-identical (ADR-157).

The two layer-0 edits cannot be byte-verified against a baseline quantized
without an importance matrix, which is why the original Q8_0 file should be used
for that check if exact reproduction matters.

## Measured quality

### Against the unedited base, authored v4 exam (1244 items, both arms fresh, deterministic)

| family | base | adopted | delta |
|---|---|---|---|
| comprehension | 36/135 | 77/135 | +30.370pp |
| bugfix-repo | 85/105 | 102/105 | +16.190pp |
| public-code | 32/105 | 36/105 | +3.810pp |
| context | 54/105 | 55/105 | +0.952pp |
| coding | 54/105 | 54/105 | 0 |
| bugfix | 80/105 | 77/105 | -2.857pp |
| reasoning | 45/139 | 41/139 | -2.878pp |
| recall | 102/130 | 98/130 | -3.077pp |
| code-long | 31/105 | 26/105 | -4.762pp |
| code-repo | 70/105 | 60/105 | -9.524pp |
| bugfix-long | 48/105 | 37/105 | -10.476pp |
| **total** | **637** | **663** | **+26 items, Tradeoff, pooled McNemar p=0.0946** |

Caveat (ADR-156/-157): the baseline used here is a fresh Q8_0 quantization of the
same F16 source, because the original imatrix-quantized base file was no longer
available locally; a few-item delta is within Q8_0 noise, the comprehension and
bugfix-repo gains are not. Obtain `SmolLM2-135M-Instruct-Q8_0.gguf` from the base
repository to reproduce the historic baseline exactly.

### Against the previous adopted model, fresh generated items (n=240 per family, fresh OS seed)

Generated surface: **Adopt**, pooled p=0.002884; code-long +24.167pp (Holm
p=0.000002), bugfix +3.333pp, public-code +1.667pp, recall -2.500pp,
bugfix-repo -2.083pp. Calibrated surface: complete, every family inside the -5pp
floor (context -2.083pp, recall -2.500pp, comprehension -1.250pp). Speed ratio
0.970 on the generated surface, 1.006 calibrated (ADR-149).

### Against the previous adopted model, authored v4 (1244 items)

652 -> 663 (+11), Tradeoff, no family at the floor; public-code +10.476pp,
comprehension +2.963pp, recall +2.308pp, code-long +1.905pp, reasoning -2.878pp
(ADR-154).

## Honest summary

Relative to the unedited base, this model is clearly better at reading
comprehension and repository bug-fixing, slightly better at public-code
generation, and clearly worse at long-form bug-fixing and repository code
generation. It is a trade, not a uniform upgrade. Every other tensor, row band,
dose (0.25-2.0), layer, stack and intervention shape screened around these three
edits failed, so this is the whole of what the search yields (ADR-143 to -157).

## Intended use and limitations

- Intended for the project's own evaluation and for research on weight editing.
  135M parameters: expect weak general knowledge, weak long-form reasoning, and
  unreliable long code generation.
- English only (base metadata `general.languages = ["en"]`).
- Evaluated on Anvil's own generated and authored exams, which were built by the
  same project; they are not an independent benchmark. Absolute pass rates are
  low across the board and should not be read as general capability scores.
- No safety tuning was performed or evaluated here; inherit the base model's
  behaviour and limitations.

## Attribution

Base model: SmolLM2-135M-Instruct by Hugging Face, licensed Apache-2.0.
This is a modified version: the changes are the three weight edits listed above.
The original license text governs the weights; the project's own code license
(Aegean License 1.1 / ACL-1.0) applies to the tool, not to these weights.
