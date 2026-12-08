//! Direct browser WebGPU bridge: a flat JS handle table (`u32` ids, `0` = none)
//! exposed through a compact `inline_js` module so `wasm32` builds need neither
//! `wgpu` nor `web-sys` WebGPU bindings.

use wasm_bindgen::prelude::*;

/// `GPUBufferUsage` bitflags (WebGPU spec).
pub(crate) mod buffer_usage {
    pub(crate) const MAP_READ: u32 = 0x0001;
    pub(crate) const COPY_SRC: u32 = 0x0004;
    pub(crate) const COPY_DST: u32 = 0x0008;
    pub(crate) const INDEX: u32 = 0x0010;
    pub(crate) const VERTEX: u32 = 0x0020;
    pub(crate) const UNIFORM: u32 = 0x0040;
    pub(crate) const STORAGE: u32 = 0x0080;
}

/// `GPUTextureUsage` bitflags (WebGPU spec).
pub(crate) mod texture_usage {
    pub(crate) const COPY_SRC: u32 = 0x01;
    pub(crate) const COPY_DST: u32 = 0x02;
    pub(crate) const TEXTURE_BINDING: u32 = 0x04;
    pub(crate) const STORAGE_BINDING: u32 = 0x08;
    pub(crate) const RENDER_ATTACHMENT: u32 = 0x10;
}

/// `GPUShaderStage` bitflags (WebGPU spec).
pub(crate) mod shader_stage {
    pub(crate) const VERTEX: u32 = 0x1;
    pub(crate) const FRAGMENT: u32 = 0x2;
    pub(crate) const COMPUTE: u32 = 0x4;
}

/// Bind group layout entry kinds encoded for [`create_bind_group_layout`].
pub(crate) mod bgl_kind {
    pub(crate) const UNIFORM: u32 = 0;
    pub(crate) const READ_ONLY_STORAGE: u32 = 1;
    pub(crate) const UNIFORM_DYNAMIC_INDEX: u32 = 2;
    pub(crate) const SAMPLER_FILTERING: u32 = 3;
    pub(crate) const SAMPLER_NON_FILTERING: u32 = 4;
    pub(crate) const TEXTURE_FLOAT: u32 = 5;
    pub(crate) const TEXTURE_UNFILTERABLE_FLOAT: u32 = 6;
    pub(crate) const STORAGE_TEXTURE_RGBA8_WRITE: u32 = 7;
}

/// Command stream opcodes encoded for [`exec_cmds`] and [`record_bundle`].
pub(crate) mod cmd {
    pub(crate) const SET_PIPELINE: u32 = 0;
    pub(crate) const SET_BIND_GROUP: u32 = 1;
    pub(crate) const SET_BIND_GROUP_DYNAMIC: u32 = 2;
    pub(crate) const SET_VERTEX_BUFFER: u32 = 3;
    pub(crate) const SET_INDEX_BUFFER: u32 = 4;
    pub(crate) const DRAW_INDEXED: u32 = 5;
    pub(crate) const SET_VIEWPORT: u32 = 6;
    pub(crate) const SET_SCISSOR: u32 = 7;
    pub(crate) const SET_STENCIL_REF: u32 = 8;
    pub(crate) const SET_BLEND_CONSTANT: u32 = 9;
    pub(crate) const EXECUTE_BUNDLE: u32 = 10;
}

/// Format code sentinel meaning no attachment.
pub(crate) const NO_FORMAT: u8 = 255;

/// Copy buffer alignment (bytes) required by WebGPU.
pub(crate) const COPY_BUFFER_ALIGNMENT: u64 = 4;

/// Copy bytes-per-row alignment (bytes) required by WebGPU.
pub(crate) const COPY_BYTES_PER_ROW_ALIGNMENT: usize = 256;

/// Handle with RAII release of its JS table slot on drop.
#[derive(Debug)]
pub(crate) struct Handle(u32);

