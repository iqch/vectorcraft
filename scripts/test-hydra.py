"""Native Hydra integration: original fixture, isolated app/profile/loopback port."""
import base64, hashlib, json, math, os, socket, subprocess, sys, time
from pathlib import Path

root = Path(__file__).resolve().parents[1]
work = root / "target/hydra-work/smoke"
work.mkdir(parents=True, exist_ok=True)
scene = work / "scene.usda"
source = '''#usda 1.0
(
    startTimeCode = 1
    endTimeCode = 24
    upAxis = "Y"
)
def Cube "Cube" {
    double size = 2
    color3f[] primvars:displayColor = [(0.8, 0.1, 0.05)]
    float[] primvars:displayOpacity = [0.5]
    double3 xformOp:translate.timeSamples = { 1: (0,0,0), 24: (2,0,0) }
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
def Camera "Camera" {
    double3 xformOp:translate = (0,0,8)
    uniform token[] xformOpOrder = ["xformOp:translate"]
    float focalLength = 50
}
'''
scene.write_text(source, encoding="utf-8")
(work / "userSetup.py").write_text("# Isolated Hydra smoke startup\n", encoding="utf-8")
env = os.environ.copy()
env.update(VECTORCRAFT_SCRIPTS_DIR=str(work), VECTORCRAFT_CONFIG_DIR=str(work/("profile"+os.environ.get("VC_HYDRA_PROFILE_SUFFIX",""))), VECTORCRAFT_NO_PREFS="1")
env.pop("PYTHON_PATH", None)
listener = socket.socket()
listener.bind(("127.0.0.1",0))
port = listener.getsockname()[1]
listener.close()
exe = Path(sys.argv[1]) if len(sys.argv)>1 else root/"target/release/vectorcraft.exe"
output = (work/"app.log").open("wb")
startup = subprocess.STARTUPINFO()
startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
startup.wShowWindow = 4
process = subprocess.Popen([str(exe),"--control",str(port)],env=env,stdout=output,stderr=output,startupinfo=startup)
connection = None

def request(method, params=None):
	connection.sendall((json.dumps({"id":1,"method":method,"params":params or {}})+"\n").encode())
	response = json.loads(stream.readline())
	if not response.get("ok"):
		raise RuntimeError(response)
	return response["result"]
	return

def execute(command, params=None):
	return request("engine.execute", {"command":command,"params":params or {}})
	return

def wait_render(success=True):
	deadline = time.monotonic()+90
	while time.monotonic()<deadline:
		status = execute("hydra.status")
		if not status["running"] and not status.get("pending"):
			if success:
				assert "complete" in status["message"], status
			return status
			return
		time.sleep(.1)
	raise RuntimeError("Hydra job exceeded smoke deadline")
	return

def pixels(name):
	data = execute("document.rasterRegion", {"name":"HydraTest","width":320,"height":240})
	data = base64.b64decode(data["dataBase64"])
	(work / (name+".png")).write_bytes(data)
	return hashlib.sha256(data).hexdigest()
	return

