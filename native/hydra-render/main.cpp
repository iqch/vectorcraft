// MIT OR Apache-2.0. Native OpenUSD/Hydra worker; no Python or Qt API.
#define NOMINMAX
#include <windows.h>
#include <pxr/pxr.h>
#include <pxr/imaging/garch/glApi.h>
#include <pxr/usd/usd/stage.h>
#include <pxr/usd/usd/primRange.h>
#include <pxr/usd/usdGeom/camera.h>
#include <pxr/usd/usdGeom/bboxCache.h>
#include <pxr/usd/usdGeom/metrics.h>
#include <pxr/usd/usdGeom/imageable.h>
#include <pxr/usd/usd/editContext.h>
#include <pxr/usdImaging/usdImagingGL/engine.h>
#include <pxr/usdImaging/usdImagingGL/renderParams.h>
#include <pxr/imaging/glf/simpleLight.h>
#include <pxr/imaging/glf/simpleMaterial.h>
#include <pxr/base/gf/camera.h>
#include <pxr/base/gf/frustum.h>
#include <pxr/base/js/json.h>
#include <pxr/base/js/value.h>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>
#include <memory>

PXR_NAMESPACE_USING_DIRECTIVE
namespace fs = std::filesystem;

static const JsValue& field(const JsObject& o, const char* key) {
    static const JsValue empty;
    auto i = o.find(key); return i == o.end() ? empty : i->second;
}
static std::string text(const JsObject& o, const char* key, const std::string& def = "") {
    const auto& v = field(o,key); return v.IsString() ? v.GetString() : def;
}
static double number(const JsObject& o, const char* key, double def) {
    const auto& v = field(o,key);
    double n = v.IsInt() ? static_cast<double>(v.GetInt64()) : v.IsReal() ? v.GetReal() : def;
    if (!std::isfinite(n)) throw std::runtime_error(std::string(key) + " must be finite");
    return n;
}
static bool flag(const JsObject& o, const char* key, bool def) {
    const auto& v = field(o,key); return v.IsBool() ? v.GetBool() : def;
}
static GfVec3d vector3(const JsObject& o, const char* key, GfVec3d def) {
    const auto& v = field(o,key);
    if (!v.IsArray() || v.GetJsArray().size() != 3) return def;
    const auto& a = v.GetJsArray();
    for (size_t i=0;i<3;++i) {
        def[i] = a[i].IsInt() ? static_cast<double>(a[i].GetInt64()) : a[i].IsReal() ? a[i].GetReal() : def[i];
        if (!std::isfinite(def[i])) throw std::runtime_error("invalid target vector");
    }
    return def;
}
static JsValue array3(GfVec3d p) { return JsValue(JsArray{JsValue(p[0]),JsValue(p[1]),JsValue(p[2])}); }

struct Context {
    HWND window = nullptr; HDC dc = nullptr; HGLRC rc = nullptr;
    Context() {
        WNDCLASSW wc{}; wc.style = CS_OWNDC; wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr); wc.lpszClassName = L"VectorCraftHydraWorker";
        RegisterClassW(&wc);
        window = CreateWindowW(wc.lpszClassName,L"VectorCraft Hydra",WS_POPUP,0,0,32,32,nullptr,nullptr,wc.hInstance,nullptr);
        if (!window) throw std::runtime_error("cannot create OpenGL host window");
        dc = GetDC(window);
        PIXELFORMATDESCRIPTOR p{}; p.nSize=sizeof(p); p.nVersion=1;
        p.dwFlags=PFD_DRAW_TO_WINDOW|PFD_SUPPORT_OPENGL|PFD_DOUBLEBUFFER;
        p.iPixelType=PFD_TYPE_RGBA; p.cColorBits=32; p.cAlphaBits=8; p.cDepthBits=24;
        int pf=ChoosePixelFormat(dc,&p);
        if (!pf || !SetPixelFormat(dc,pf,&p)) throw std::runtime_error("no OpenGL pixel format");
        rc=wglCreateContext(dc);
        if (!rc || !wglMakeCurrent(dc,rc)) throw std::runtime_error("cannot activate OpenGL context");
        using CreateContext = HGLRC(WINAPI*)(HDC,HGLRC,const int*);
        auto create = reinterpret_cast<CreateContext>(wglGetProcAddress("wglCreateContextAttribsARB"));
        if (create) {
            const int attrs[]={0x2091,4,0x2092,5,0x9126,2,0};
            HGLRC modern=create(dc,nullptr,attrs);
            if (modern) { wglMakeCurrent(nullptr,nullptr); wglDeleteContext(rc); rc=modern; wglMakeCurrent(dc,rc); }
        }
        if (!GarchGLApiLoad()) throw std::runtime_error("cannot load OpenGL functions");
    }
    ~Context() { if (rc) { wglMakeCurrent(nullptr,nullptr); wglDeleteContext(rc); } if(dc) ReleaseDC(window,dc); if(window) DestroyWindow(window); }
};

