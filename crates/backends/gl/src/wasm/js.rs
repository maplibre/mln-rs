//! Direct browser WebGL2 bridge: a flat JS handle table (`u32` ids, `0` = none)
//! with per-context state caching and a packed `u32` command stream, so `wasm32`
//! builds need neither `glow` nor `web-sys` WebGL2 method bindings.

use wasm_bindgen::prelude::*;

/// Context operations for [`open_ctx`].
pub(crate) mod open_kind {
    pub(crate) const CANVAS: u8 = 0;
    pub(crate) const OFFSCREEN: u8 = 1;
    pub(crate) const WRAP: u8 = 2;
    pub(crate) const SET_SIZE: u8 = 3;
    pub(crate) const PRESERVES_DB: u8 = 4;
}

/// Context operations for [`ctx_op`].
pub(crate) mod ctx_kind {
    pub(crate) const ENTER: u8 = 0;
    pub(crate) const DIRTY: u8 = 1;
    pub(crate) const UNBIND_FB: u8 = 2;
    pub(crate) const PREP_LEND_OUT: u8 = 3;
    pub(crate) const PREP_LEND_IN: u8 = 4;
    pub(crate) const END_FRAME: u8 = 5;
    pub(crate) const END_FRAME_CHECK: u8 = 6;
    pub(crate) const FINISH: u8 = 7;
    pub(crate) const CLOSE: u8 = 8;
}

/// Object operations for [`obj_op`].
pub(crate) mod obj_kind {
    pub(crate) const DEL_BUFFER: u8 = 0;
    pub(crate) const DEL_TEXTURE: u8 = 1;
    pub(crate) const DEL_SAMPLER: u8 = 2;
    pub(crate) const DEL_PROGRAM: u8 = 3;
    pub(crate) const DEL_VAO: u8 = 4;
    pub(crate) const DEL_FRAMEBUFFER: u8 = 5;
    pub(crate) const GEN_MIPMAP: u8 = 6;
    pub(crate) const FREE_HANDLE: u8 = 7;
}

/// Program introspection operations for [`prog_op`].
pub(crate) mod prog_kind {
    pub(crate) const BLOCK_COUNT: u8 = 0;
    pub(crate) const BLOCK_SIZE: u8 = 1;
    pub(crate) const BIND_BLOCK: u8 = 2;
    pub(crate) const UNIFORM_LOC: u8 = 3;
    pub(crate) const SET_SAMPLER: u8 = 4;
    pub(crate) const ATTRIB_LOC: u8 = 5;
    pub(crate) const ELEM_OFFSET_LOC: u8 = 6;
}

/// Command stream opcodes encoded for [`exec`].
pub(crate) mod cmd {
    pub(crate) const BIND_FB: u32 = 0;
    pub(crate) const VIEWPORT: u32 = 1;
    pub(crate) const CLEAR: u32 = 2;
    pub(crate) const DEPTH: u32 = 3;
    pub(crate) const STENCIL: u32 = 4;
    pub(crate) const COLOR: u32 = 5;
    pub(crate) const CULL: u32 = 6;
    pub(crate) const SCISSOR: u32 = 7;
    pub(crate) const LINE_WIDTH: u32 = 8;
    pub(crate) const USE_PROG: u32 = 9;
    pub(crate) const BIND_UBO: u32 = 10;
    pub(crate) const UNIFORM_1I: u32 = 11;
    pub(crate) const BIND_TEX: u32 = 12;
    pub(crate) const BIND_VAO: u32 = 13;
    pub(crate) const DRAW: u32 = 14;
    pub(crate) const INVALIDATE_FB: u32 = 15;
}

/// GL buffer targets.
pub(crate) mod target {
    pub(crate) const ARRAY_BUFFER: u32 = 0x8892;
    pub(crate) const ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
    pub(crate) const UNIFORM_BUFFER: u32 = 0x8A11;
}