try:
	deadline=time.monotonic()+90
	while time.monotonic()<deadline:
		try:
			connection=socket.create_connection(("127.0.0.1",port),timeout=1)
			connection.settimeout(60)
			break
		except OSError:
			time.sleep(.2)
	if connection is None:
		raise RuntimeError("VectorCraft did not start")
	stream=connection.makefile("rb")
	execute("file.new", {"width":700,"height":520})
	created=execute("hydra.new", {"scene":str(scene),"spec":{"width":320,"height":240}})
	id=created["id"]
	execute("object.setProps", {"id":id,"name":"HydraTest"})
	status=wait_render()
	assert "/Camera" in status["sceneInfo"]["cameras"], status
	assert any(p["id"]=="HdStormRendererPlugin" for p in status["sceneInfo"]["renderers"])
	assert status["sceneInfo"]["startFrame"]==1 and status["sceneInfo"]["endFrame"]==24
	assert execute("hydra.info", {"id":id})["stale"] is False
	initial=pixels("free-view")
	from PySide6.QtGui import QImage
	image=QImage(str(work/"free-view.png")).convertToFormat(QImage.Format.Format_RGBA8888)
	assert (image.width(),image.height())==(320,240)
	alpha=bytes(image.constBits())[3::4]
	assert 0 in alpha and any(0<a<255 for a in alpha),sorted(set(alpha))
	request("ui.render", {"path":str(work/"white-composite.png")})
	composite=QImage(str(work/"white-composite.png"))
	src=image.pixelColor(160,120)
	dst=composite.pixelColor(256,192)
	assert 0<src.alpha()<255 and dst.alpha()==255
	assert dst.green()>src.green() and dst.blue()>src.blue(),(src.getRgb(),dst.getRgb())
	print("PASS create/free view/delegate discovery", flush=True)
	pid=status["sceneInfo"]["workerPid"]
	execute("hydra.set", {"id":id,"values":{"excludedPaths":["/Cube"]}})
	execute("hydra.render", {"id":id})
	status=wait_render()
	assert status["sceneInfo"]["workerPid"]==pid and status["sceneInfo"]["engineGeneration"]==1
	pixels("hidden-branch")
	hidden=QImage(str(work/"hidden-branch.png")).convertToFormat(QImage.Format.Format_RGBA8888)
	assert not any(bytes(hidden.constBits())[3::4])
	execute("hydra.set", {"id":id,"values":{"excludedPaths":[]}})
	execute("hydra.render", {"id":id})
	wait_render()
	assert pixels("restored-branch")==initial
	starts=[]
	started=execute("hydra.status")["rendersStarted"]
	began=time.monotonic()
	for step in range(35):
		execute("hydra.preview", {"id":id,"values":{"yaw":-100+step*5,"roll":20,"zoom":1.3}})
		state=execute("hydra.status")
		if state["rendersStarted"]>started and (not starts or state["lastLiveStart"]!=starts[-1]):
			starts.append(state["lastLiveStart"])
		time.sleep(.02)
	status=wait_render()
	assert len(starts)>1,starts
	assert all(b-a>=.249 for a,b in zip(starts,starts[1:])),starts
	assert execute("hydra.info", {"id":id})["spec"]["yaw"]==70
	assert status["sceneInfo"]["workerPid"]==pid and status["sceneInfo"]["sceneGeneration"]==1
	(work/"live-rate.json").write_text(json.dumps({"starts":starts,"elapsed":time.monotonic()-began,"status":status},indent=2))
	print("PASS in-process visibility and coalesced live updates <=4Hz:",len(starts),"frames",flush=True)
	execute("hydra.set", {"id":id,"values":{"roll":0,"zoom":1,"yaw":45}})
	execute("hydra.set", {"id":id,"values":{"camera":"/Camera","frame":1}})
	execute("hydra.render", {"id":id})
	wait_render()
	camera=pixels("camera-frame1")
	assert camera!=initial
	execute("hydra.set", {"id":id,"values":{"frame":24}})
	execute("hydra.render", {"id":id})
	wait_render()
	animated=pixels("camera-frame24")
	assert animated!=camera
	print("PASS USD camera / animation frame", flush=True)
	scene.write_text(source.replace("(0.8, 0.1, 0.05)","(0.05, 0.6, 0.2)"),encoding="utf-8")
	execute("hydra.reload", {"id":id})
	wait_render()
	reloaded=pixels("reloaded")
	assert reloaded!=animated
	for values in [{"renderer":"MissingDelegate"},{"renderer":"HdStormRendererPlugin","scene":str(work/"missing.usda")}]:
		execute("hydra.set", {"id":id,"values":values})
		execute("hydra.render", {"id":id})
		status=wait_render(False)
		assert "complete" not in status["message"],status
		assert pixels("retained")==reloaded
	print("PASS scene reload / missing delegate or scene retains cache", flush=True)
	execute("hydra.set", {"id":id,"values":{"scene":str(scene),"renderer":"HdStormRendererPlugin","width":4096,"height":4096}})
	execute("hydra.render", {"id":id})
	execute("hydra.cancel")
	status=wait_render(False)
	assert "cancelled" in status["message"].lower(),status
	assert pixels("cancelled")==reloaded
	execute("hydra.set", {"id":id,"values":{"width":2048,"height":1536}})
	execute("hydra.render", {"id":id})
	execute("hydra.set", {"id":id,"values":{"yaw":75}})
	status=wait_render(False)
	assert "discarded" in status["message"].lower(),status
	assert pixels("stale-discarded")==reloaded
	print("PASS cancellation / stale worker result discarded", flush=True)
	execute("hydra.set", {"id":id,"values":{"scene":str(scene),"renderer":"HdStormRendererPlugin","camera":"","frame":1,"yaw":100,"width":320,"height":240}})
	execute("hydra.render", {"id":id})
	wait_render()
	orbit=pixels("orbit")
	assert orbit!=initial
	request("app.save", {"path":str(work/"hydra.vectorcraft"),"wait":True})
	execute("file.close")
	request("app.open", {"path":str(work/"hydra.vectorcraft")})
	deadline=time.monotonic()+30
	while time.monotonic()<deadline:
		try:
			execute("hydra.info", {"id":id})
			break
		except RuntimeError:
			time.sleep(.1)
	else:
		raise RuntimeError("Saved Hydra document did not open")
	assert execute("hydra.info", {"id":id})["spec"]["yaw"]==100
	assert execute("hydra.info", {"id":id})["stale"] is False
	assert pixels("reopened")==orbit
	print("PASS free orbit / native save and reopen", flush=True)
	execute("select.set", {"ids":[id]})
	execute("hydra.panel")
	request("ui.resize", {"width":1600,"height":1000})
	time.sleep(.35)
	request("ui.screenshot", {"path":str(work/"app.png")})
	request("ui.render", {"path":str(work/"document.png")})
	if os.environ.get("VC_HYDRA_UI_PROBE")=="1":
		(work/"ui-ready.json").write_text(json.dumps({"port":port,"pid":process.pid,"id":id}))
		deadline=time.monotonic()+240
		while time.monotonic()<deadline and not (work/"ui-finish").exists():
			if (work/"ui-actions.json").exists():
				actions=json.loads((work/"ui-actions.json").read_text())
				(work/"ui-actions.json").unlink()
				results=[request(a["method"],a.get("params")) for a in actions]
				(work/"ui-results.json").write_text(json.dumps(results,indent=2))
			time.sleep(.05)
		(work/"ui-ready.json").unlink(missing_ok=True)
		(work/"ui-finish").unlink(missing_ok=True)
	quit_result=request("app.quit")
	if isinstance(quit_result,dict) and quit_result.get("pending")=="saveChanges":
		request("ui.dialog.set", {"field":"discard","value":True})
		request("ui.dialog.confirm")
	assert process.wait(timeout=20)==0
	print("PASS clean exit; screenshots and RGBA PNGs saved", flush=True)
finally:
	if connection:
		connection.close()
	if process.poll() is None:
		process.terminate()
		process.wait(timeout=10)
	output.close()