impl Handle {
    pub(crate) fn new(id: u32) -> Self {
        Self(id)
    }

    pub(crate) fn id(&self) -> u32 {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            free(self.0);
        }
    }
}

#[wasm_bindgen(inline_js = r#"
const T=[null],F=[];
const A=v=>{const i=F.length?F.pop():T.length;T[i]=v;return i;};
const fr=i=>{if(i){T[i]=null;F.push(i);}};
const df=i=>{if(i){const o=T[i];if(o&&o.destroy)o.destroy();fr(i);}};
const FMT=["r8unorm","r16float","r32float","rgba8unorm","rgba8unorm-srgb","bgra8unorm","bgra8unorm-srgb","rgb10a2unorm","rgba16float","rgba32float","depth32float","depth24plus-stencil8","depth32float-stencil8"];
const VFMT=["sint8","sint8x2","sint8x4","uint8","uint8x2","uint8x4","unorm8x4","sint16","sint16x2","sint16x4","uint16","uint16x2","uint16x4","sint32","sint32x2","sint32x3","sint32x4","uint32","uint32x2","uint32x3","uint32x4","float32","float32x2","float32x3","float32x4"];
const CMP=["never","less","equal","less-equal","greater","not-equal","greater-equal","always"];
const SOP=["zero","keep","replace","increment-clamp","decrement-clamp","invert","increment-wrap","decrement-wrap"];
const BOP=["add","subtract","reverse-subtract"];
const BF=["zero","one","src","one-minus-src","src-alpha","one-minus-src-alpha","dst-alpha","one-minus-dst-alpha","dst","one-minus-dst","src-alpha-saturated","constant","one-minus-constant"];
const TOP=["point-list","line-list","line-strip","triangle-strip","triangle-list"];
const CULL=["none","front","back"];
const _a=new ArrayBuffer(4),_u=new Uint32Array(_a),_f=new Float32Array(_a);
const f32=u=>(_u[0]=u,_f[0]);
function run(p,c){
for(let i=0,n=c.length;i<n;){
switch(c[i++]){
case 0:p.setPipeline(T[c[i++]]);break;
case 1:p.setBindGroup(c[i++],T[c[i++]]);break;
case 2:p.setBindGroup(c[i++],T[c[i++]],[c[i++]]);break;
case 3:p.setVertexBuffer(c[i++],T[c[i++]],c[i++],c[i++]);break;
case 4:p.setIndexBuffer(T[c[i++]],"uint16",c[i++],c[i++]);break;
case 5:p.drawIndexed(c[i++],c[i++],c[i++],c[i++]|0,c[i++]);break;
case 6:p.setViewport(0,0,c[i++],c[i++],f32(c[i++]),f32(c[i++]));break;
case 7:p.setScissorRect(c[i++],c[i++],c[i++],c[i++]);break;
case 8:p.setStencilReference(c[i++]);break;
case 9:p.setBlendConstant({r:f32(c[i++]),g:f32(c[i++]),b:f32(c[i++]),a:f32(c[i++])});break;
case 10:p.executeBundles([T[c[i++]]]);break;
}
}
}
export function gpuOp(op,a,b,c,d,e,f){
switch(op){
case 0:fr(a);return 0;
case 1:df(a);return 0;
case 2:{const x=globalThis.navigator?.gpu?.getPreferredCanvasFormat?.();return x==="bgra8unorm"?5:x==="rgba16float"?8:3;}
case 3:{const ct=T[a],el=ct.canvas;if(el.width!==e)el.width=e;if(el.height!==f)el.height=f;ct.configure({device:T[b],format:FMT[c],usage:d,alphaMode:"premultiplied"});return 0;}
case 4:{const ct=T[a];if(ct){try{ct.unconfigure();}catch{}fr(a);}return 0;}
case 5:return A(T[a].createTexture({size:[b,c],mipLevelCount:d,format:FMT[e],usage:f}));
case 6:return A(T[a].createView(c?{baseMipLevel:b,mipLevelCount:c}:undefined));
case 7:{const fl=(b&1)?"linear":"nearest",m=(b&8)!==0;return A(T[a].createSampler({addressModeU:(b&2)?"repeat":"clamp-to-edge",addressModeV:(b&4)?"repeat":"clamp-to-edge",magFilter:fl,minFilter:fl,mipmapFilter:m?"linear":"nearest",lodMaxClamp:m?32:0,maxAnisotropy:c}));}
case 8:return A(T[a].createComputePipeline({layout:T[b],compute:{module:T[c],entryPoint:"main"}}));
case 9:return A(T[a].createCommandEncoder());
case 10:T[a].end();fr(a);return 0;
case 11:{
const dv=T[a],st=T[c],bs=[];
dv.pushErrorScope("out-of-memory");dv.pushErrorScope("internal");dv.pushErrorScope("validation");
if(d){bs.push(T[d].finish());fr(d);}if(e){bs.push(T[e].finish());fr(e);}
T[b].submit(bs);
const onE=x=>{if(x&&!st.err)st.err="submit: "+x.message;};
for(let k=0;k<3;k++)dv.popErrorScope().then(onE,()=>{});
return 0;
}
case 12:{const st={done:false,err:null};T[a].mapAsync(1).then(()=>{st.done=true;},x=>{st.done=true;st.err=String(x?.message??x);});return A(st);}
case 13:{const s=T[a];return(!s||!s.done)?0:s.err?2:1;}
case 14:return A(T[a].createBuffer({size:b+c*4294967296,usage:d}));
case 15:try{return A(T[a].getCurrentTexture());}catch{return 0;}
case 16:return b?T[a].height:T[a].width;
}
return 0;
}
export function gpuSlice(op,a,b,c,d,e,data){
switch(op){
case 0:{
const es=[];
for(let i=0;i<data.length;i+=3){
const en={binding:data[i],visibility:data[i+1]},k=data[i+2];
if(k===0)en.buffer={type:"uniform"};
else if(k===1)en.buffer={type:"read-only-storage"};
else if(k===2)en.buffer={type:"uniform",hasDynamicOffset:true,minBindingSize:32};
else if(k===3)en.sampler={type:"filtering"};
else if(k===4)en.sampler={type:"non-filtering"};
else if(k===5)en.texture={sampleType:"float"};
else if(k===6)en.texture={sampleType:"unfilterable-float"};
else en.storageTexture={access:"write-only",format:"rgba8unorm"};
es.push(en);
}
return A(T[a].createBindGroupLayout({entries:es}));
}
case 1:return A(T[a].createPipelineLayout({bindGroupLayouts:Array.from(data,id=>id?T[id]:null)}));
case 2:{
const es=[];
for(let i=0;i<data.length;i+=5){const h=T[data[i+2]];es.push({binding:data[i],resource:data[i+1]?h:{buffer:h,offset:data[i+3],size:data[i+4]}});}
return A(T[a].createBindGroup({layout:T[b],entries:es}));
}
case 3:{const en=T[a],s=T[b];for(let i=0;i<data.length;i+=4)en.copyBufferToBuffer(s,data[i],T[data[i+1]],data[i+2],data[i+3]);return 0;}
case 4:if(data.length)run(T[a],data);return 0;
case 5:{
const ds={colorFormats:b<255?[FMT[b]]:[]};
if(c<255){ds.depthStencilFormat=FMT[c];ds.depthReadOnly=false;ds.stencilReadOnly=!d;}
const en=T[a].createRenderBundleEncoder(ds);run(en,data);return A(en.finish());
}
case 6:{
const p=T[a].beginComputePass();p.setPipeline(T[b]);
for(let i=0;i<data.length;i++){const l=i+1;p.setBindGroup(0,T[data[i]]);p.dispatchWorkgroups(Math.ceil(Math.max(1,c>>l)/8),Math.ceil(Math.max(1,d>>l)/8),1);}
p.end();return 0;
}
case 7:{
const en=T[a],dv=T[b],pl=T[c],ly=T[d],sm=T[e];
for(let i=0;i+1<data.length;i++){
const bg=dv.createBindGroup({layout:ly,entries:[{binding:0,resource:T[data[i]]},{binding:1,resource:sm}]});
const p=en.beginRenderPass({colorAttachments:[{view:T[data[i+1]],loadOp:"clear",storeOp:"store"}]});
p.setPipeline(pl);p.setBindGroup(0,bg);p.draw(3);p.end();
}
return 0;
}
case 8:T[a].copyTextureToBuffer({texture:T[b],origin:[data[0],data[1]]},{buffer:T[c],bytesPerRow:d,rowsPerImage:data[3]},[data[2],data[3]]);return 0;
case 9:{
const ca=[];
if(b){const at={view:T[b],loadOp:c?"clear":"load",storeOp:"store"};if(c)at.clearValue={r:f32(data[0]),g:f32(data[1]),b:f32(data[2]),a:f32(data[3])};ca.push(at);}
const ds={colorAttachments:ca};
if(d){
const da={view:T[d],depthLoadOp:(e&1)?"clear":"load",depthStoreOp:(e&2)?"store":"discard"};
if(e&1)da.depthClearValue=f32(data[4]);
if(e&4){da.stencilLoadOp=(e&8)?"clear":"load";da.stencilStoreOp=(e&16)?"store":"discard";if(e&8)da.stencilClearValue=data[5];}
ds.depthStencilAttachment=da;
}
return A(T[a].beginRenderPass(ds));
}
case 10:{
const dpr=f32(e),fl=data[0],cf=data[1],df_=data[2],bp=data[3],dsp=data[4],sr=data[5],sw=data[6],nb=data[7],buffers=[];
let p=8;
for(let i=0;i<nb;i++){
const arrayStride=data[p++],stepMode=data[p++]?"instance":"vertex",na=data[p++],attributes=[];
for(let j=0;j<na;j++)attributes.push({format:VFMT[data[p++]],offset:data[p++],shaderLocation:data[p++]});
buffers.push({arrayStride,stepMode,attributes});
}
const vertex={module:T[c],entryPoint:(fl&4)?"vs_main":"main",buffers};
if(fl&1)vertex.constants={DEVICE_PIXEL_RATIO:dpr};
const targets=[];
if(cf<255){
const t={format:FMT[cf],writeMask:(fl>>9)&15};
if(fl&8){const bl={operation:BOP[bp&15],srcFactor:BF[(bp>>4)&15],dstFactor:BF[(bp>>8)&15]};t.blend={color:bl,alpha:bl};}
targets.push(t);
}
const fragment={module:T[d],entryPoint:(fl&4)?"fs_main":"main",targets};
if(fl&2)fragment.constants={DEVICE_PIXEL_RATIO:dpr};
const primitive={topology:TOP[(fl>>13)&7],frontFace:(fl&32)?"cw":"ccw",cullMode:CULL[(fl>>6)&3]};
if(fl&256)primitive.stripIndexFormat="uint16";
const desc={layout:T[b],vertex,primitive,fragment};
if(df_<255){
const ds={format:FMT[df_],depthWriteEnabled:(fl&16)!==0,depthCompare:CMP[dsp&15]};
if(df_>=11){
if(fl&65536){
const face={compare:CMP[(dsp>>4)&15],failOp:SOP[(dsp>>8)&15],depthFailOp:SOP[(dsp>>12)&15],passOp:SOP[(dsp>>16)&15]};
ds.stencilFront=face;ds.stencilBack=face;ds.stencilReadMask=sr;ds.stencilWriteMask=sw;
}else{ds.stencilReadMask=0;ds.stencilWriteMask=0;}
}
desc.depthStencil=ds;
}
return A(T[a].createRenderPipeline(desc));
}
}
return 0;
}
export function gpuBytes(op,a,b,c,d,e,f,g,data){
if(op===0)T[a].writeBuffer(T[b],c+d*4294967296,data);
else T[a].writeTexture({texture:T[b],origin:[c,d]},data,{bytesPerRow:g,rowsPerImage:f},[e,f]);
}
export function gpuJs(op,a,b,c,d,e,f,obj){
if(op===0){const x=obj.getContext("webgpu");return x?A(x):0;}
if(op===1){try{T[a].writeBuffer(T[b],c+d*4294967296,obj,0,e);return 1;}catch{return 0;}}
T[a].copyExternalImageToTexture({source:obj},{texture:T[b],origin:[c,d],premultipliedAlpha:true},[e,f]);return 0;
}
export function devStr(st,te){
const s=T[st];if(!s)return undefined;
if(!te)return s.lost??undefined;
if(!s.err)return undefined;
const e=s.err;s.err=null;return e;
}
export function gpuVal(op,a){
if(!op)return T[a];
return (async()=>{
const g=globalThis.navigator?.gpu;if(!g)throw"u:WebGPU is not available in this browser";
const ad=await g.requestAdapter(a?{powerPreference:a===1?"low-power":"high-performance"}:undefined);
if(!ad)throw"u:No WebGPU adapter found";
const d32=ad.features.has("depth32float-stencil8");
const dv=await ad.requestDevice({label:"MapLibre WebGPU Device",requiredFeatures:d32?["depth32float-stencil8"]:[],requiredLimits:{maxTextureDimension2D:ad.limits.maxTextureDimension2D}});
const st={lost:null,err:null};
dv.lost.then(i=>{st.lost="the WebGPU device was lost ("+i.reason+"): "+i.message;},()=>{});
dv.addEventListener("uncapturederror",e=>{const m=e.error?e.error.message:String(e);if(!st.err)st.err=m;});
const l=dv.limits,fb=(ad.info&&ad.info.isFallbackAdapter)||ad.isFallbackAdapter?1:0;
return new Uint32Array([A(dv),A(dv.queue),A(st),d32?1:0,l.minUniformBufferOffsetAlignment,l.minStorageBufferOffsetAlignment,l.maxTextureDimension2D,l.maxStorageBuffersPerShaderStage,l.maxStorageTexturesPerShaderStage,l.maxComputeWorkgroupSizeX,l.maxComputeWorkgroupSizeY,l.maxComputeInvocationsPerWorkgroup,fb]);
})();
}
export function createShaderModule(d,code){return A(T[d].createShaderModule({code}));}
export function finishReadback(buf,rb,pb,bpr,rows,dst){
fr(rb);const b=T[buf],s=new Uint8Array(b.getMappedRange());
if(pb===bpr)dst.set(s.subarray(0,bpr*rows));
else for(let r=0;r<rows;r++)dst.set(s.subarray(r*pb,r*pb+bpr),r*bpr);
b.unmap();
}"#)]
extern "C" {
    #[wasm_bindgen(js_name = gpuOp)]
    fn gpu_op(op: u32, a: u32, b: u32, c: u32, d: u32, e: u32, f: u32) -> u32;
    #[wasm_bindgen(js_name = gpuSlice)]
    fn gpu_slice(op: u32, a: u32, b: u32, c: u32, d: u32, e: u32, data: &[u32]) -> u32;
    #[wasm_bindgen(js_name = gpuBytes)]
    fn gpu_bytes(op: u32, a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32, data: &[u8]);
    #[wasm_bindgen(js_name = gpuJs)]
    fn gpu_js(op: u32, a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, obj: &JsValue) -> u32;
    #[wasm_bindgen(js_name = devStr)]
    fn dev_str(st: u32, take_err: bool) -> Option<String>;
    #[wasm_bindgen(js_name = gpuVal)]
    fn gpu_val(op: u32, a: u32) -> JsValue;
    #[wasm_bindgen(js_name = createShaderModule)]
    pub(crate) fn create_shader_module(dev: u32, code: &str) -> u32;
    #[wasm_bindgen(js_name = finishReadback)]
    pub(crate) fn finish_readback(buf: u32, rb: u32, padded_bpr: u32, bpr: u32, rows: u32, dst: &mut [u8]);
}