static GfRange3d bounds(const UsdStageRefPtr& stage, UsdTimeCode time) {
    UsdGeomBBoxCache cache(time,TfTokenVector{UsdGeomTokens->default_,UsdGeomTokens->render,UsdGeomTokens->proxy},true);
    return cache.ComputeWorldBound(stage->GetPseudoRoot()).ComputeAlignedRange();
}

static JsObject sceneInfo(const UsdStageRefPtr& stage, double frame, const SdfPath& ignored=SdfPath()) {
    JsArray cameras, tree;
    bool truncated=false;
    for (const auto& prim : stage->Traverse()) {
        if(prim.GetPath()==ignored) continue;
        if (prim.IsA<UsdGeomCamera>()) cameras.emplace_back(prim.GetPath().GetString());
        if(tree.size()<20000) tree.emplace_back(JsObject{{"path",JsValue(prim.GetPath().GetString())},{"parent",JsValue(prim.GetPath().GetParentPath().GetString())},{"name",JsValue(prim.GetName().GetString())},{"type",JsValue(prim.GetTypeName().GetString())}});
        else truncated=true;
    }
    auto box=bounds(stage,UsdTimeCode(frame));
    JsObject out{{"cameras",JsValue(cameras)},{"tree",JsValue(tree)},{"treeTruncated",JsValue(truncated)},{"startFrame",JsValue(stage->GetStartTimeCode())},{"endFrame",JsValue(stage->GetEndTimeCode())},{"fps",JsValue(stage->GetTimeCodesPerSecond())},{"upAxis",JsValue(UsdGeomGetStageUpAxis(stage).GetString())}};
    if (!box.IsEmpty()) { out["center"]=array3(box.GetMidpoint()); out["radius"]=JsValue(std::max(0.001,box.GetSize().GetLength()*0.5)); }
    return out;
}

struct SceneRuntime {
    Context context;
    UsdStageRefPtr stage;
    std::unique_ptr<UsdImagingGLEngine> engine;
    std::string source, plugin;
    SdfPathVector excluded;
    JsObject metadata;
    int sceneGeneration=0,engineGeneration=0;
    SdfPath viewCamera;
};

static JsValue settingValue(const VtValue& value) {
    if(value.IsHolding<bool>()) return JsValue(value.UncheckedGet<bool>());
    if(value.IsHolding<int>()) return JsValue(value.UncheckedGet<int>());
    if(value.IsHolding<unsigned int>()) return JsValue(static_cast<int64_t>(value.UncheckedGet<unsigned int>()));
    if(value.IsHolding<long>()) return JsValue(static_cast<int64_t>(value.UncheckedGet<long>()));
    if(value.IsHolding<unsigned long>()) return JsValue(static_cast<int64_t>(value.UncheckedGet<unsigned long>()));
    if(value.IsHolding<long long>()) return JsValue(static_cast<int64_t>(value.UncheckedGet<long long>()));
    if(value.IsHolding<unsigned long long>() && value.UncheckedGet<unsigned long long>()<=LLONG_MAX) return JsValue(static_cast<int64_t>(value.UncheckedGet<unsigned long long>()));
    if(value.IsHolding<float>()) return JsValue(double(value.UncheckedGet<float>()));
    if(value.IsHolding<double>()) return JsValue(value.UncheckedGet<double>());
    if(value.IsHolding<TfToken>()) return JsValue(value.UncheckedGet<TfToken>().GetString());
    if(value.IsHolding<std::string>()) return JsValue(value.UncheckedGet<std::string>());
    return JsValue();
}

