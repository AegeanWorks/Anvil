# anvil distill stage: synth - donor invents new graded items, student-fail filter.
# Config-driven port of runs/wave46/synth_generate.py. Resumable via state files.
import argparse
import json
import os
import random
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, chat, batch_grade, append_state, read_done  # noqa: E402

VALID_CHECK_KEYS = ("jsTests", "containsNormalized", "number", "exact", "contains",
                    "oneOf", "choice", "regex", "jsSyntax", "jsSyntax")


def valid_checks(checks):
    if not isinstance(checks, list) or not checks:
        return False
    for ch in checks:
        if not isinstance(ch, dict) or len(ch) != 1:
            return False
        if next(iter(ch)) not in VALID_CHECK_KEYS:
            return False
    return True


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--config', required=True)
    args = ap.parse_args()
    cfg = json.load(open(args.config, encoding='utf-8'))
    donor_port = cfg['donor']['port']
    student_port = cfg['student']['port']
    state_dir = cfg['paths']['state_dir']
    per_family = cfg['synth']['per_family']
    families = cfg['synth']['families']
    replay_families = cfg['synth'].get('replay_families', [])
    rnd = random.Random(cfg.get('seed', 47))

    done = read_done(state_dir, 'synth-items.jsonl', lambda r: r['id'])
    items = []
    seen = set()
    for fam in families + replay_families:
        ex = json.load(open(os.path.join(ROOT, 'exam', 'v6-big', fam + '.json'), encoding='utf-8'))
        pool = ex['items'] if isinstance(ex, dict) else ex
        examples = rnd.sample(pool, 3)
        ex_text = "\n\n".join(json.dumps({"prompt": e['prompt'], "checks": e['checks']},
                                         ensure_ascii=False) for e in examples)
        made = sum(1 for i in done if i.startswith(f'synth-{fam}-'))
        t0 = time.time()
        while made < per_family:
            ask = (f"Here are exam items of the '{fam}' family, in strict JSON:\n\n{ex_text}\n\n"
                   f"Invent ONE new, different item of the same family and difficulty. "
                   f"Reply with ONLY strict JSON: {{\"prompt\": \"...\", \"checks\": [...]}}. "
                   f"Checks must be machine-checkable with these types only: "
                   f"{{\"containsNormalized\": \"...\"}}, {{\"number\": N}}, or "
                   f"{{\"jsTests\": {{\"entry\": \"fn\", \"cases\": [{{\"args\": [...], \"expect\": ...}}]}}}}. "
                   f"The check must be objectively gradeable from the answer text.")
            raw = chat(donor_port, ask, temp=0.9)
            try:
                s = raw[raw.index('{'):raw.rindex('}') + 1]
                item = json.loads(s)
                key = item.get('prompt', '')[:80]
                if valid_checks(item.get('checks')) and item.get('prompt') and key not in seen:
                    iid = f"synth-{fam}-{made:03d}"
                    item.update({'id': iid, 'family': fam, 'category': fam, 'origin': 'donor-synth'})
                    seen.add(key)
                    append_state(state_dir, 'synth-items.jsonl', item)
                    done.add(iid)
                    made += 1
            except Exception:
                continue
        print(f"{fam}: {made} synthetic items ({time.time()-t0:.0f}s)", flush=True)

    # donor answers + grades + student filter
    answers = {}
    todo = [i for i in sorted(done)]
    for iid in todo:
        p = os.path.join(state_dir, 'synth-items.jsonl')
        # (items reloaded from state so resume works)
    items = {}
    p = os.path.join(state_dir, 'synth-items.jsonl')
    for line in open(p, encoding='utf-8'):
        if line.strip():
            it = json.loads(line)
            items[it['id']] = it
    done_ans = read_done(state_dir, 'donor-answers.jsonl', lambda r: r['id'])
    for k, iid in enumerate(sorted(items)):
        if iid in done_ans:
            continue
        ans = chat(donor_port, items[iid]['prompt'], temp=0.0)
        append_state(state_dir, 'donor-answers.jsonl', {"id": iid, "answer": ans})
        if (k + 1) % 50 == 0:
            print(f"  donor answers {k+1}/{len(items)}", flush=True)
    donor_ans = {r['id']: r['answer']
                 for r in map(json.loads, open(os.path.join(state_dir, 'donor-answers.jsonl'), encoding='utf-8'))}

    graded = {}
    B = 50
    ids = sorted(items)
    for i in range(0, len(ids), B):
        chunk = [{"id": iid, "answer": donor_ans[iid], "checks": items[iid]['checks']}
                 for iid in ids[i:i + B]]
        graded.update(batch_grade(chunk, cfg['gate']['grader']))

    # student answers, resumable
    done_stu = read_done(state_dir, 'student-answers.jsonl', lambda r: r['id'])
    for iid in ids:
        if iid in done_stu:
            continue
        sans = chat(student_port, items[iid]['prompt'], temp=0.0)
        append_state(state_dir, 'student-answers.jsonl', {"id": iid, "answer": sans})
    stu_ans = {r['id']: r['answer']
               for r in map(json.loads, open(os.path.join(state_dir, 'student-answers.jsonl'), encoding='utf-8'))}
    stu_pass = {}
    for i in range(0, len(ids), B):
        chunk = [{"id": iid, "answer": stu_ans[iid], "checks": items[iid]['checks']}
                 for iid in ids[i:i + B]]
        stu_pass.update(batch_grade(chunk, cfg['gate']['grader']))

    # rows: train = donor-pass & student-fail; replay = both pass
    rows = []
    for iid in ids:
        it = items[iid]
        ok, sp = graded.get(iid, False), stu_pass.get(iid, False)
        row = {"id": iid, "category": it['family'],
               "messages": [{"role": "user", "content": it['prompt']},
                            {"role": "assistant", "content": donor_ans[iid]}],
               "donor_pass": ok, "student_pass": sp}
        if ok and not sp:
            rows.append(row)
        elif ok and sp:
            rows.append(row)
    rows_path = os.path.join(state_dir, 'distill-rows.jsonl')
    with open(rows_path, 'w', encoding='utf-8', newline='\n') as fh:
        for r in rows:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")
    from collections import Counter
    train = Counter(r['category'] for r in rows if not r['student_pass'])
    replay = Counter(r['category'] for r in rows if r['student_pass'])
    print(f"training rows (student-fail): {dict(train)}", flush=True)
    print(f"replay rows (student-pass): {dict(replay)}", flush=True)


if __name__ == '__main__':
    main()
