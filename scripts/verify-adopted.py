#!/usr/bin/env python3
"""Verify that an adopted GGUF differs from its base only where it should.

An adopted model is published with a claim: "these rows of these tensors were
edited, nothing else". The claim is only checkable by comparing bytes, so this
tool parses both GGUFs, compares metadata keys and per-tensor extents, and for
block-quantized tensors reports exactly which rows differ.

Usage:
    python scripts/verify-adopted.py BASE ADOPTED \
        --expect blk.0.ffn_down.weight:72-95,144-159 \
        --expect blk.1.ffn_down.weight:72-87

Exit 0 when every tensor difference lies in an expected row range and every
expected range actually changed. A metadata difference is reported, never
fatal: a base reconstructed by a different quantization build carries different
header bytes while its tensor data can still be identical (ADR-156).

Standard library only (PRINCIPLE-003). Files are read through context managers
in fixed-size chunks, so memory stays bounded on multi-GB models.
"""
import struct
import sys
from pathlib import Path

# GGUF metadata value types to their fixed struct sizes; strings and arrays are
# variable and handled explicitly.
_FIXED = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
# Block-quantized types: bytes per block and elements per block, so a row's
# byte span can be derived from the tensor's column count.
_BLOCKS = {2: (18, 32), 3: (20, 32), 6: (22, 32), 7: (24, 32), 8: (34, 32),
           9: (36, 32), 10: (84, 256), 11: (110, 256), 12: (144, 256),
           13: (176, 256), 14: (210, 256)}
_CHUNK = 1 << 20


def _read_exact(handle, count):
    data = handle.read(count)
    if len(data) != count:
        raise ValueError("unexpected end of file")
    return data


def _skip_value(handle, kind):
    if kind in _FIXED:
        _read_exact(handle, _FIXED[kind])
        return
    if kind == 8:
        length = struct.unpack("<Q", _read_exact(handle, 8))[0]
        _read_exact(handle, length)
        return
    if kind == 9:
        element = struct.unpack("<I", _read_exact(handle, 4))[0]
        count = struct.unpack("<Q", _read_exact(handle, 8))[0]
        if element in (8, 9):
            for _ in range(count):
                _skip_value(handle, element)
        elif element in _FIXED:
            _read_exact(handle, _FIXED[element] * count)
        else:
            raise ValueError(f"unknown array element type {element}")
        return
    raise ValueError(f"unknown metadata value type {kind}")


def parse_header(path):
    """Return (metadata [(key, kind, value offset, end)], extents [(name, shape, dtype, start, end)])."""
    with open(path, "rb") as handle:
        if _read_exact(handle, 4) != b"GGUF":
            raise ValueError(f"{path} is not a GGUF file")
        version = struct.unpack("<I", _read_exact(handle, 4))[0]
        if version < 2:
            raise ValueError(f"{path} uses GGUF version {version}")
        tensors = struct.unpack("<Q", _read_exact(handle, 8))[0]
        values = struct.unpack("<Q", _read_exact(handle, 8))[0]
        alignment = 32
        metadata = []
        for _ in range(values):
            key_len = struct.unpack("<Q", _read_exact(handle, 8))[0]
            key = _read_exact(handle, key_len).decode("utf-8", "replace")
            kind = struct.unpack("<I", _read_exact(handle, 4))[0]
            start = handle.tell()
            _skip_value(handle, kind)
            metadata.append((key, kind, start, handle.tell()))
            if key == "general.alignment" and kind == 4:
                # A u32 value occupies exactly its four value bytes at start.
                alignment = struct.unpack("<I", _read_exact_at(path, start, 4))[0]
        infos = []
        for _ in range(tensors):
            name_len = struct.unpack("<Q", _read_exact(handle, 8))[0]
            name = _read_exact(handle, name_len).decode("utf-8", "replace")
            dims = struct.unpack("<I", _read_exact(handle, 4))[0]
            shape = struct.unpack("<" + "Q" * dims, _read_exact(handle, 8 * dims))
            dtype = struct.unpack("<I", _read_exact(handle, 4))[0]
            offset = struct.unpack("<Q", _read_exact(handle, 8))[0]
            infos.append((name, shape, dtype, offset))
        header_end = handle.tell()
    size = Path(path).stat().st_size
    data_start = (header_end + alignment - 1) // alignment * alignment
    infos.sort(key=lambda info: info[3])
    extents = []
    for index, (name, shape, dtype, offset) in enumerate(infos):
        start = data_start + offset
        end = data_start + infos[index + 1][3] if index + 1 < len(infos) else size
        extents.append((name, shape, dtype, start, end))
    return metadata, extents