static JsArray rendererSettings(UsdImagingGLEngine& engine, const JsObject& request) {
    JsArray list;
    const auto& overrides=field(request,"rendererSettings");
    for(const auto& setting:engine.GetRendererSettingsList()) {
        auto current=engine.GetRendererSetting(setting.key);
        if(current.IsEmpty()) current=setting.defValue;
        JsValue input;
        if(overrides.IsObject()) input=field(overrides.GetJsObject(),setting.key.GetText());
        if(input.IsNull() && setting.key==TfToken("convergedSamplesPerPixel")) input=JsValue(static_cast<int>(number(request,"samples",64)));
        if(!input.IsNull()) {
            VtValue value;
            if(current.IsHolding<bool>() && input.IsBool()) value=VtValue(input.GetBool());
            else if(current.IsHolding<int>() && input.IsInt()) {
                auto n=input.GetInt64(); if(n<INT_MIN || n>INT_MAX) throw std::runtime_error("renderer integer setting is out of range");
                value=VtValue(static_cast<int>(n));
            } else if(input.IsInt() && current.IsHolding<unsigned int>() && input.GetInt64()>=0 && input.GetInt64()<=UINT_MAX) value=VtValue(static_cast<unsigned int>(input.GetInt64()));
            else if(input.IsInt() && current.IsHolding<long>() && input.GetInt64()>=LONG_MIN && input.GetInt64()<=LONG_MAX) value=VtValue(static_cast<long>(input.GetInt64()));
            else if(input.IsInt() && current.IsHolding<unsigned long>() && input.GetInt64()>=0 && input.GetInt64()<=ULONG_MAX) value=VtValue(static_cast<unsigned long>(input.GetInt64()));
            else if(input.IsInt() && current.IsHolding<long long>()) value=VtValue(static_cast<long long>(input.GetInt64()));
            else if(input.IsInt() && current.IsHolding<unsigned long long>() && input.GetInt64()>=0) value=VtValue(static_cast<unsigned long long>(input.GetInt64()));
            else if((input.IsReal() || input.IsInt()) && (current.IsHolding<float>() || current.IsHolding<double>())) {
                double n=input.IsInt()?double(input.GetInt64()):input.GetReal();
                if(!std::isfinite(n) || std::abs(n)>1e30) throw std::runtime_error("renderer setting must be finite");
                value=current.IsHolding<float>()?VtValue(static_cast<float>(n)):VtValue(n);
            } else if(input.IsString() && current.IsHolding<TfToken>()) value=VtValue(TfToken(input.GetString()));
            else if(input.IsString() && current.IsHolding<std::string>()) value=VtValue(input.GetString());
            else throw std::runtime_error("invalid type for renderer setting: "+setting.key.GetString());
            engine.SetRendererSetting(setting.key,value); current=value;
        } else if(!setting.defValue.IsEmpty() && current!=setting.defValue) {
            engine.SetRendererSetting(setting.key,setting.defValue); current=setting.defValue;
        }
        auto value=settingValue(current);
        list.emplace_back(JsObject{{"key",JsValue(setting.key.GetString())},{"label",JsValue(setting.name)},{"value",value},{"editable",JsValue(!value.IsNull())}});
    }
    return list;
}

