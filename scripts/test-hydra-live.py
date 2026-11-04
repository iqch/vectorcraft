"""Persistent native scene: camera, visibility, renderer settings and explicit reload."""
import json, os, subprocess, time
from pathlib import Path

root=Path(__file__).resolve().parents[1]
work=root/"target/hydra-work/live-test"
work.mkdir(parents=True,exist_ok=True)
sdk=Path(os.environ.get("VECTORCRAFT_HYDRA_SDK","C:/Program Files/Side Effects Software/Houdini 22.0.368"))
env=os.environ.copy()
env["PATH"]=str(sdk/"bin")+os.pathsep+env["PATH"]
env["PXR_PLUGINPATH_NAME"]=str(sdk/"bin/usd_plugins")
source='''#usda 1.0
def Xform "World" {
    def Xform "Left" {
        double3 xformOp:translate = (-1.5,0,0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        def Cube "Cube" {
            double size = 2
            color3f[] primvars:displayColor = [(0.8,0.1,0.05)]
        }
    }
    def Xform "Right" {
        double3 xformOp:translate = (1.5,0,0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        def Cube "Cube" {
            double size = 1.5
        }
    }
}
'''
scene=work/"scene.usda"
scene.write_text(source,encoding="utf-8")
for name in ["request.json","request.tmp","response.json","response.tmp","pixels.rgba"]:
	(work/name).unlink(missing_ok=True)
log=(work/"worker.log").open("wb")
process=subprocess.Popen([str(root/"target/release/hydra-render.exe"),"--serve",str(work),str(os.getpid())],env=env,stdout=log,stderr=log,creationflags=subprocess.CREATE_NO_WINDOW)
base={"operation":"render","scene":str(scene),"width":192,"height":128,"renderer":"HdStormRendererPlugin","reload":False,"frameScene":False,"distance":12,"yaw":10,"pitch":15}

def request(values=None):
	(work/"response.json").unlink(missing_ok=True)
	(work/"request.tmp").write_text(json.dumps(base|(values or {})),encoding="utf-8")
	(work/"request.tmp").replace(work/"request.json")
	deadline=time.monotonic()+45
	while not (work/"response.json").exists():
		assert process.poll() is None, (process.returncode,(work/"worker.log").read_text(errors="replace"))
		assert time.monotonic()<deadline,"Native live response timed out"
		time.sleep(.01)
	info=json.loads((work/"response.json").read_text())
	assert info["ok"],info
	data=(work/"pixels.rgba").read_bytes()
	return info,data
	return

try:
	first,full=request()
	assert any(p["path"]=="/World/Left/Cube" for p in first["tree"])
	assert first["sceneGeneration"]==first["engineGeneration"]==1
	for values in [{"yaw":30},{"roll":75},{"zoom":2},{"pitch":90},{"pitch":-90},{"fov":179.9},{"drawMode":"wireframe","complexity":1.5}]:
		info,data=request(values)
		assert info["workerPid"]==first["workerPid"] and info["sceneGeneration"]==info["engineGeneration"]==1,info
		if "pitch" not in values and "fov" not in values:
			assert data!=full,values
	info,one=request({"excludedPaths":["/World/Left"]})
	assert info["engineGeneration"]==1
	print("Visibility pixels:",sum(a>0 for a in full[3::4]),sum(a>0 for a in one[3::4]),flush=True)
	(work/"full.rgba").write_bytes(full)
	(work/"one.rgba").write_bytes(one)
	assert sum(a>0 for a in one[3::4])<sum(a>0 for a in full[3::4])
	info,none=request({"excludedPaths":["/World"]})
	assert not any(none[3::4])
	info,restored=request()
	assert restored==full and info["sceneGeneration"]==1 and info["engineGeneration"]==1
	assert scene.read_text(encoding="utf-8")==source
	scene.write_text(source.replace("(0.8,0.1,0.05)","(0.1,0.8,0.2)"),encoding="utf-8")
	info,cached=request()
	assert cached==full and info["sceneGeneration"]==1
	info,reloaded=request({"reload":True})
	assert reloaded!=full and info["sceneGeneration"]==2
	print("PASS persistent process/stage/engine, camera pole/roll/zoom/FOV, modes, USD session visibility + restore, explicit reload",flush=True)
	print("Delegate settings:",json.dumps(info["rendererSettings"],ensure_ascii=False),flush=True)
	(work/"result.json").write_text(json.dumps({"first":first,"last":info},indent=2),encoding="utf-8")
finally:
	if process.poll() is None:
		process.terminate()
		process.wait(timeout=10)
	log.close()
