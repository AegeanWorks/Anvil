# anvil distill stage: synth - donor invents new graded items, student-fail filter.
# Config-driven port of runs/wave46/synth_generate.py. Resumable via state files.
# PIPELINED PER FAMILY: for each family, generate -> donor answers -> grade ->
# student answers -> rows appended incrementally, so training can start as soon
# as the first family yields rows (batch cadence does not wait for all families).
import argparse
import json
import os
import random
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pipeline import ROOT, chat, batch_grade, append_state, read_done  # noqa: E402

VALID_CHECK_KEYS = ("jsTests", "containsNormalized", "number", "exact", "contains",
                    "oneOf", "choice", "regex", "jsSyntax")


def salvage_items(raw):
    """Recover items from a malformed donor JSON array: escape raw control
    characters inside JSON strings, then per-object brace-match salvage."""
    if '[' not in raw or ']' not in raw:
        return []  # no array at all (prose refusal, truncation)
    s = raw[raw.index('['):raw.rindex(']') + 1]

    def esc(m):
        return m.group(0).replace('\n', '\\n').replace('\t', '\\t').replace('\r', '')

    fixed = re.sub(r'"(?:[^"\\]|\\.)*"', esc, s, flags=re.S)
    try:
        arr = json.loads(fixed)
        return arr if isinstance(arr, list) else []
    except Exception:
        objs, depth, start = [], 0, None
        for i, ch in enumerate(fixed):
            if ch == '{':
                if depth == 0:
                    start = i
                depth += 1
            elif ch == '}':
                depth -= 1
                if depth == 0 and start is not None:
                    try:
                        objs.append(json.loads(fixed[start:i + 1]))
                    # hygiene: allow salvage is best-effort; unparseable objects are skipped
                    except Exception:
                        pass
        return objs


def valid_checks(checks):
    if not isinstance(checks, list) or not checks:
        return False
    for ch in checks:
        if not isinstance(ch, dict) or len(ch) != 1:
            return False
        if next(iter(ch)) not in VALID_CHECK_KEYS:
            return False
    return True


def load_items(state_dir):
    items = {}
    p = os.path.join(state_dir, 'synth-items.jsonl')
    if os.path.exists(p):
        with open(p, encoding='utf-8') as fh:
            for line in fh:
                if line.strip():
                    it = json.loads(line)
                    items[it['id']] = it
    return items


def answers_map(state_dir, name):
    p = os.path.join(state_dir, name)
    out = {}
    if os.path.exists(p):
        with open(p, encoding='utf-8') as fh:
            for line in fh:
                if line.strip():
                    d = json.loads(line)
                    out[d['id']] = d['answer']
    return out