/// GL attachment enums for `invalidateFramebuffer`.
pub(crate) mod attachment {
    pub(crate) const DEPTH: u32 = 0x1801;
    pub(crate) const STENCIL: u32 = 0x1802;
    pub(crate) const DEPTH_ATTACHMENT: u32 = 0x8D00;
    pub(crate) const STENCIL_ATTACHMENT: u32 = 0x8D20;
}

#[wasm_bindgen(inline_js = r#"
const T=[null],F=[];
const A=v=>{const i=F.length?F.pop():T.length;T[i]=v;return i;};
const fr=i=>{if(i){T[i]=null;F.push(i);}};
let U=0;
const TF=[
0x8229,0x1903,0x1401,0x1906,0x1906,0x1401,0x822D,0x1903,0x140B,0x822E,0x1903,0x1406,
0x8058,0x1908,0x1401,0x8C43,0x1908,0x1401,0x8059,0x1908,0x8368,0x881A,0x1908,0x140B,
0x8814,0x1908,0x1406,0x8CAC,0x1902,0x1406,0x88F0,0x84F9,0x84FA,0x8CAD,0x84F9,0x8DAD];
const SO=[0,0x1E00,0x1E01,0x1E02,0x1E03,0x150A,0x8507,0x8508];
const BE=[0x8006,0x800A,0x800B];
const BF=[0,1,0x0300,0x0301,0x0302,0x0303,0x0304,0x0305,0x0306,0x0307,0x0308,0x8001,0x8002,0x8003,0x8004];
const CU=[0x0404,0x0405,0x0408];
const Z4=new Uint8Array(4),_a=new ArrayBuffer(4),_u=new Uint32Array(_a),_f=new Float32Array(_a);
const f32=u=>(_u[0]=u,_f[0]);
const OP={alpha:true,premultipliedAlpha:true,antialias:false,depth:true,stencil:true};
const mk=(g,u,h,c)=>(g.getExtension("EXT_color_buffer_float"),A({g,s:{},u,h,c,v0:0}));
const bFb=(g,s,f)=>{if(s.fb!==f){s.fb=f;g.bindFramebuffer(0x8D40,f?T[f]:null);}};
const bVa=(g,s,v)=>{if(s.va!==v){s.va=v;g.bindVertexArray(v?T[v]:null);}};
const bV0=c=>{if(!c.v0){const v=c.g.createVertexArray();if(v)c.v0=A(v);}bVa(c.g,c.s,c.v0);};
const aTx=(g,s,t)=>{if(s.at!==0){s.at=0;g.activeTexture(0x84C0);}const tx=s.tx||(s.tx=[]);if(tx[0]!==t){tx[0]=t;g.bindTexture(0x0DE1,t?T[t]:null);}};
const uSm=(g,s)=>{const sm=s.sm||(s.sm=[]);for(let u=0;u<8;u++)if(sm[u]!==0){sm[u]=0;g.bindSampler(u,null);}};
const cap=(g,s,k,c,e)=>{if(s[k]!==e){s[k]=e;e?g.enable(c):g.disable(c);}};
const sCM=(g,s,m)=>{if(s.cm!==m){s.cm=m;g.colorMask(!!(m&1),!!(m&2),!!(m&4),!!(m&8));}};
const sDM=(g,s,w)=>{if(s.dm!==w){s.dm=w;g.depthMask(!!w);}};
const sSM=(g,s,m)=>{if(s.smk!==m){s.smk=m;g.stencilMask(m);}};
const sSO=(g,s)=>{if(s.sc!==0){s.sc=0;g.disable(0x0C11);}};
export function getObj(i,c){return c?T[i].g:T[i];}
export function matchesCanvas(g,c){return g.canvas===c;}
export function glJs(k,a,b,c,d,e,f,o){
if(k===5)return A(o);
if(k===3){o.width=a;o.height=b;return 0;}
if(k===4)return o.getContextAttributes()?.preserveDrawingBuffer?1:0;
if(k===2)return mk(o,0,1,null);
if(k===6){
const ct=T[a],g=ct.g;
if(b===0x8893)bV0(ct);
g.bindBuffer(b,T[c]);
g.bufferSubData(b,d|0,o);
if(e)g.bufferSubData(b,(d|0)+o.byteLength,Z4.subarray(0,e));
return 0;
}
if(k===7){
const w=o.width,h=o.height;if(!w||!h||w>e||h>f)return 0;
const ct=T[a],g=ct.g;aTx(g,ct.s,b);
const p0=g.getParameter(0x9240),p1=g.getParameter(0x9241),p2=g.getParameter(0x9243);
g.pixelStorei(0x9240,0);g.pixelStorei(0x9241,1);g.pixelStorei(0x9243,0);
let ok=1;
try{g.texSubImage2D(0x0DE1,0,c|0,d|0,0x1908,0x1401,o);}catch{ok=0;}
finally{g.pixelStorei(0x9240,p0?1:0);g.pixelStorei(0x9241,p1?1:0);g.pixelStorei(0x9243,p2|0);}
return ok;
}
let cv=o,g;
try{if(k===1)cv=new OffscreenCanvas(1,1);else{cv.width=a;cv.height=b;}g=cv.getContext("webgl2",OP);}catch{return 2;}
if(!g)return 1;
if(k===0){const p=g.getContextAttributes()?.preserveDrawingBuffer?1:0;return(mk(g,++U,0,null)<<2)|(p<<1);}
return mk(g,0,0,cv)<<2;
}
export function glStr(x,pr,idx,out){
const g=T[x].g;
if(pr)return g.getActiveUniformBlockName(T[pr],idx)||"";
const ae=g.getExtension("EXT_texture_filter_anisotropic"),lw=g.getParameter(0x846E);
out[0]=Math.max(1,g.getParameter(0x8A34)|0);
out[1]=Math.max(0,g.getParameter(0x0D33)|0);
out[2]=(g.getExtension("EXT_color_buffer_float")||g.getExtension("EXT_color_buffer_half_float"))?1:0;
out[3]=ae?Math.max(1,g.getParameter(0x84FF)):1;
out[4]=lw?lw[0]:1;out[5]=lw?lw[1]:1;
return g.getParameter(0x1F01)||"";
}
export function glOp(op,x,a,b,c,d){
if(op===16){fr(a);return 0;}
const ct=T[x];if(!ct)return 0;const g=ct.g,s=ct.s;
if(op<9){
if(op===0){
if(ct.h){
g.bindBuffer(0x88EC,null);g.bindBuffer(0x88EB,null);
for(const p of[0x0CF2,0x0CF4,0x0CF3,0x806E,0x806D,0x9240,0x9241])g.pixelStorei(p,0);
for(const p of[0x8037,0x8C89,0x80A0,0x809E])g.disable(p);
ct.s={};
}else if(ct.u&&g.mlnLastUser!==ct.u){g.mlnLastUser=ct.u;ct.s={};}
}else if(op===1)ct.s={};
else if(op===2)bFb(g,s,0);
else if(op===3||op===4){if(op===4)sSO(g,s);bVa(g,s,0);uSm(g,s);}
else if(op===5||op===6){if(ct.h)uSm(g,s);return op===6?g.getError():0;}
else if(op===7)g.finish();
else if(op===8){
if(ct.v0){g.deleteVertexArray(T[ct.v0]);fr(ct.v0);}
if(ct.c)try{g.getExtension("WEBGL_lose_context")?.loseContext();}catch{}
fr(x);
}
return 0;
}
if(op<16){
if(!a)return 0;
const k=op-9;
if(k===6){aTx(g,s,a);g.generateMipmap(0x0DE1);return 0;}
const o=T[a];
if(o){
if(k===0){g.deleteBuffer(o);if(s.ub)for(let j=0;j<s.ub.length;j+=3)if(s.ub[j]===a)s.ub[j]=-1;}
else if(k===1){g.deleteTexture(o);if(s.tx)for(let j=0;j<s.tx.length;j++)if(s.tx[j]===a)s.tx[j]=-1;}
else if(k===2){g.deleteSampler(o);if(s.sm)for(let j=0;j<s.sm.length;j++)if(s.sm[j]===a)s.sm[j]=-1;}
else if(k===3){g.deleteProgram(o);if(s.p===a)s.p=-1;}
else if(k===4){g.deleteVertexArray(o);if(s.va===a)s.va=-1;}
else if(k===5){g.deleteFramebuffer(o);if(s.fb===a)s.fb=-1;}
}
fr(a);return 0;
}
if(op===17){
const t=g.createTexture();if(!t)return 0;
const i=A(t),k=d*3;aTx(g,s,i);
for(let l=0;l<c;l++)g.texImage2D(0x0DE1,l,TF[k],Math.max(1,a>>l),Math.max(1,b>>l),0,TF[k+1],TF[k+2],null);
g.texParameteri(0x0DE1,0x813D,c-1);return i;
}
if(op===18){
const sm=g.createSampler();if(!sm)return 0;
const ln=a&1,mg=ln?0x2601:0x2600,an=f32(b);
g.samplerParameteri(sm,0x2801,(a&8)?(ln?0x2703:0x2702):mg);
g.samplerParameteri(sm,0x2800,mg);
g.samplerParameteri(sm,0x2802,(a&2)?0x2901:0x812F);
g.samplerParameteri(sm,0x2803,(a&4)?0x2901:0x812F);
if(an>1)g.samplerParameterf(sm,0x84FE,an);
return A(sm);
}
const f=g.createFramebuffer();if(!f)return 0;
const i=A(f);bFb(g,s,i);
if(a)g.framebufferTexture2D(0x8D40,0x8CE0,0x0DE1,T[a],0);
else{g.drawBuffers([0]);g.readBuffer(0);}
if(b)g.framebufferTexture2D(0x8D40,c?0x821A:0x8D00,0x0DE1,T[b],0);
if(g.checkFramebufferStatus(0x8D40)!==0x8CD5){s.fb=-1;g.deleteFramebuffer(f);fr(i);return 0;}
return i;
}
export function glBytes(x,a,b,c,e,f,fm,d){
const ct=T[x],g=ct.g,s=ct.s;
if(fm<0){
if(a===0x8893)bV0(ct);
if(!b){const o=g.createBuffer();if(!o)return 0;b=A(o);}
g.bindBuffer(a,T[b]);
if(c>=0){if(a===0x8A11&&s.ub)for(let j=0;j<s.ub.length;j+=3)if(s.ub[j]===b)s.ub[j]=-1;g.bufferData(a,c,0x88E8);}
if(d.length)g.bufferSubData(a,e,d);
return b;
}
const k=fm*3,ty=TF[k+2];
if(s.ua!==1){s.ua=1;g.pixelStorei(0x0CF5,1);}
aTx(g,s,a);
let v=d;
if(ty===0x140B)v=new Uint16Array(d.slice().buffer);
else if(ty===0x8368||ty===0x84FA)v=new Uint32Array(d.slice().buffer);
else if(ty===0x1406)v=new Float32Array(d.slice().buffer);
g.texSubImage2D(0x0DE1,0,b|0,c,e,f,TF[k+1],ty,v);return 0;
}
function mkS(g,ty,sr){const s=g.createShader(ty);if(!s)return null;g.shaderSource(s,sr);g.compileShader(s);if(g.getShaderParameter(s,0x8B81))return s;g.deleteShader(s);return null;}
export function glProg(x,pr,op,idx,val,nm,fs){
const c=T[x],g=c.g,s=c.s;
if(op===7){
const v=mkS(g,0x8B31,nm);if(!v)return 0;
const f=mkS(g,0x8B30,fs);if(!f){g.deleteShader(v);return 0;}
const p=g.createProgram();
if(p){g.attachShader(p,v);g.attachShader(p,f);g.linkProgram(p);}
g.deleteShader(v);g.deleteShader(f);
if(!p)return 0;
if(g.getProgramParameter(p,0x8B82))return A(p);
g.deleteProgram(p);return 0;
}
const p=T[pr];
if(op===0)return Math.max(0,g.getProgramParameter(p,0x8A36)|0);
if(op===1)return Math.max(0,g.getActiveUniformBlockParameter(p,idx,0x8A40)|0);
if(op===2){g.uniformBlockBinding(p,idx,val);return 0;}
if(op===5)return g.getAttribLocation(p,"a_"+nm);
const u=op===4?"u_"+nm:op===6?"mln_"+nm+"_offset":nm;
const l=g.getUniformLocation(p,u);if(!l)return 0;
if(op!==4)return A(l);
if(s.p!==pr){s.p=pr;g.useProgram(p);}
g.uniform1i(l,val);return 1;
}
export function glU32(x,ib,c){
const ct=T[x],g=ct.g,s=ct.s;
if(ib>=0){
const v=g.createVertexArray();if(!v)return 0;
const i=A(v);bVa(g,s,i);g.bindBuffer(0x8893,T[ib]);
for(let j=0;j<c.length;j+=6){
const l=c[j],fl=c[j+3];
g.enableVertexAttribArray(l);
g.bindBuffer(0x8892,T[c[j+1]]);
g.vertexAttribPointer(l,fl&7,c[j+2],!!(fl&8),c[j+4]|0,c[j+5]|0);
g.vertexAttribDivisor(l,fl>>4);
}
return i;
}
for(let i=0,n=c.length;i<n;){
switch(c[i++]){
case 0:bFb(g,s,c[i++]);break;
case 1:g.viewport(c[i++]|0,c[i++]|0,c[i++]|0,c[i++]|0);break;
case 2:{
const fl=c[i++];let m=0;
if(fl&1){m|=0x4000;g.clearColor(f32(c[i++]),f32(c[i++]),f32(c[i++]),f32(c[i++]));sCM(g,s,15);}
if(fl&2){m|=0x0100;g.clearDepth(f32(c[i++]));sDM(g,s,1);}
if(fl&4){m|=0x0400;g.clearStencil(c[i++]|0);sSM(g,s,0xFF);}
if(m){sSO(g,s);g.clear(m);}
break;
}
case 3:{
const pk=c[i++],nr=c[i++],fa=c[i++],fn=(pk>>2)&7;
cap(g,s,"dt",0x0B71,pk&1);
if(s.df!==fn){s.df=fn;g.depthFunc(0x0200+fn);}
sDM(g,s,(pk>>1)&1);
if(s.dn!==nr||s.dr!==fa){s.dn=nr;s.dr=fa;g.depthRange(f32(nr),f32(fa));}
break;
}
case 4:{
const pk=c[i++];if(!(pk&1)){cap(g,s,"st",0x0B90,0);break;}
const rf=c[i++]|0,rm=c[i++],wm=c[i++],op=pk>>4,fn=(pk>>1)&7;
cap(g,s,"st",0x0B90,1);sSM(g,s,wm);
if(s.so!==op){s.so=op;g.stencilOp(SO[op&7],SO[(op>>3)&7],SO[(op>>6)&7]);}
if(s.sf!==fn||s.sr!==rf||s.srm!==rm){s.sf=fn;s.sr=rf;s.srm=rm;g.stencilFunc(0x0200+fn,rf,rm);}
break;
}
case 5:{
const pk=c[i++];
if(pk&1){
const r=c[i++],gr=c[i++],b=c[i++],a=c[i++],eq=(pk>>5)&3,bf=(pk>>7)&255;
cap(g,s,"bl",0x0BE2,1);
g.blendColor(f32(r),f32(gr),f32(b),f32(a));
if(s.be!==eq){s.be=eq;g.blendEquation(BE[eq]);}
if(s.bf!==bf){s.bf=bf;g.blendFunc(BF[bf&15],BF[bf>>4]);}
}else cap(g,s,"bl",0x0BE2,0);
sCM(g,s,(pk>>1)&15);break;
}
case 6:{
const pk=c[i++],sd=(pk>>1)&3,cw=(pk>>3)&1;
cap(g,s,"cf",0x0B44,pk&1);
if(s.cfs!==sd){s.cfs=sd;g.cullFace(CU[sd]);}
if(s.cfw!==cw){s.cfw=cw;g.frontFace(cw?0x0900:0x0901);}
break;
}
case 7:{
if(s.sc!==1){s.sc=1;g.enable(0x0C11);}
g.scissor(c[i++]|0,c[i++]|0,c[i++]|0,c[i++]|0);break;
}
case 8:{const w=c[i++];if(s.lw!==w){s.lw=w;g.lineWidth(f32(w));}break;}
case 9:{const p=c[i++];if(s.p!==p){s.p=p;g.useProgram(p?T[p]:null);}break;}
case 10:{
const ix=c[i++],b=c[i++],o=c[i++]|0,sz=c[i++]|0,ub=s.ub||(s.ub=[]),k=ix*3;
if(ub[k]!==b||ub[k+1]!==o||ub[k+2]!==sz){ub[k]=b;ub[k+1]=o;ub[k+2]=sz;g.bindBufferRange(0x8A11,ix,T[b],o,sz);}
break;
}
case 11:g.uniform1i(T[c[i++]],c[i++]|0);break;
case 12:{
const u=c[i++],t=c[i++],sm=c[i++],tx=s.tx||(s.tx=[]),sa=s.sm||(s.sm=[]);
if(tx[u]!==t){if(s.at!==u){s.at=u;g.activeTexture(0x84C0+u);}tx[u]=t;g.bindTexture(0x0DE1,t?T[t]:null);}
if(sa[u]!==sm){sa[u]=sm;g.bindSampler(u,sm?T[sm]:null);}
break;
}
case 13:bVa(g,s,c[i++]);break;
case 14:{
const m=c[i++],cn=c[i++]|0,o=c[i++]|0,ins=c[i++]|0;
if(ins===1)g.drawElements(m,cn,0x1403,o);
else if(ins>1)g.drawElementsInstanced(m,cn,0x1403,o,ins);
break;
}
case 15:{
const f=c[i++],cn=c[i++];bFb(g,s,f);
g.invalidateFramebuffer(0x8D40,cn===1?[c[i++]]:[c[i++],c[i++]]);
break;
}
}
}
return 0;
}
export function readPixels(x,fb,px,py,w,h,red,dst){
const c=T[x],g=c.g,s=c.s;bFb(g,s,fb);
for(let k=0;k<8&&g.getError();k++){}
if(dst.length){
if(s.pa!==1){s.pa=1;g.pixelStorei(0x0D05,1);}
const row=w*4,buf=red?new Uint8Array(row*h):dst;
g.readPixels(px,py,w,h,0x1908,0x1401,buf);
if(red){
for(let y=0;y<h;y++){
const so=(h-1-y)*row,do_=y*w;
for(let j=0;j<w;j++)dst[do_+j]=buf[so+j*4];
}
}else{
const tmp=new Uint8Array(row);
for(let y=0,m=h>>1;y<m;y++){
const a=y*row,b=(h-1-y)*row;
tmp.set(dst.subarray(a,a+row));
dst.copyWithin(a,b,b+row);
dst.set(tmp,b);
}
}
}
const e=g.getError();if(e)for(let k=1;k<8&&g.getError();k++){}
return e;
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = getObj)]
    pub(crate) fn get_obj(id: u32, is_ctx: bool) -> JsValue;
    #[wasm_bindgen(js_name = matchesCanvas)]
    pub(crate) fn matches_canvas(gl: &JsValue, canvas: &JsValue) -> bool;
    #[wasm_bindgen(js_name = glJs)]
    fn gl_js(kind: u8, a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, obj: &JsValue) -> u32;
    #[wasm_bindgen(js_name = glStr)]
    fn gl_str(ctx: u32, prog: u32, idx: u32, out: &mut [f32]) -> String;
    #[wasm_bindgen(js_name = glOp)]
    fn gl_op(op: u8, ctx: u32, a: u32, b: u32, c: u32, d: u32) -> u32;
    #[wasm_bindgen(js_name = glBytes)]
    fn gl_bytes(ctx: u32, a: u32, b: u32, c: i32, e: i32, f: i32, fmt: i32, data: &[u8]) -> u32;
    #[wasm_bindgen(js_name = glProg)]
    fn gl_prog(ctx: u32, prog: u32, op: u8, idx: u32, val: i32, s0: &str, s1: &str) -> i32;
    #[wasm_bindgen(js_name = glU32)]
    fn gl_u32(ctx: u32, index_buf: i32, data: &[u32]) -> u32;
    #[wasm_bindgen(js_name = readPixels)]
    pub(crate) fn read_pixels(ctx: u32, fb: u32, x: i32, y: i32, w: i32, h: i32, red: bool, dst: &mut [u8]) -> u32;
}