pub(crate) fn get_handle(id: u32) -> JsValue {
    gpu_val(0, id)
}

pub(crate) fn request_device(pref: u8) -> js_sys::Promise {
    gpu_val(1, u32::from(pref)).unchecked_into()
}

#[inline(never)]
pub(crate) fn free(id: u32) {
    gpu_op(0, id, 0, 0, 0, 0, 0);
}

#[inline(never)]
pub(crate) fn destroy_free(id: u32) {
    gpu_op(1, id, 0, 0, 0, 0, 0);
}

pub(crate) fn preferred_canvas_format() -> u8 {
    gpu_op(2, 0, 0, 0, 0, 0, 0) as u8
}

pub(crate) fn configure_context(ctx: u32, dev: u32, fmt: u8, usage: u32, w: u32, h: u32) {
    gpu_op(3, ctx, dev, u32::from(fmt), usage, w, h);
}

pub(crate) fn unconfigure_context(ctx: u32) {
    gpu_op(4, ctx, 0, 0, 0, 0, 0);
}

pub(crate) fn create_texture(dev: u32, w: u32, h: u32, mips: u32, fmt: u8, usage: u32) -> u32 {
    gpu_op(5, dev, w, h, mips, u32::from(fmt), usage)
}

#[inline(never)]
pub(crate) fn create_texture_view(tex: u32, base_mip: u32, mip_count: u32) -> u32 {
    gpu_op(6, tex, base_mip, mip_count, 0, 0, 0)
}