def clean_answer(text):
    """Strip JS module artifacts that confuse the grader (export lines, import
    lines) from a student answer. Content is unchanged - this is normalization
    only. Keeps the answer faithful to the exam prompt."""
    text = re.sub(r'(?m)^\s*(?:import|export)\s.*$', '', text)
    return text


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    args = ap.parse_args()
    with open(args.config, encoding='utf-8') as fh:
        cfg = json.load(fh)
    donor_port = cfg['donor']['port']
    student_port = cfg['student']['port']
    state_dir = cfg['paths']['state_dir']
    # advisory lock: two concurrent writers corrupt id pairing (wave47 lesson)
    os.makedirs(state_dir, exist_ok=True)
    lock = os.path.join(state_dir, '.lock')
    try:
        if os.path.exists(lock) and time.time() - os.path.getmtime(lock) < 7200:
            raise SystemExit("Why: another synth run holds the state lock (<2h old). "
                             "Fix: wait or delete the stale .lock file.")
        if os.path.exists(lock):
            os.remove(lock)  # stale beyond the 2h window: reclaim it
        fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        with os.fdopen(fd, 'w') as fh:
            fh.write(str(os.getpid()))
    except SystemExit:
        raise
    except FileExistsError:
        raise SystemExit("Why: another synth run created the state lock first. "
                         "Fix: wait or delete the stale .lock file.")
    except OSError:  # hygiene: allow advisory lock is best-effort; never fail a run on an exotic FS
        pass
    per_family = cfg['synth']['per_family']
    rnd = random.Random(cfg.get('seed', 47))
    run = cfg.get('run', 'r0')  # run salt: ids never collide across state wipes

    rows_path = os.path.join(state_dir, 'distill-rows.jsonl')
    have_rows = set()
    if os.path.exists(rows_path):
        with open(rows_path, encoding='utf-8') as fh:
            for l in fh:
                if l.strip():
                    have_rows.add(json.loads(l)['id'])

    def flush_rows(new_rows):
        with open(rows_path, 'a', encoding='utf-8', newline='\n') as fh:
            for r in new_rows:
                fh.write(json.dumps(r, ensure_ascii=False) + "\n")

    for fam in cfg['synth']['families'] + cfg['synth'].get('replay_families', []):
        done_items = {i for i in load_items(state_dir) if i.startswith(f'synth-{fam}-')}
        if len(done_items) < per_family:
            with open(os.path.join(ROOT, 'exam', 'v6-big', fam + '.json'), encoding='utf-8') as fh:
                ex = json.load(fh)
            pool = ex['items'] if isinstance(ex, dict) else ex
            made = len(done_items)
            seen = {it['prompt'][:80] for it in load_items(state_dir).values()}
            t0 = time.time()
            BATCH = 8  # items per donor call; bad ones are retried by the loop
            while made < per_family:
                want = min(BATCH, per_family - made)
                # rotate examples each call + demand bug diversity: near-clones
                # of the examples are filtered by the student anyway (they pass)
                examples = rnd.sample(pool, 3)
                ex_text = "\n\n".join(json.dumps({"prompt": e['prompt'], "checks": e['checks']},
                                                 ensure_ascii=False) for e in examples)
                ask = (f"Here are exam items of the '{fam}' family, in strict JSON:\n\n{ex_text}\n\n"
                       f"Invent {want} NEW, DIFFERENT items of the same family and difficulty. "
                       f"Each item must break the code in a DIFFERENT way: vary the bug type "
                       f"(off-by-one, wrong comparison, wrong property/field, null/undefined "
                       f"handling, wrong return type, missing edge case, inverted logic, "
                       f"wrong default...), the function's purpose, and its signature. "
                       f"Do NOT reuse the bug from the examples. "
                       f"Reply with ONLY a strict JSON array of {want} objects, each: "
                       f"{{\"prompt\": \"...\", \"checks\": [...]}}. "
                       f"Checks must be machine-checkable with these types only: "
                       f"{{\"containsNormalized\": \"...\"}}, {{\"number\": N}}, or "
                       f"{{\"jsTests\": {{\"entry\": \"fn\", \"cases\": [{{\"args\": [...], \"expect\": ...}}]}}}}. "
                       f"The check must be objectively gradeable from the answer text.")
                raw = chat(donor_port, ask, temp=0.9, max_tokens=2400)
                batch_items = salvage_items(raw)
                if not batch_items:
                    continue
                for item in batch_items:
                    if made >= per_family:
                        break
                    try:
                        key = item.get('prompt', '')[:80]
                        if valid_checks(item.get('checks')) and item.get('prompt') and key not in seen:
                            iid = f"synth-{fam}-{run}-{made:03d}"
                            item.update({'id': iid, 'family': fam, 'category': fam, 'origin': 'donor-synth'})
                            append_state(state_dir, 'synth-items.jsonl', item)
                            seen.add(key)
                            made += 1
                    except (AttributeError, TypeError, ValueError):  # hygiene: allow malformed donor item is skipped; the retry loop re-asks
                        continue
            print(f"{fam}: {made} synthetic items ({time.time()-t0:.0f}s)", flush=True)

        # donor answers (resumable)
        items = {i: it for i, it in load_items(state_dir).items() if it['family'] == fam}
        donor_ans = answers_map(state_dir, 'donor-answers.jsonl')
        for iid in sorted(items):
            if iid not in donor_ans:
                donor_ans[iid] = chat(donor_port, items[iid]['prompt'], temp=0.0)
                append_state(state_dir, 'donor-answers.jsonl', {"id": iid, "answer": donor_ans[iid]})

        # grade donor answers
        ids = sorted(items)
        graded = {}
        for i in range(0, len(ids), 50):
            chunk = [{"id": iid, "answer": donor_ans[iid], "checks": items[iid]['checks']}
                     for iid in ids[i:i + 50]]
            graded.update(batch_grade(chunk, cfg['gate']['grader']))

        # student answers (resumable) + rows
        stu_ans = answers_map(state_dir, 'student-answers.jsonl')
        new_rows = []
        for iid in ids:
            if iid not in stu_ans:
                stu_ans[iid] = chat(student_port, items[iid]['prompt'], temp=0.0)
                append_state(state_dir, 'student-answers.jsonl', {"id": iid, "answer": stu_ans[iid]})
            if iid in have_rows:
                continue
            ok = graded.get(iid, False)
            sp_check = batch_grade([{"id": iid, "answer": stu_ans[iid], "checks": items[iid]['checks']}],
                                   cfg['gate']['grader']).get(iid, False)
            row = {"id": iid, "category": fam,
                   "messages": [{"role": "user", "content": items[iid]['prompt']},
                                {"role": "assistant", "content": donor_ans[iid]}],
                   "donor_pass": ok, "student_pass": sp_check}
            new_rows.append(row)
            have_rows.add(iid)
        flush_rows(new_rows)
        tr = sum(1 for r in new_rows if not r['student_pass'])
        rp = sum(1 for r in new_rows if r['student_pass'])
        print(f"{fam}: +{len(new_rows)} rows ({tr} train / {rp} replay)", flush=True)

    with open(rows_path, encoding='utf-8') as fh:
        rows = [json.loads(l) for l in fh if l.strip()]
    from collections import Counter
    print("FINAL training rows:", dict(Counter(r['category'] for r in rows if not r['student_pass'])), flush=True)
    print("FINAL replay rows:", dict(Counter(r['category'] for r in rows if r['student_pass'])), flush=True)


if __name__ == '__main__':
    main()
