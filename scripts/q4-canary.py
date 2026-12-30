"""One synthetic answer on the release's isolated Inspur configuration."""
import json
import subprocess
import sys
import time

version = sys.argv[1]
assert version in ("234", "235", "236", "247", "248", "249", "250", "253", "254", "255")
model = ("hanasand-small-" if int(version)>=247 else "hanasand-q4-") + version
question = "Explain to a beginner in 90 to 130 words how DNS caching works. Include the role of a resolver, an example with a TTL of 300 seconds, why a site may still use an old IP after a change, and what happens after expiry. Use plain English, no code."
messages = json.loads(input())
assert messages[-1] == {"role":"user", "content":question}
# The benchmark forwards no system context, history or environment data.
body = dict(model=model, messages=[
    dict(role="system",content="Answer without tools. Follow the user's language and instructions precisely."),
    dict(role="user",content=question)], temperature=0, max_tokens=320, stream=False,
    chat_template_kwargs={"enable_thinking":False},cache_prompt=False)
start = time.monotonic()
result = subprocess.run(["ssh","-o","BatchMode=yes","inspur",
    "curl --noproxy '*' -fsS --max-time 25 -H 'Content-Type: application/json' --data-binary @- http://127.0.0.1:5513/v1/chat/completions"],
    input=json.dumps(body), text=True, capture_output=True, timeout=30, check=True)
reply = json.loads(result.stdout)
assert reply["model"] == model and reply["choices"][0]["finish_reason"] == "stop"
t = reply["timings"]
assert t["predicted_n"] > 32 and t["predicted_per_second"] > 0
text = reply["choices"][0]["message"]["content"]
if version == "248":
    assert t.get("draft_n", 0) > 0 and 0 <= t.get("draft_n_accepted",-1) <= t["draft_n"], "Draft model inactive"
print("Answer words",len(text.split()),"within length",90<=len(text.split())<=130,file=sys.stderr)
print(json.dumps(dict(content=text,served_model=model,answer_words=len(text.split()),
    generated_tokens=t["predicted_n"],decode_tps=t["predicted_per_second"],
    draft_tokens=t.get("draft_n"),accepted_tokens=t.get("draft_n_accepted"),
    completion_ms=round((time.monotonic()-start)*1000))),flush=True)