pub(crate) fn create_sampler(dev: u32, flags: u32, anisotropy: u16) -> u32 {
    gpu_op(7, dev, flags, u32::from(anisotropy), 0, 0, 0)
}

pub(crate) fn create_compute_pipeline(dev: u32, layout: u32, module: u32) -> u32 {
    gpu_op(8, dev, layout, module, 0, 0, 0)
}

#[inline(never)]
pub(crate) fn create_command_encoder(dev: u32) -> u32 {
    gpu_op(9, dev, 0, 0, 0, 0, 0)
}

pub(crate) fn end_pass(pass: u32) {
    gpu_op(10, pass, 0, 0, 0, 0, 0);
}

pub(crate) fn submit(dev: u32, queue: u32, st: u32, enc0: u32, enc1: u32) {
    gpu_op(11, dev, queue, st, enc0, enc1, 0);
}

pub(crate) fn start_readback(buf: u32) -> u32 {
    gpu_op(12, buf, 0, 0, 0, 0, 0)
}

pub(crate) fn poll_readback(rb: u32) -> u8 {
    gpu_op(13, rb, 0, 0, 0, 0, 0) as u8
}

#[inline(never)]
pub(crate) fn create_buffer(dev: u32, size: u64, usage: u32) -> u32 {
    gpu_op(14, dev, size as u32, (size >> 32) as u32, usage, 0, 0)
}