static JsObject render(SceneRuntime& runtime, const JsObject& request, const fs::path& pixels) {
    std::string operation=text(request,"operation","render");
    JsArray plugins;
    for (const auto& id : UsdImagingGLEngine::GetRendererPlugins()) {
        plugins.emplace_back(JsObject{{"id",JsValue(id.GetString())},{"label",JsValue(UsdImagingGLEngine::GetRendererDisplayName(id))}});
    }
    if (operation=="renderers") return JsObject{{"renderers",JsValue(plugins)}};
    std::string source=text(request,"scene");
    const bool reload=flag(request,"reload",true);
    if(!runtime.stage || source!=runtime.source) {
        runtime.engine.reset(); runtime.stage=UsdStage::Open(source);
        if(!runtime.stage) throw std::runtime_error("cannot open USD stage: "+source);
        runtime.source=source; runtime.viewCamera=SdfPath(); ++runtime.sceneGeneration; runtime.metadata=sceneInfo(runtime.stage,number(request,"frame",1));
    } else if(reload) {
        runtime.engine.reset(); runtime.stage->Reload(); ++runtime.sceneGeneration; runtime.metadata=sceneInfo(runtime.stage,number(request,"frame",1),runtime.viewCamera);
    }
    const auto& stage=runtime.stage;
    double frame=number(request,"frame",stage->GetStartTimeCode());
    auto info=runtime.metadata; info["renderers"]=JsValue(plugins); info["scene"]=JsValue(source);
    const double wd=number(request,"width",1024), hd=number(request,"height",768);
    if (wd<1 || hd<1 || wd>16384 || hd>16384 || wd*hd>16777216 || std::floor(wd)!=wd || std::floor(hd)!=hd) throw std::runtime_error("invalid render dimensions (maximum 16 million pixels)");
    const unsigned width=static_cast<unsigned>(wd), height=static_cast<unsigned>(hd);
    std::string plugin=text(request,"renderer","HdStormRendererPlugin");
    bool found=false; for (const auto& id:UsdImagingGLEngine::GetRendererPlugins()) if(id.GetString()==plugin) found=true;
    if (!found) throw std::runtime_error("renderer is not installed: "+plugin);
    SdfPathVector excluded;
    const auto& paths=field(request,"excludedPaths");
    if(paths.IsArray()) {
        if(paths.GetJsArray().size()>4096) throw std::runtime_error("too many excluded paths");
        for(const auto& p:paths.GetJsArray()) {
            if(!p.IsString()) throw std::runtime_error("invalid excluded path");
            SdfPath path(p.GetString());
            if(!path.IsAbsolutePath() || !path.IsPrimPath()) throw std::runtime_error("excluded path must be an absolute prim path");
            excluded.push_back(path);
        }
    }
    if(runtime.excluded!=excluded || !runtime.engine) {
        // All visibility edits belong to the anonymous session layer, never the USD file.
        UsdEditContext edit(stage,stage->GetSessionLayer());
        for(const auto& path:runtime.excluded) {
            auto prim=stage->GetPrimAtPath(path);
            if(prim) { auto attr=prim.GetAttribute(UsdGeomTokens->visibility); if(attr) attr.Clear(); }
        }
        for(const auto& path:excluded) {
            auto prim=stage->GetPrimAtPath(path);
            if(prim) prim.CreateAttribute(UsdGeomTokens->visibility,SdfValueTypeNames->Token).Set(UsdGeomTokens->invisible);
        }
        runtime.excluded=excluded;
    }
    if(!runtime.engine || runtime.plugin!=plugin) {
        runtime.engine.reset();
        UsdImagingGLEngine::Parameters p; p.rendererPluginId=TfToken(plugin);
        runtime.engine=std::make_unique<UsdImagingGLEngine>(p); runtime.plugin=plugin; ++runtime.engineGeneration;
    }
    auto& engine=*runtime.engine;
    if (engine.GetCurrentRendererId()!=TfToken(plugin)) throw std::runtime_error("renderer could not be initialized: "+plugin);
    info["renderer"]=JsValue(plugin); info["rendererSettings"]=JsValue(rendererSettings(engine,request));
    info["workerPid"]=JsValue(static_cast<int>(GetCurrentProcessId())); info["sceneGeneration"]=JsValue(runtime.sceneGeneration); info["engineGeneration"]=JsValue(runtime.engineGeneration);
    if(operation=="inspect") return info;
    engine.SetRenderBufferSize(GfVec2i(width,height));
    engine.SetRenderViewport(GfVec4d(0,0,width,height));
    GfCamera camera;
    const std::string cameraPath=text(request,"camera");
    if (!cameraPath.empty()) {
        auto prim=stage->GetPrimAtPath(SdfPath(cameraPath));
        if(!prim || !prim.IsA<UsdGeomCamera>()) throw std::runtime_error("camera does not exist: "+cameraPath);
        camera=UsdGeomCamera(prim).GetCamera(UsdTimeCode(frame));
    } else {
        GfVec3d target=vector3(request,"target",GfVec3d(0));
        double distance=number(request,"distance",10);
        if (flag(request,"frameScene",true)) {
            auto box=bounds(stage,UsdTimeCode(frame));
            if(!box.IsEmpty()) { target=box.GetMidpoint(); distance=std::max(0.01,box.GetSize().GetLength()*1.5); }
        }
        distance/=std::clamp(number(request,"zoom",1),.01,100.0);
        if(distance<=0 || distance>1e14) throw std::runtime_error("invalid camera distance");
        double yaw=number(request,"yaw",45)*3.141592653589793/180.0;
        double pitch=std::clamp(number(request,"pitch",25),-90.0,90.0)*3.141592653589793/180.0;
        GfVec3d direction(std::sin(yaw)*std::cos(pitch),std::sin(pitch),std::cos(yaw)*std::cos(pitch));
        // Analytic tangent stays perpendicular at both poles, unlike a fixed world-up vector.
        GfVec3d up(-std::sin(yaw)*std::sin(pitch),std::cos(pitch),-std::cos(yaw)*std::sin(pitch));
        if(UsdGeomGetStageUpAxis(stage)==UsdGeomTokens->z) { direction=GfVec3d(direction[0],-direction[2],direction[1]); up=GfVec3d(up[0],-up[2],up[1]); }
        double roll=number(request,"roll",0)*3.141592653589793/180.0;
        up=up*std::cos(roll)-GfCross(direction,up)*std::sin(roll);
        camera.SetPerspectiveFromAspectRatioAndFieldOfView(double(width)/height,std::clamp(number(request,"fov",45),1.0,179.99),GfCamera::FOVVertical);
        camera.SetTransform(GfMatrix4d().SetLookAt(target+direction*distance,target,up).GetInverse());
        camera.SetClippingRange(GfRange1f(std::max(0.0001,distance*0.0001),std::max(1000.0,distance*1000.0)));
        info["resolvedTarget"]=array3(target); info["resolvedDistance"]=JsValue(distance);
    }
    const auto frustum=camera.GetFrustum();
    {
        // The viewport camera is a real USD camera in this stage's anonymous session layer.
        // Source cameras remain available, including their authored animation.
        UsdEditContext edit(stage,stage->GetSessionLayer());
        if(runtime.viewCamera.IsEmpty()) {
            std::string name="/__VectorCraftView_"+std::to_string(GetCurrentProcessId());
            while(stage->GetPrimAtPath(SdfPath(name))) name+="_";
            runtime.viewCamera=SdfPath(name);
        }
        UsdGeomCamera::Define(stage,runtime.viewCamera).SetFromCamera(camera,UsdTimeCode::Default());
    }
    engine.SetCameraState(frustum.ComputeViewMatrix(),frustum.ComputeProjectionMatrix());
    auto eye=camera.GetTransform().ExtractTranslation();
    GlfSimpleLight light; light.SetPosition(GfVec4f(eye[0],eye[1],eye[2],1));
    light.SetAmbient(GfVec4f(.2,.2,.2,1)); light.SetDiffuse(GfVec4f(.8,.8,.8,1));
    engine.SetLightingState(GlfSimpleLightVector{light},GlfSimpleMaterial(),GfVec4f(.1,.1,.1,1));
    GLuint fbo=0,texture=0;
    glGenFramebuffers(1,&fbo); glBindFramebuffer(GL_FRAMEBUFFER,fbo);
    glGenTextures(1,&texture); glBindTexture(GL_TEXTURE_2D,texture);
    glTexImage2D(GL_TEXTURE_2D,0,GL_RGBA32F,width,height,0,GL_RGBA,GL_FLOAT,nullptr);
    glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MIN_FILTER,GL_NEAREST); glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MAG_FILTER,GL_NEAREST);
    glFramebufferTexture2D(GL_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,texture,0);
    if(glCheckFramebufferStatus(GL_FRAMEBUFFER)!=GL_FRAMEBUFFER_COMPLETE) throw std::runtime_error("RGBA framebuffer is incomplete");
    // Presentation may only touch covered pixels. Reused GPU allocations are not zero-filled.
    glViewport(0,0,width,height); glDisable(GL_SCISSOR_TEST); glColorMask(GL_TRUE,GL_TRUE,GL_TRUE,GL_TRUE);
    glClearColor(0,0,0,0); glClear(GL_COLOR_BUFFER_BIT);
    engine.SetPresentationOutput(TfToken("OpenGL"),VtValue(static_cast<uint32_t>(fbo)));
    engine.SetEnablePresentation(true);
    UsdImagingGLRenderParams params;
    params.frame=UsdTimeCode(frame); params.clearColor=GfVec4f(0); params.enableLighting=flag(request,"lighting",true);
    params.showGuides=flag(request,"showGuides",false); params.showProxy=flag(request,"showProxy",true); params.showRender=flag(request,"showRender",true);
    params.enableSceneMaterials=flag(request,"sceneMaterials",true); params.enableSceneLights=flag(request,"sceneLights",true);
    params.complexity=static_cast<float>(std::clamp(number(request,"complexity",1),1.0,2.0));
    const std::string mode=text(request,"drawMode","smooth");
    if(mode=="points") params.drawMode=UsdImagingGLDrawMode::DRAW_POINTS;
    else if(mode=="wireframe") params.drawMode=UsdImagingGLDrawMode::DRAW_WIREFRAME;
    else if(mode=="wireOnSurface") params.drawMode=UsdImagingGLDrawMode::DRAW_WIREFRAME_ON_SURFACE;
    else if(mode=="flat") params.drawMode=UsdImagingGLDrawMode::DRAW_SHADED_FLAT;
    else if(mode=="geometry") params.drawMode=UsdImagingGLDrawMode::DRAW_GEOM_ONLY;
    else if(mode=="geometryFlat") params.drawMode=UsdImagingGLDrawMode::DRAW_GEOM_FLAT;
    else if(mode=="geometrySmooth") params.drawMode=UsdImagingGLDrawMode::DRAW_GEOM_SMOOTH;
    else if(mode!="smooth") throw std::runtime_error("unknown draw mode");
    const std::string cull=text(request,"cullStyle","none");
    if(cull=="back") params.cullStyle=UsdImagingGLCullStyle::CULL_STYLE_BACK;
    else if(cull=="front") params.cullStyle=UsdImagingGLCullStyle::CULL_STYLE_FRONT;
    else if(cull=="backUnlessDoubleSided") params.cullStyle=UsdImagingGLCullStyle::CULL_STYLE_BACK_UNLESS_DOUBLE_SIDED;
    params.highlight=false; params.colorCorrectionMode=TfToken("disabled");
    const unsigned iterations=static_cast<unsigned>(std::clamp(number(request,"iterations",256),1.0,4096.0));
    const auto start=std::chrono::steady_clock::now(); bool converged=false;
    for(unsigned i=0;i<iterations;++i) {
        engine.Render(stage->GetPseudoRoot(),params);
        if(engine.IsConverged()) { converged=true; break; }
        if(std::chrono::duration<double>(std::chrono::steady_clock::now()-start).count()>number(request,"timeout",60)) break;
        Sleep(1);
    }
    glBindFramebuffer(GL_FRAMEBUFFER,fbo); glReadBuffer(GL_COLOR_ATTACHMENT0); glFinish();
    std::vector<float> linear(static_cast<size_t>(width)*height*4);
    glReadPixels(0,0,width,height,GL_RGBA,GL_FLOAT,linear.data());
    if(glGetError()!=GL_NO_ERROR) throw std::runtime_error("OpenGL RGBA readback failed");
    std::vector<unsigned char> rgba(linear.size());
    auto byte=[](double v) { return static_cast<unsigned char>(std::lround(std::clamp(std::isfinite(v)?v:0.0,0.0,1.0)*255)); };
    for(unsigned y=0;y<height;++y) for(unsigned x=0;x<width;++x) {
        size_t src=(static_cast<size_t>(height-y-1)*width+x)*4, dst=(static_cast<size_t>(y)*width+x)*4;
        double a=std::clamp(double(linear[src+3]),0.0,1.0); rgba[dst+3]=byte(a);
        // UsdImagingGLEngine presentation supplies straight linear RGB (including Storm OIT).
        // Dividing by alpha here brightens translucent materials a second time.
        for(size_t c=0;c<3;++c) { double v=a>0?std::max(0.0,double(linear[src+c])):0; rgba[dst+c]=byte(v<=.0031308?12.92*v:1.055*std::pow(v,1.0/2.4)-.055); }
    }
    std::ofstream output(pixels,std::ios::binary); output.write(reinterpret_cast<const char*>(rgba.data()),rgba.size());
    if(!output) throw std::runtime_error("cannot write RGBA result");
    glDeleteTextures(1,&texture); glDeleteFramebuffers(1,&fbo);
    info["width"]=JsValue(static_cast<int>(width)); info["height"]=JsValue(static_cast<int>(height));
    info["converged"]=JsValue(converged); info["alphaMode"]=JsValue(std::string("straight"));
    return info;
}