def _read_exact_at(path, offset, count):
    with open(path, "rb") as handle:
        handle.seek(offset)
        return _read_exact(handle, count)


def _span_sha(handle, start, end, chunk=_CHUNK):
    """Cheap equality token for a byte span: length plus a rolling sum."""
    handle.seek(start)
    remaining = end - start
    total = 0
    while remaining:
        size = min(chunk, remaining)
        block = handle.read(size)
        total = (total + sum(block)) & 0xFFFFFFFF
        remaining -= size
    return (end - start, total)


def compare_metadata(path_a, path_b, metadata_a, metadata_b):
    """Return (keys only in base, keys only in adopted, keys whose bytes differ)."""
    keys_a = {key for key, _, _, _ in metadata_a}
    keys_b = {key for key, _, _, _ in metadata_b}
    only_a = sorted(keys_a - keys_b)
    only_b = sorted(keys_b - keys_a)
    spans_a = {key: (start, end) for key, _, start, end in metadata_a}
    spans_b = {key: (start, end) for key, _, start, end in metadata_b}
    differing = []
    with open(path_a, "rb") as left, open(path_b, "rb") as right:
        for key in sorted(keys_a & keys_b):
            if _span_sha(left, *spans_a[key]) != _span_sha(right, *spans_b[key]):
                differing.append(key)
    return only_a, only_b, differing


def compare_tensors(path_a, path_b, extents_a, extents_b, chunk=_CHUNK):
    """Yield (name, differing bytes, span length) for tensors that differ.

    Tensors are matched by name, not by order: two quantization runs may emit
    the same tensors in a different order, and only names carry meaning.
    """
    by_name_b = {extent[0]: extent for extent in extents_b}
    names_a = {extent[0] for extent in extents_a}
    names_b = set(by_name_b)
    if names_a != names_b:
        missing = sorted(names_a ^ names_b)
        raise ValueError(f"tensor lists differ: {', '.join(missing)}")
    with open(path_a, "rb") as left, open(path_b, "rb") as right:
        for name in sorted(names_a):
            start_a, end_a = next((e[3], e[4]) for e in extents_a if e[0] == name)
            start_b, end_b = by_name_b[name][3], by_name_b[name][4]
            if end_a - start_a != end_b - start_b:
                yield name, -1, end_a - start_a
                continue
            left.seek(start_a)
            right.seek(start_b)
            differing = 0
            remaining = end_a - start_a
            while remaining:
                size = min(chunk, remaining)
                a_bytes, b_bytes = left.read(size), right.read(size)
                if a_bytes != b_bytes:
                    # Exact count: int.from_bytes(x ^ y) has a 1 bit wherever a
                    # byte differs, so summing byte-wise 1 bits gives the count.
                    differing += sum(1 for x, y in zip(a_bytes, b_bytes) if x != y)
                remaining -= size
            if differing:
                yield name, differing, end_a - start_a


def differing_rows(path_a, path_b, extent, row_bytes, rows, chunk=_CHUNK):
    """Return the sorted row indices whose bytes differ, for one tensor."""
    _, _, _, start, _ = extent
    found = []
    with open(path_a, "rb") as left, open(path_b, "rb") as right:
        for row in range(rows):
            left.seek(start + row * row_bytes)
            right.seek(start + row * row_bytes)
            remaining = row_bytes
            while remaining:
                size = min(chunk, remaining)
                if left.read(size) != right.read(size):
                    found.append(row)
                    break
                remaining -= size
    return found