#[inline(never)]
pub(crate) fn open_ctx(kind: u8, obj: &JsValue, w: u32, h: u32) -> u32 {
    gl_js(kind, w, h, 0, 0, 0, 0, obj)
}

pub(crate) fn import_handle(v: &JsValue) -> u32 {
    open_ctx(5, v, 0, 0)
}

pub(crate) fn buf_host(ctx: u32, target: u32, buf: u32, offset: i32, data: &js_sys::Uint8Array, tail: u32) {
    gl_js(6, ctx, target, buf, offset as u32, tail, 0, data.as_ref());
}

pub(crate) fn write_bitmap(
    ctx: u32,
    tex: u32,
    x: i32,
    y: i32,
    max_w: u32,
    max_h: u32,
    bitmap: &web_sys::ImageBitmap,
) -> bool {
    gl_js(7, ctx, tex, x as u32, y as u32, max_w, max_h, bitmap.as_ref()) != 0
}

pub(crate) fn compile_program(ctx: u32, vs: &str, fs: &str) -> u32 {
    gl_prog(ctx, 0, 7, 0, 0, vs, fs) as u32
}

#[inline(never)]
pub(crate) fn prog_op(ctx: u32, prog: u32, op: u8, idx: u32, name: &str, val: i32) -> i32 {
    gl_prog(ctx, prog, op, idx, val, name, "")
}