#[inline(never)]
pub(crate) fn create_bind_group_layout(dev: u32, data: &[u32]) -> u32 {
    gpu_slice(0, dev, 0, 0, 0, 0, data)
}

pub(crate) fn create_pipeline_layout(dev: u32, layouts: &[u32]) -> u32 {
    gpu_slice(1, dev, 0, 0, 0, 0, layouts)
}

#[inline(never)]
pub(crate) fn create_bind_group(dev: u32, layout: u32, data: &[u32]) -> u32 {
    gpu_slice(2, dev, layout, 0, 0, 0, data)
}

pub(crate) fn copy_buffers(enc: u32, src: u32, data: &[u32]) {
    gpu_slice(3, enc, src, 0, 0, 0, data);
}

#[inline(never)]
pub(crate) fn exec_cmds(pass: u32, cmds: &[u32]) {
    gpu_slice(4, pass, 0, 0, 0, 0, cmds);
}

pub(crate) fn record_bundle(dev: u32, color_fmt: u8, depth_fmt: u8, has_stencil: bool, cmds: &[u32]) -> u32 {
    gpu_slice(5, dev, u32::from(color_fmt), u32::from(depth_fmt), u32::from(has_stencil), 0, cmds)
}

pub(crate) fn compute_mipmaps(enc: u32, pipe: u32, groups: &[u32], w: u32, h: u32) {
    gpu_slice(6, enc, pipe, w, h, 0, groups);
}

