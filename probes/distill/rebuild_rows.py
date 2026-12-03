# Rebuild distill-rows.jsonl from the item/answer state with clean_answer
# normalization (strip import/export lines that break the grader's VM).
# Resumable: answers/student-answers are read fresh; rows rewritten fully.
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, batch_grade  # noqa: E402

STATE = os.path.join(ROOT, 'runs', 'distill', 'wave47')


def load(name):
    p = os.path.join(STATE, name)
    if not os.path.exists(p):
        return []
    return [json.loads(l) for l in open(p, encoding='utf-8') if l.strip()]


def clean_answer(text):
    return re.sub(r'(?m)^\s*(?:import|export)\s.*$', '', text)


def main():
    items = load('synth-items.jsonl')
    ans = {x['id']: x['answer'] for x in load('donor-answers.jsonl')}
    stu = {x['id']: x['answer'] for x in load('student-answers.jsonl')}
    seen_prompts = {i['id']: i for i in items}

    # dedupe: last item per id wins, answers keyed by id
    uniq = {}
    for it in items:
        uniq[it['id']] = it

    rows = []
    B = 50
    ids = list(uniq)
    donor_pass, stu_pass = {}, {}
    for i in range(0, len(ids), B):
        chunk = ids[i:i + B]
        d_items = [{"id": iid, "answer": clean_answer(ans[iid]), "checks": uniq[iid]['checks']}
                   for iid in chunk if iid in ans]
        s_items = [{"id": iid, "answer": clean_answer(stu[iid]), "checks": uniq[iid]['checks']}
                   for iid in chunk if iid in stu]
        donor_pass.update(batch_grade(d_items, 'node probes/grade_checks.mjs') if d_items else {})
        stu_pass.update(batch_grade(s_items, 'node probes/grade_checks.mjs') if s_items else {})

    for iid in ids:
        it = uniq[iid]
        if iid not in ans:
            continue  # donor answer not generated yet
        if not donor_pass.get(iid, False):
            label = 'donor-fail'
        elif iid not in stu or not stu_pass.get(iid, False):
            label = 'train'
        else:
            label = 'replay'
        rows.append({"id": iid, "category": it['family'], 'label': label,
                     "messages": [{"role": "user", "content": it['prompt']},
                                  {"role": "assistant", "content": clean_answer(ans[iid])}],
                     "donor_pass": donor_pass.get(iid, False),
                     "student_pass": stu_pass.get(iid, False)})

    out = os.path.join(STATE, 'distill-rows.jsonl')
    with open(out, 'w', encoding='utf-8', newline='\n') as fh:
        for r in rows:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")
    tr = sum(1 for r in rows if r['label'] == 'train')
    rp = sum(1 for r in rows if r['label'] == 'replay')
    df = sum(1 for r in rows if r['label'] == 'donor-fail')
    print(f"rows rebuilt: {len(rows)} (train {tr}, replay {rp}, donor-fail {df})")


if __name__ == '__main__':
    main()
