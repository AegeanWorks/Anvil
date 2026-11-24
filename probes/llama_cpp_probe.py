"""Real local-model probe for anvil.

Reads the exam item from ANVIL_PROMPT (set by `anvil probe-exam`), sends it to a
local llama.cpp server, and prints one JSON object: {"text": "...", "tok_s": N}.

No external API, no keys: the server is a localhost process running a local GGUF.
Start it with probes/start_llama_server.cmd before running the exam.

Configuration through environment:
  ANVIL_SERVER     chat completions URL (default http://127.0.0.1:8089/v1/chat/completions)
  ANVIL_MODEL      model id sent with the request (default "local")
  ANVIL_MAX_TOKENS max predicted tokens (default 160)
  ANVIL_HTTP_TIMEOUT_S positive HTTP timeout in seconds (default 120)

The anvil shell owns the per-item timeout; this adapter only makes the request.
"""

import json
import math
import os
import sys
import urllib.error
import urllib.request

DEFAULT_URL = "http://127.0.0.1:8089/v1/chat/completions"


def http_timeout_seconds() -> float:
    """Return the positive HTTP timeout, refusing silent fallback on bad input."""
    raw = os.environ.get("ANVIL_HTTP_TIMEOUT_S", "120")
    try:
        value = float(raw)
    except ValueError as exc:
        raise ValueError("ANVIL_HTTP_TIMEOUT_S must be a positive finite number") from exc
    if not math.isfinite(value) or value <= 0:
        raise ValueError("ANVIL_HTTP_TIMEOUT_S must be a positive finite number")
    return value


def main() -> int:
    prompt = os.environ.get("ANVIL_PROMPT")
    if not prompt:
        print(json.dumps({"error": "ANVIL_PROMPT is not set; run via anvil probe-exam"}))
        return 2
    url = os.environ.get("ANVIL_SERVER", DEFAULT_URL)
    try:
        max_tokens = max(1, int(os.environ.get("ANVIL_MAX_TOKENS", "160")))
    except ValueError:
        print(json.dumps({"error": "ANVIL_MAX_TOKENS must be an integer"}))
        return 2
    try:
        timeout_s = http_timeout_seconds()
    except ValueError as exc:
        print(json.dumps({"error": str(exc)}))
        return 2

    payload = {
        "model": os.environ.get("ANVIL_MODEL", "local"),
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tokens,
        "temperature": 0.0,
    }
    request = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout_s) as response:
            body = json.loads(response.read().decode("utf-8"))
    except (OSError, urllib.error.URLError, ValueError) as exc:
        print(json.dumps({"error": f"local inference failed: {exc}. Start probes/start_llama_server.cmd."}))
        return 1

    try:
        text = body["choices"][0]["message"]["content"].strip()
    except (KeyError, IndexError, TypeError):
        print(json.dumps({"error": "local server returned no message content"}))
        return 1

    tok_s = 0.0
    timings = body.get("timings") or {}
    speed = timings.get("predicted_per_second")
    if isinstance(speed, (int, float)) and speed > 0:
        tok_s = round(float(speed), 3)
    else:
        predicted = timings.get("predicted_n") or (body.get("usage") or {}).get("completion_tokens")
        seconds = timings.get("predicted_time")
        if isinstance(predicted, (int, float)) and isinstance(seconds, (int, float)) and seconds > 0:
            tok_s = round(float(predicted) / float(seconds), 3)

    print(json.dumps({"text": text, "tok_s": tok_s}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
