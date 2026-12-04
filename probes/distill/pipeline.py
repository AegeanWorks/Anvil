# Shared pipeline plumbing for anvil distill stages (wave47): config loading,
# The config is validated by src/distill.rs before any stage runs; these
# helpers re-read it and provide the atomic state + HTTP + grader plumbing.
import json
import os
import subprocess
import tempfile
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def load_config(path):
    with open(path, encoding='utf-8') as fh:
        return json.load(fh)


def _fsync(fd):
    """fsync that tolerates read-only handles on Windows (EBADF) - PRINCIPLE-013
    wants durability where the OS allows it, never a crash on a cosmetic fsync."""
    try:
        os.fsync(fd)
    except OSError as exc:
        if exc.errno != 9:  # EBADF: read-only handle on Windows
            raise


def atomic_write_json(path, obj):
    """temp + fsync + os.replace (PRINCIPLE-013)."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), suffix='.tmp_')
    with os.fdopen(fd, 'w', encoding='utf-8', newline='\n') as fh:
        json.dump(obj, fh, indent=1, ensure_ascii=False)
        fh.flush()
        _fsync(fh.fileno())
    os.replace(tmp, path)
    with open(path, 'rb') as fh:
        _fsync(fh.fileno())


def append_state(state_dir, name, obj):
    """Append one jsonl row, fsync'd (state log, never rewritten)."""
    os.makedirs(state_dir, exist_ok=True)
    p = os.path.join(state_dir, name)
    with open(p, 'a', encoding='utf-8', newline='\n') as fh:
        fh.write(json.dumps(obj, ensure_ascii=False) + "\n")
        fh.flush()
        _fsync(fh.fileno())


def read_done(state_dir, name, key):
    done = set()
    p = os.path.join(state_dir, name)
    if os.path.exists(p):
        with open(p, encoding='utf-8') as fh:
            for line in fh:
                if line.strip():
                    done.add(key(json.loads(line)))
    return done


def chat(port, prompt, temp, max_tokens=700, system=None):
    msgs = ([{"role": "system", "content": system}] if system else []) + \
           [{"role": "user", "content": prompt}]
    body = json.dumps({"messages": msgs, "temperature": temp,
                       "max_tokens": max_tokens}).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{port}/v1/chat/completions",
                                 data=body, headers={"Content-Type": "application/json"})
    r = json.loads(urllib.request.urlopen(req, timeout=600).read())
    return r["choices"][0]["message"]["content"]


def batch_grade(items, grader):
    """items: [{id, answer, checks}] -> {id: passed}; the same batch grader the gate uses."""
    payload = json.dumps({"version": 1, "items": items})
    r = subprocess.run(grader.split() + ["--batch"], input=payload,
                       capture_output=True, text=True, cwd=ROOT, timeout=600)
    if r.returncode != 0:
        raise RuntimeError("grader failed: " + (r.stderr or r.stdout)[:200])
    return {x["id"]: bool(x["passed"]) for x in json.loads(r.stdout)["results"]}
