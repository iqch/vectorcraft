"""Native integration smoke, isolated profile/port/startup; run after automation-work."""
import json, os, socket, subprocess, sys, time
from pathlib import Path

root = Path(__file__).resolve().parents[1]
fixture = root / "target/automation-work/smoke"
fixture.mkdir(parents=True, exist_ok=True)
(fixture / "userSetup.py").write_text('''import base64, os
import vectorcraft as vc
from PySide6.QtCore import QTimer
from PySide6.QtGui import QImage, QColor
from PySide6.QtWidgets import QWidget, QLabel, QVBoxLayout
app = vc.qt_application()
window = QWidget()
window.setWindowTitle("VectorCraft automation integration")
window.resize(440, 160)
QVBoxLayout(window).addWidget(QLabel("Synchronous Python / Qt / RGBA PNG"))
window.show()
def check():
	vc.log("SYNC_ENTER")
	vc.execute("file.new", {"width":100,"height":80})
	vc.log("SYNC_NEW_DOC")
	vc.execute("shape.rectangle", {"x":10,"y":10,"width":60,"height":20})
	vc.execute("object.setProps", {"name":"AREA"})
	png = vc.rasterize_region("AREA", 73, 31, exclude=True)
	vc.log("SYNC_RENDERED")
	image = vc.png_to_qimage(png)
	assert (image.width(), image.height()) == (73,31)
	assert image.pixelColor(36,15).alpha() == 0
	png = vc.rasterize_region("AREA", 73, 31)
	image = vc.png_to_qimage(png)
	assert image.pixelColor(36,15).alpha() > 0
	image.fill(QColor(40,100,200,95))
	png = vc.qimage_to_png(image)
	assert vc.png_to_qimage(png).pixelColor(0,0).getRgb() == (40,100,200,95)
	placed = vc.execute("file.place", {"name":"test.png", "dataBase64":base64.b64encode(png).decode(), "link":False})
	image_id = placed["ids"][0]
	replacement = QImage(19,43,QImage.Format.Format_RGBA8888)
	replacement.fill(QColor(200,50,20,111))
	vc.replace_raster(image_id, vc.qimage_to_png(replacement))
	vc.set_metadata({"pipeline":{"task":42,"values":[True,None,"Привет"]}})
	assert vc.get_metadata()["pipeline"]["task"] == 42
	vc.update_metadata({"extra":5})
	assert vc.get_metadata()["extra"] == 5
	completed = []
	vc.run_steps("probe", [("first",lambda:completed.append(1)),("second",lambda:completed.append(2))])
	vc.run_steps("probe", [("first",lambda:completed.append(1)),("second",lambda:completed.append(2))])
	assert completed == [1,2]
	window.grab().save(os.path.join(os.environ["VC_SMOKE_DIR"],"qt.png"))
	vc.log("SYNC_PASS")
	return
def qt_check():
	assert vc.get_metadata()["pipeline"]["task"] == 42
	vc.log("QT_SYNC_PASS")
	return
async def async_check():
	assert (await vc.get_metadata_async())["pipeline"]["task"] == 42
	future = vc.execute_async("document.userMetadata", {"value":{"shouldNotRun":True}})
	future.cancel()
	vc.log("ASYNC_PASS")
	return
async def restart_control():
	import asyncio
	await vc.execute_async("automation.stop")
	await asyncio.sleep(.15)
	await vc.execute_async("automation.start", {"port":int(os.environ["VC_CONTROL_PORT"])})
	vc.log("RESTART_PASS")
	return
menu = vc.add_menu("Integration", before="Help")
menu.add_item("Run sync checks", check)
menu.add_item("Run async checks", async_check)
menu.add_item("Schedule Qt check", lambda: QTimer.singleShot(50, vc.qt_callback(qt_check)))
menu.add_item("Restart control", restart_control)
if os.environ.get("VC_SMOKE_STARTUP_PROBE") == "1":
	def startup_probe():
		check()
		vc.run(async_check())
		QTimer.singleShot(50, vc.qt_callback(qt_check))
		return
	QTimer.singleShot(200, vc.qt_callback(startup_probe))
''', encoding="utf-8")
environment = os.environ.copy()
environment.update(VECTORCRAFT_SCRIPTS_DIR=str(fixture), VECTORCRAFT_CONFIG_DIR=str(fixture/"profile"), VECTORCRAFT_NO_PREFS="1", VC_SMOKE_DIR=str(fixture))
environment.pop("PYTHON_PATH", None)
listener = socket.socket()
listener.bind(("127.0.0.1",0))
port = listener.getsockname()[1]
listener.close()
environment["VC_CONTROL_PORT"] = str(port)
exe = Path(sys.argv[1]) if len(sys.argv)>1 else root/"target/release/vectorcraft.exe"
output = (fixture/"process.log").open("wb")
startup = subprocess.STARTUPINFO()
startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
startup.wShowWindow = 4
process = subprocess.Popen([str(exe),"--control",str(port),"--automation-write-root",str(fixture),"--automation-read-root",str(fixture)],env=environment,stdout=output,stderr=output,startupinfo=startup)
connection = None
def request(method, params=None):
	transient = None
	channel, incoming = connection, stream
	if os.environ.get("VC_SMOKE_FRESH_CONNECTION") == "1":
		transient = socket.create_connection(("127.0.0.1",port),timeout=5)
		transient.settimeout(60)
		channel, incoming = transient, transient.makefile("rb")
	try:
		channel.sendall((json.dumps({"id":1,"method":method,"params":params or {}})+"\n").encode())
		response = json.loads(incoming.readline())
	finally:
		if transient:
			incoming.close()
			transient.close()
	if not response.get("ok"):
		raise RuntimeError(response)
	return response["result"]
	return
