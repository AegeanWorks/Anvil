# Verify donor/student pass rates on the rebuilt rows with clean_answer applied.
# Answers are cleaned (export/import stripped) exactly as rebuild_rows.py does;
# this checks that the cleaning recovers the donor's true pass rate.
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pipeline import ROOT, batch_grade  # noqa: E402

STATE = os.path.join(ROOT, 'runs', 'distill', 'wave47')


def load(name):
    p = os.path.join(STATE, name)
    if not os.path.exists(p):
        return []
    with open(p, encoding='utf-8') as fh:
        return [json.loads(l) for l in fh if l.strip()]


def clean_answer(text):
    return re.sub(r'(?m)^\s*(?:import|export)\s.*$', '', text)


def main():
    items = {x['id']: x for x in load('synth-items.jsonl')}
    ans = {x['id']: x['answer'] for x in load('donor-answers.jsonl')}
    stu = {x['id']: x['answer'] for x in load('student-answers.jsonl')}
    rows = load('distill-rows.jsonl')
    dp, sp = 0, 0
    for r in rows:
        iid = r['id']
        if iid not in ans or iid not in stu:
            continue
        it = items[iid]['checks']
        d = batch_grade([{"id": iid, "answer": clean_answer(ans[iid]), "checks": it}],
                        'node probes/grade_checks.mjs').get(iid, False)
        s = batch_grade([{"id": iid, "answer": clean_answer(stu[iid]), "checks": it}],
                        'node probes/grade_checks.mjs').get(iid, False)
        dp += bool(d)
        sp += bool(s)
    print(f"donor-pass after export-strip: {dp} / {len(rows)}")
    print(f"student-pass after export-strip: {sp} / {len(rows)}")
    # train rows = donor pass, student fail (with the cleaned student answer)
    both = sum(1 for r in rows if r['id'] in ans and r['id'] in stu)
    print(f"graded pairs: {both}")
    print(f"=> TRAIN rows (donor pass, student fail): recompute from per-row grades - donor {dp}, student {sp}")


if __name__ == '__main__':
    main()
