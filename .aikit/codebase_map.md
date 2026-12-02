# Codebase Map & Symbol Catalog 🗺️

> **AUTO-GENERATED & VERIFIED BY `aikit update-kb`**
> This document catalogues source modules, types, and exported functions. See Map Coverage for any stack it does not index.

---

## 📊 Codebase Metrics
- **Total Python Modules**: `5`
- **Total Classes**: `1`
- **Total Top-Level Functions**: `22`
- **Total Class Methods**: `3`
- **Total Source Lines**: `980`

## 🧭 Map Coverage
- **Indexed**: python (`5` module(s))
- **Not indexed by this map**: rust (`81` file(s))

> Only Python symbols are catalogued. A language above is reported as not indexed, never as verified by this map.

---

## 📦 Modules & Exported Symbols

### [`probes/attention_rank.py`](probes/attention_rank.py)
**Size**: `197` lines

**Functions:**
- `def dequant_q8_0(data, n_elems)`
- `def read_tensor(reader, name)`
- `def w_out_in(reader, name, out_dim, in_dim)`
- `def rope(theta, pos, d)`
- `def apply_rope(x, cos, sin)`
- `def main()`

---

### [`probes/category_rank.py`](probes/category_rank.py)
**Size**: `158` lines

**Functions:**
- `def main()`

---

### [`probes/forward_rank.py`](probes/forward_rank.py)
**Size**: `238` lines

**Classes:**
- `class SmolLM2` - *Full numpy forward pass. Weights are dequantized once; activations*
  - Method `.__init__(gguf_path)`
  - Method `.rms(x, w)`
  - Method `.forward(ids, collect)` - *ids: token ids. collect: set of layer indices whose per-unit FFN*

**Functions:**
- `def server_argmax(ids, port)`
- `def main()`

---

### [`probes/llama_cpp_probe.py`](probes/llama_cpp_probe.py)
> *Real local-model probe for anvil.*

**Size**: `98` lines

**Functions:**
- `def http_timeout_seconds()` - *Return the positive HTTP timeout, refusing silent fallback on bad input.*
- `def main()`

---

### [`scripts/verify-adopted.py`](scripts/verify-adopted.py)
> *Verify that an adopted GGUF differs from its base only where it should.*

**Size**: `289` lines

**Functions:**
- `def _read_exact(handle, count)`
- `def _skip_value(handle, kind)`
- `def parse_header(path)` - *Return (metadata [(key, kind, value offset, end)], extents [(name, shape, dtype, start, end)]).*
- `def _read_exact_at(path, offset, count)`
- `def _span_sha(handle, start, end, chunk)` - *Cheap equality token for a byte span: length plus a rolling sum.*
- `def compare_metadata(path_a, path_b, metadata_a, metadata_b)` - *Return (keys only in base, keys only in adopted, keys whose bytes differ).*
- `def compare_tensors(path_a, path_b, extents_a, extents_b, chunk)` - *Yield (name, differing bytes, span length) for tensors that differ.*
- `def differing_rows(path_a, path_b, extent, row_bytes, rows, chunk)` - *Return the sorted row indices whose bytes differ, for one tensor.*
- `def _ranges(indices)` - *Collapse sorted indices into "a-b" ranges.*
- `def _parse_expectations(values)`
- `def main(argv)`

---