pub(crate) fn init_context(ctx: u32, out: &mut [f32]) -> String {
    gl_str(ctx, 0, 0, out)
}

pub(crate) fn prog_block_name(ctx: u32, prog: u32, idx: u32) -> String {
    gl_str(ctx, prog, idx, &mut [])
}

#[inline(never)]
pub(crate) fn ctx_op(ctx: u32, op: u8) -> u32 {
    gl_op(op, ctx, 0, 0, 0, 0)
}

#[inline(never)]
pub(crate) fn obj_op(ctx: u32, kind: u8, id: u32) {
    gl_op(kind + 9, ctx, id, 0, 0, 0);
}

pub(crate) fn create_texture(ctx: u32, w: u32, h: u32, levels: u32, fmt: u8) -> u32 {
    gl_op(17, ctx, w, h, levels, u32::from(fmt))
}

pub(crate) fn create_sampler(ctx: u32, flags: u32, aniso: f32) -> u32 {
    gl_op(18, ctx, flags, aniso.to_bits(), 0, 0)
}

pub(crate) fn create_framebuffer(ctx: u32, color_tex: u32, depth_tex: u32, has_stencil: bool) -> u32 {
    gl_op(19, ctx, color_tex, depth_tex, u32::from(has_stencil), 0)
}

pub(crate) fn buf_op(ctx: u32, target: u32, buf: u32, alloc_size: i32, offset: i32, data: &[u8]) -> u32 {
    gl_bytes(ctx, target, buf, alloc_size, offset, 0, -1, data)
}

#[expect(clippy::too_many_arguments, reason = "thin wrapper over multiplexed JS bridge")]
pub(crate) fn write_texture(ctx: u32, tex: u32, x: i32, y: i32, w: i32, h: i32, fmt: u8, data: &[u8]) {
    gl_bytes(ctx, tex, x as u32, y, w, h, i32::from(fmt), data);
}

pub(crate) fn create_vao(ctx: u32, index_buf: u32, attrs: &[u32]) -> u32 {
    gl_u32(ctx, index_buf as i32, attrs)
}

pub(crate) fn exec(ctx: u32, cmds: &[u32]) {
    gl_u32(ctx, -1, cmds);
}