def _ranges(indices):
    """Collapse sorted indices into "a-b" ranges."""
    ranges = []
    for value in indices:
        if ranges and value == ranges[-1][1] + 1:
            ranges[-1] = (ranges[-1][0], value)
        else:
            ranges.append((value, value))
    return ",".join(f"{a}" if a == b else f"{a}-{b}" for a, b in ranges)


def _parse_expectations(values):
    expected = {}
    for value in values:
        # Accept both "--expect name:rows" and a bare positional "name:rows";
        # a flag token itself is never an expectation.
        for item in value.replace("--expect=", "").split(";"):
            if not item or item.startswith("--"):
                continue
            name, _, span = item.partition(":")
            rows = set()
            for part in span.split(",") if span else []:
                low, _, high = part.partition("-")
                rows.update(range(int(low), int(high or low) + 1))
            expected.setdefault(name, set()).update(rows)
    return expected


def main(argv):
    if len(argv) < 3:
        print(__doc__.strip())
        return 2
    base, adopted = Path(argv[1]), Path(argv[2])
    expected = _parse_expectations(argv[3:])
    metadata_a, extents_a = parse_header(base)
    metadata_b, extents_b = parse_header(adopted)
    only_a, only_b, differing_meta = compare_metadata(base, adopted, metadata_a, metadata_b)
    if only_a or only_b or differing_meta:
        print("metadata differences (informational; tensor data decides):")
        for key in only_a:
            print(f"  only in base: {key}")
        for key in only_b:
            print(f"  only in adopted: {key}")
        for key in differing_meta:
            print(f"  different value: {key}")
    by_name = {extent[0]: extent for extent in extents_a}
    unexpected = []
    changed = set()
    print(f"{'tensor':<32} {'differing bytes':>15}")
    for name, differing, span in compare_tensors(base, adopted, extents_a, extents_b):
        changed.add(name)
        _, shape, dtype, _, _ = by_name[name]
        if differing < 0:
            unexpected.append(f"{name}: tensor size differs between the two files")
            print(f"{name:<32} {'SIZE':>15}")
            continue
        rows_text = ""
        if name in expected:
            if dtype in _BLOCKS and len(shape) == 2:
                block_bytes, block_elements = _BLOCKS[dtype]
                # anvil's row axis is dims[0] and dims[1] is the contiguous
                # column count (verified against the ADR-149 edit: 288 changed
                # block-scale bytes in blk.1.ffn_down are 16 rows x 18 blocks).
                rows, cols = shape
                if cols % block_elements == 0:
                    row_bytes = cols // block_elements * block_bytes
                    found = differing_rows(base, adopted, by_name[name], row_bytes, rows)
                    rows_text = f"  rows {_ranges(found)}"
                    if not set(found) <= expected[name]:
                        extra = _ranges(sorted(set(found) - expected[name]))
                        unexpected.append(f"{name}: rows outside expectation {extra}")
                    if not expected[name] <= set(found):
                        missing = _ranges(sorted(expected[name] - set(found)))
                        unexpected.append(f"{name}: expected rows that did not change: {missing}")
            else:
                unexpected.append(f"{name}: expected row ranges but tensor type {dtype} is not block-quantized 2-D")
        else:
            unexpected.append(f"{name}: tensor changed but no row range was expected")
        print(f"{name:<32} {differing:>15}{rows_text}")
    for name in expected:
        if name not in changed:
            unexpected.append(f"{name}: expected change but the tensor is byte-identical")
    if unexpected:
        print("FAIL the adopted model differs where it should not:")
        for item in unexpected:
            print(f"  - {item}")
        return 1
    print("OK every tensor difference lies inside the declared row ranges, and every declared range changed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
