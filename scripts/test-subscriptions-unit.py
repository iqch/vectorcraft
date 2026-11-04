"""Facade tests without Qt/interpreter embedding; native detection is tested separately."""
import json
import sys
from pathlib import Path

source = Path(__file__).resolve().parents[1] / "crates/ui-egui/src/python/bootstrap.py"
events, origins, logs, removed = [], [], [], []
sequence = 0
namespace = {"_log": logs.append, "_watch": lambda uid: (uid or 42, sequence), "_unwatch": removed.append, "_event_origin": origins.append, "_events_json": lambda: json.dumps({"events": events[:], "pending": False})}
try:
	exec(compile(source.read_text(encoding="utf-8"), str(source), "exec"), namespace)
finally:
	sys.stdout, sys.stderr = sys.stdout.original, sys.stderr.original


def dispatch(changes, origin=(), document_id=42, kind="objectsChanged", truncated=False):
	global sequence
	sequence += 1
	events[:] = [{"type": kind, "sequence": sequence, "documentId": document_id, "origin": list(origin), "changes": changes, "truncated": truncated, "total": len(changes)}]
	namespace["_dispatch_events"]()
	events.clear()
	return


def change(key, name, old_name=None, kind="changed"):
	return {"id": key, "type": kind, "fields": ["geometry"], "before": {"name": old_name or name}, "after": {"name": name}}
	return


seen, all_seen, other_seen = [], [], []
one = namespace["subscribe"](seen.append, objects=["AREA", 7])
all_sub = namespace["subscribe"](all_seen.append, exclude=["IGNORE", 99])
other = namespace["subscribe"](other_seen.append, document_id=99)
dispatch([change(1, "AREA"), change(7, "id target"), change(99, "other"), change(5, "IGNORE")])
assert [c["id"] for c in seen[-1]["changes"]] == [1, 7]
assert [c["id"] for c in all_seen[-1]["changes"]] == [1, 7]
assert not other_seen
dispatch([change(2, "RENAMED", old_name="AREA")])
assert seen[-1]["changes"][0]["after"]["name"] == "RENAMED"
dispatch([change(3, "AREA")], origin=[one.id, all_sub.id])
assert len(seen) == len(all_seen) == 2
one.pause()
dispatch([change(3, "AREA")])
assert len(seen) == 2
one.resume()
one.update(objects=["NEW"], events="deleted")
dispatch([change(4, "NEW"), change(5, "NEW", kind="deleted")])
assert [c["id"] for c in seen[-1]["changes"]] == [5]
assert one.unsubscribe() is True and one.unsubscribe() is False and one.closed
try:
	one.resume()
	raise AssertionError("closed subscription resumed")
except RuntimeError:
	pass
broken = namespace["subscribe"](lambda event: 1 / 0)
dispatch([change(4, "ANY")])
assert broken.enabled is False and "ZeroDivisionError" in broken.last_error
assert "Subscription" in logs[-1] and origins[-1] == []
assert all_seen[-1]["changes"][0]["id"] == 4
broken.unsubscribe()


def mutate(event):
	event["changes"][0]["id"] = -100
	return


mutator = namespace["subscribe"](mutate)
isolated = []
victim = namespace["subscribe"](isolated.append)
dispatch([change(6, "AREA")])
assert isolated[-1]["changes"][0]["id"] == 6
mutator.unsubscribe()
dispatch([], kind="resync")
assert isolated[-1]["type"] == "resync"
dispatch([], kind="documentClosed")
assert all_sub.closed and victim.closed and not other.closed
other.unsubscribe()
assert not namespace["subscriptions"]()
for invalid in [True, -1, 0, 2**64, "", [object()]]:
	try:
		namespace["subscribe"](seen.append, objects=invalid)
		raise AssertionError(f"accepted invalid selector {invalid}")
	except ValueError:
		pass
with namespace["subscribe"](seen.append, objects=[]) as empty:
	dispatch([change(5, "anything")])
	assert empty.enabled
assert empty.closed

# Registering during delivery starts after observations already in the queue.
late_seen = []
late = []
def register_late(event):
	late.append(namespace["subscribe"](late_seen.append))
	return

first = namespace["subscribe"](register_late)
dispatch([change(8, "NEW")])
assert not late_seen
first.unsubscribe()
dispatch([change(8, "NEW")])
assert len(late_seen) == 1
late[0].pause()
dispatch([], kind="documentClosed")
assert late[0].closed

# An explicit truncation is delivered even when no returned change matches.
partial_seen = []
partial = namespace["subscribe"](partial_seen.append, objects=[100000])
dispatch([change(1, "other")], truncated=True)
assert partial_seen[-1]["truncated"] and not partial_seen[-1]["changes"]
partial.unsubscribe()
print("PASS selectors, exclusions, rename, kinds, documents, pause/resume/update, unsubscribe, causal suppression, errors, payload isolation, close, resync, validation")
