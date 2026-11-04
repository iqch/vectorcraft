"""Real Storm readback regression: transparency must preserve straight RGB brightness."""
import json, os, subprocess
from pathlib import Path

root=Path(__file__).resolve().parents[1]
work=root/"target/hydra-work/alpha-test"
work.mkdir(parents=True,exist_ok=True)
sdk=Path(os.environ.get("VECTORCRAFT_HYDRA_SDK","C:/Program Files/Side Effects Software/Houdini 22.0.368"))
helper=Path(os.environ.get("VECTORCRAFT_HYDRA_HELPER",str(root/"target/release/hydra-render.exe")))
env=os.environ.copy()
env["PATH"]=str(sdk/"bin")+os.pathsep+env["PATH"]
env["PXR_PLUGINPATH_NAME"]=str(sdk/"bin/usd_plugins")
source='''#usda 1.0
def Cube "Cube" {
    double size = 2
    color3f[] primvars:displayColor = [(0.8, 0.1, 0.05)]
    float[] primvars:displayOpacity = [OPACITY]
}
'''
results=[]
for name,opacity in [("opaque",1),("half",0.5)]:
	stage=work/(name+".usda")
	stage.write_text(source.replace("OPACITY",str(opacity)),encoding="utf-8")
	request={"scene":str(stage),"width":320,"height":240,"frameScene":True,"renderer":"HdStormRendererPlugin"}
	input_path=work/(name+".json")
	response=work/(name+"-out.json")
	pixels=work/(name+".rgba")
	input_path.write_text(json.dumps(request),encoding="utf-8")
	process=subprocess.run([str(helper),str(input_path),str(response),str(pixels)],env=env,capture_output=True,timeout=90)
	info=json.loads(response.read_text(encoding="utf-8"))
	assert process.returncode==0 and info["ok"],(info,process.stderr)
	data=pixels.read_bytes()
	assert len(data)==320*240*4 and 0 in data[3::4]
	center=(120*320+160)*4
	results.append(list(data[center:center+4]))
assert results[0][3]==255 and 126<=results[1][3]<=129,results
assert all(abs(a-b)<=2 for a,b in zip(results[0][:3],results[1][:3])),results
print("PASS native Storm straight RGBA brightness:",results)
