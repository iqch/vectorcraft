"""Native interpreter/engine subscription smoke without network or extra event loops."""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

root = Path(__file__).resolve().parents[1]
fixture = root / "target/subscriptions-work/smoke"
fixture.mkdir(parents=True, exist_ok=True)
result_path = fixture / "result.json"
result_path.unlink(missing_ok=True)
(fixture / "userSetup.py").write_text('''import json, os, traceback
from pathlib import Path
result_path = Path(os.environ["VC_SUBSCRIPTIONS_RESULT"])
result_path.write_text(json.dumps({"status":"started"}), encoding="utf-8")
import vectorcraft as vc
seen, all_seen, reactive_seen = [], [], []

def reactive(event):
	if event["type"] == "objectsChanged":
		reactive_seen.append(event)
		vc.execute("object.move", {"ids":[target], "dx":1, "dy":0})
	return

def move_ignored():
	vc.execute("object.move", {"ids":[ignored],"dx":2,"dy":0})
	return

def move_target():
	vc.execute("object.move", {"ids":[target],"dx":3,"dy":0})
	return

def verify():
	try:
		assert seen and all_seen and len(reactive_seen) == 1, (len(seen),len(all_seen),len(reactive_seen))
		assert all(c["id"] == target for event in all_seen for c in event.get("changes", []))
		assert any("geometry" in c["fields"] for event in seen for c in event.get("changes", []))
		for handle in handles:
			handle.unsubscribe()
		assert not vc.subscriptions()
		vc.execute("file.close")
		result_path.write_text(json.dumps({"status":"passed","selectedEvents":len(seen),"allEvents":len(all_seen),"reactiveEvents":len(reactive_seen),"deferred":os.environ.get("VC_SUBSCRIPTIONS_DEFERRED") == "1"}), encoding="utf-8")
		vc.log("SUBSCRIPTIONS_PASS")
	except Exception:
		result_path.write_text(json.dumps({"status":"failed","error":traceback.format_exc()}), encoding="utf-8")
	return

try:
	vc.execute("file.new", {"width":100,"height":100})
	target = vc.execute("shape.rectangle", {"x":10,"y":10,"width":20,"height":20})["id"]
	vc.execute("object.setProps", {"ids":[target],"name":"WATCHED"})
	ignored = vc.execute("shape.rectangle", {"x":40,"y":10,"width":20,"height":20})["id"]
	vc.execute("object.setProps", {"ids":[ignored],"name":"IGNORE"})
	handles = [vc.subscribe(seen.append, objects=["WATCHED"]), vc.subscribe(all_seen.append, exclude=["IGNORE"]), vc.subscribe(reactive, objects=[target])]
	if os.environ.get("VC_SUBSCRIPTIONS_DEFERRED") == "1":
		from PySide6.QtCore import QTimer
		qt_app = vc.qt_application()
		QTimer.singleShot(50, vc.qt_callback(move_ignored))
		QTimer.singleShot(150, vc.qt_callback(move_target))
		QTimer.singleShot(600, vc.qt_callback(verify))
	else:
		move_ignored()
		vc._dispatch_events()
		assert not seen and not all_seen and not reactive_seen
		move_target()
		vc._dispatch_events()
		vc._dispatch_events()
		verify()
except Exception:
	result_path.write_text(json.dumps({"status":"failed","error":traceback.format_exc()}), encoding="utf-8")
''', encoding="utf-8")
environment = os.environ.copy()
environment.update(VECTORCRAFT_SCRIPTS_DIR=str(fixture), VECTORCRAFT_CONFIG_DIR=str(fixture / "profile"), VECTORCRAFT_NO_PREFS="1", VC_SUBSCRIPTIONS_RESULT=str(result_path))
environment.setdefault("VC_SUBSCRIPTIONS_DEFERRED", "1")
environment.pop("PYTHON_PATH", None)
exe = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "target/release/vectorcraft.exe"
startup = subprocess.STARTUPINFO()
startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
startup.wShowWindow = 4
with (fixture / "process.log").open("wb") as output:
	process = subprocess.Popen([str(exe)], env=environment, stdout=output, stderr=output, startupinfo=startup)
	try:
		deadline = time.monotonic() + 60
		while time.monotonic() < deadline:
			if result_path.exists():
				try:
					result = json.loads(result_path.read_text(encoding="utf-8"))
				except json.JSONDecodeError:
					time.sleep(.05)
					continue
				if result["status"] != "started":
					assert result["status"] == "passed", result
					print("PASS native selectors/exclusions, callback mutation, causal loop suppression and unsubscribe", result)
					break
			if process.poll() is not None:
				raise RuntimeError("App exited before native test result")
			time.sleep(.1)
		else:
			raise RuntimeError("Native startup result timed out")
	finally:
		# Only the isolated test instance; no normal-exit assertion for this smoke.
		if process.poll() is None:
			process.terminate()
			process.wait(timeout=10)