pub(crate) fn render_mipmaps(enc: u32, dev: u32, pipe: u32, layout: u32, samp: u32, levels: &[u32]) {
    gpu_slice(7, enc, dev, pipe, layout, samp, levels);
}

#[expect(clippy::too_many_arguments, reason = "thin wrapper over multiplexed JS bridge")]
pub(crate) fn copy_texture_to_buffer(enc: u32, tex: u32, x: u32, y: u32, w: u32, h: u32, buf: u32, bpr: u32) {
    gpu_slice(8, enc, tex, buf, bpr, 0, &[x, y, w, h]);
}

pub(crate) fn begin_render_pass(enc: u32, c_view: u32, c_load: u8, d_view: u32, d_ops: u32, clears: &[u32; 6]) -> u32 {
    gpu_slice(9, enc, c_view, u32::from(c_load), d_view, d_ops, clears)
}

pub(crate) fn create_render_pipeline(dev: u32, layout: u32, vs: u32, fs: u32, dpr: f32, cfg: &[u32]) -> u32 {
    gpu_slice(10, dev, layout, vs, fs, dpr.to_bits(), cfg)
}

pub(crate) fn current_texture(ctx: u32, out: &mut [u32; 2]) -> u32 {
    let tex = gpu_op(15, ctx, 0, 0, 0, 0, 0);
    if tex != 0 {
        out[0] = gpu_op(16, tex, 0, 0, 0, 0, 0);
        out[1] = gpu_op(16, tex, 1, 0, 0, 0, 0);
    }
    tex
}