int wmain(int argc,wchar_t** argv) {
    if(argc>=4 && std::wstring(argv[1])==L"--serve") {
        try {
            const fs::path folder(argv[2]);
            HANDLE parent=OpenProcess(SYNCHRONIZE,FALSE,static_cast<DWORD>(std::stoul(argv[3])));
            if(!parent) return 4;
            SceneRuntime runtime;
            const auto input=folder/L"request.json", response=folder/L"response.json", temp=folder/L"response.tmp", pixels=folder/L"pixels.rgba";
            while(WaitForSingleObject(parent,0)==WAIT_TIMEOUT) {
                if(!fs::exists(input)) { Sleep(10); continue; }
                JsObject result;
                const auto began=std::chrono::steady_clock::now();
                try {
                    std::ifstream stream(input,std::ios::binary); JsParseError error;
                    auto request=JsParseStream(stream,&error); stream.close(); fs::remove(input);
                    if(!request.IsObject()) throw std::runtime_error("invalid request JSON: "+error.reason);
                    result=render(runtime,request.GetJsObject(),pixels); result["ok"]=JsValue(true);
                } catch(const std::exception& e) {
                    runtime.engine.reset();
                    result={{"ok",JsValue(false)},{"error",JsValue(std::string(e.what()))}};
                    std::error_code ignored; fs::remove(input,ignored);
                }
                result["elapsedMs"]=JsValue(std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-began).count());
                { std::ofstream out(temp,std::ios::binary); JsWriteToStream(JsValue(result),out); if(!out) throw std::runtime_error("cannot write response"); }
                fs::rename(temp,response);
            }
            CloseHandle(parent); return 0;
        } catch(const std::exception& e) { std::cerr<<e.what()<<"\n"; return 4; }
    }
    if(argc<3) { std::cerr<<"hydra-render request.json response.json [pixels.rgba]\n"; return 2; }
    JsObject result; int status=0;
    try {
        std::ifstream input(fs::path(argv[1]),std::ios::binary);
        if(!input) throw std::runtime_error("cannot open request");
        JsParseError error; auto request=JsParseStream(input,&error);
        if(!request.IsObject()) throw std::runtime_error("invalid request JSON: "+error.reason);
        SceneRuntime runtime;
        result=render(runtime,request.GetJsObject(),argc>3?fs::path(argv[3]):fs::path());
        result["ok"]=JsValue(true);
    } catch(const std::exception& e) { result={{"ok",JsValue(false)},{"error",JsValue(std::string(e.what()))}}; status=1; }
    try { std::ofstream out(fs::path(argv[2]),std::ios::binary); JsWriteToStream(JsValue(result),out); if(!out) return 3; } catch(...) { return 3; }
    return status;
}