def execute(command, params=None):
	return request("engine.execute", {"command":command,"params":params or {}})
	return
try:
	deadline = time.monotonic()+90
	while time.monotonic()<deadline:
		try:
			connection = socket.create_connection(("127.0.0.1",port),timeout=1)
			connection.settimeout(60)
			break
		except OSError:
			time.sleep(.2)
	if connection is None:
		raise RuntimeError("App control startup timed out")
	stream = connection.makefile("rb")
	while time.monotonic()<deadline:
		menus = request("ui.menu.list")
		if isinstance(menus,dict):
			menus = menus.get("menus",menus.get("entries",[]))
		items = [m for m in menus if m["path"] == ["Integration"]]
		if len(items)==4:
			break
		time.sleep(.1)
	for label in ([] if os.environ.get("VC_SMOKE_STARTUP_PROBE") == "1" else ["Run sync checks","Run async checks","Schedule Qt check"]):
		item = next(m for m in items if m["label"]==label)
		execute(item["command"],item["params"])
	while time.monotonic()<deadline:
		info = execute("python.info")
		logs = "".join(info["logs"])
		if all(marker in logs for marker in ["SYNC_PASS","QT_SYNC_PASS","ASYNC_PASS"]):
			break
		time.sleep(.1)
	else:
		raise RuntimeError(logs)
	assert execute("automation.status")["port"] == port
	assert "shouldNotRun" not in execute("document.userMetadata")
	item = next(m for m in items if m["label"]=="Restart control")
	execute(item["command"],item["params"])
	stream.close()
	connection.close()
	time.sleep(.4)
	while time.monotonic()<deadline:
		try:
			connection = socket.create_connection(("127.0.0.1",port),timeout=1)
			connection.settimeout(30)
			stream = connection.makefile("rb")
			assert "RESTART_PASS" in "".join(execute("python.info")["logs"])
			break
		except (OSError, AssertionError):
			time.sleep(.1)
	else:
		raise RuntimeError("Live control restart failed")
	request("ui.resize",{"width":1600,"height":900})
	request("ui.screenshot",{"path":str(fixture/"app.png")})
	request("app.quit")
	request("ui.dialog.set",{"field":"discard","value":True})
	request("ui.dialog.confirm")
	assert process.wait(timeout=20)==0
	print("PASS: synchronous engine API, exact RGBA PNG, image replacement, JSON metadata/checkpoints, async cancellation, Qt signal callback, live endpoint status, normal exit")
finally:
	print(f"Process exit before cleanup: {process.poll()}", flush=True)
	if connection:
		connection.close()
	if process.poll() is None:
		process.terminate()
		process.wait(timeout=10)
	output.close()