pub(crate) fn get_canvas_context(canvas: &JsValue) -> u32 {
    gpu_js(0, 0, 0, 0, 0, 0, 0, canvas)
}

#[inline(never)]
pub(crate) fn write_buffer(queue: u32, buf: u32, offset: u64, data: &[u8]) {
    gpu_bytes(0, queue, buf, offset as u32, (offset >> 32) as u32, 0, 0, 0, data);
}

#[expect(clippy::too_many_arguments, reason = "thin wrapper over multiplexed JS bridge")]
pub(crate) fn write_texture(queue: u32, tex: u32, x: u32, y: u32, w: u32, h: u32, bpr: u32, data: &[u8]) {
    gpu_bytes(1, queue, tex, x, y, w, h, bpr, data);
}

pub(crate) fn write_buffer_host(queue: u32, buf: u32, offset: u64, data: &js_sys::Uint8Array, len: u32) -> bool {
    gpu_js(1, queue, buf, offset as u32, (offset >> 32) as u32, len, 0, data.as_ref()) != 0
}

pub(crate) fn copy_external_image(queue: u32, tex: u32, x: u32, y: u32, w: u32, h: u32, bitmap: &web_sys::ImageBitmap) {
    gpu_js(2, queue, tex, x, y, w, h, bitmap.as_ref());
}

pub(crate) fn device_lost(st: u32) -> Option<String> {
    dev_str(st, false)
}

pub(crate) fn take_device_error(st: u32) -> Option<String> {
    dev_str(st, true)
}
