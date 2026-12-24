"""Stands in for `claude`: same input and output format, scripted answers (from FAKE_TURNS)."""
import json, os, sys
turns = json.loads(os.environ["FAKE_TURNS"])
log = open(os.environ["FAKE_LOG"], "a", encoding="utf-8")
for line in sys.stdin:
    log.write(line); log.flush()
    if not turns:
        break
    text = turns.pop(0)
    if text.startswith("ERROR "):
        print(json.dumps({"type": "result", "is_error": True, "result": text[6:]}), flush=True); continue
    for i in range(0, len(text), 7):
        print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text[i:i+7]}}}), flush=True)
    print(json.dumps({"type": "result", "is_error": False, "result": text}), flush=True)
