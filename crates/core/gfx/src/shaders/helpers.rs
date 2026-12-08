//! Shared GLSL shader helper snippets.
//!
//! `mln_gl` embeds these helpers once in its stage preludes so GLSL ES
//! programs do not duplicate them across variants. `GlslSource` (used by
//! `mln_glsl` for Vulkan/D3D12) prepends the snippets each program needs via
//! [`crate::glsl_es_pair!`].

/// `get_pattern_pos`, for tiled pattern atlas lookups.
#[macro_export]
macro_rules! glsl_pattern_pos {
    () => {
        r"
vec2 get_pattern_pos(vec2 u,vec2 l,vec2 s,float r,vec2 p){
    vec2 o=mod(mod(mod(u,s)*256.0,s)*256.0+l,s);
    return(r*p+o)/s;
}
"
    };
}

/// Shared pattern atlas sampling and fill-pattern SDF shading helpers (fragment stage).
#[macro_export]
macro_rules! glsl_pattern_fragment {
    () => {
        r"
highp vec2 pat_uv(highp vec2 p,highp vec4 r,highp vec2 ts){
    return atlas_pos(r.xy/ts,(r.zw-r.xy)/ts*mod(p,1.0));
}
highp vec4 fill_pat_mix(highp vec4 a,highp vec4 b,highp float f,highp float sdf,highp vec4 c,highp float o,highp float al){
    if(sdf>0.5){
        highp float e=0.75,ga=max(fwidth(a.a)*0.5,1.0/4080.0),gb=max(fwidth(b.a)*0.5,1.0/4080.0);
        return mix(c*smoothstep(e-ga,e+ga,a.a),c*smoothstep(e-gb,e+gb,b.a),f)*(al*o);
    }
    return mix(a,b,f)*(al*o);
}
"
    };
}

/// `round_corner`, where a vertex of a fill with rounded corners moves.
#[macro_export]
macro_rules! glsl_round_corner {
    () => {
        r"
highp vec2 round_corner(highp vec2 p,highp vec4 a,highp float d){
    return p+a.xy/16384.0*clamp(d,a.w,a.z);
}
"
    };
}

/// `outline_corner`, a corner of an instanced fill outline quad in clip space.
#[macro_export]
macro_rules! glsl_outline_corner {
    () => {
        r"
vec4 outline_corner(highp vec4 s,highp vec4 e,vec2 c,highp vec2 w,out highp vec2 op,out highp float ot){
    op=vec2(0.0);ot=0.0;
    highp float nw=max(s.w,e.w)*1e-4;
    if(s.w<=nw&&e.w<=nw){return vec4(0.0);}
    highp vec4 a=s,b=e;
    highp float ta=0.0,tb=1.0;
    if(a.w<nw){ta=(a.w-nw)/(a.w-b.w);a=mix(s,e,ta);}
    if(b.w<nw){tb=(s.w-nw)/(s.w-b.w);b=mix(s,e,tb);}
    highp vec2 sa=(a.xy/a.w+1.0)*0.5*w,sb=(b.xy/b.w+1.0)*0.5*w,d=sb-sa;
    if(d==vec2(0.0)){return vec4(0.0);}
    highp vec2 of=(abs(d.x)>=abs(d.y)?vec2(0.0,1.0):vec2(1.0,0.0))*(c.y-0.5)*2.0;
    bool ae=c.x!=0.0;
    highp vec4 cl=ae?b:a;
    op=ae?sb:sa;ot=ae?tb:ta;
    return cl+vec4(of*2.0/w*cl.w,0.0,0.0);
}
"
    };
}

/// `unpack_opacity` and `symbol_fade_op`, for symbol fade opacity.
#[macro_export]
macro_rules! glsl_unpack_opacity {
    () => {
        r"
vec2 unpack_opacity(float p){
    int i=int(p)/2;
    return vec2(float(i)/127.0,mod(p,2.0));
}
float symbol_fade_op(float fo,float fc,float gv){
    vec2 r=unpack_opacity(fo);
    return max(0.0,min(gv,r.x+(r.y>0.5?fc:-fc)));
}
"
    };
}

/// Shared line vertex extrusion, projection, and dash UV helpers (requires `MLN_PROJECTION`).
#[macro_export]
macro_rules! glsl_line_vertex {
    () => {
        r"
#define LINE_NORMAL_SCALE (1.0/63.0)
float line_dist(vec4 d){return(floor(d.z*0.25)+d.w*64.0)*2.0;}
vec4 line_vertex_geom(vec2 pn,vec2 er,vec2 on,float gw,float of,float wi,float ra,float pr,mat4 m,vec2 up,out vec2 onm,out vec2 ow,out float og,out highp float ox){
    float aa=0.5/pr;
    vec2 ex=er-128.0,p=floor(pn*0.5);
    mediump vec2 nm=pn-2.0*p;
    nm.y=nm.y*2.0-1.0;
    onm=nm;
    float hw=wi*0.5,ins=gw+(gw>0.0?aa:0.0),ous=gw+hw*(gw>0.0?2.0:1.0)+(hw==0.0?0.0:aa);
    mediump vec2 d=ous*ex*LINE_NORMAL_SCALE,o2=of*on*LINE_NORMAL_SCALE*nm.y;
    ox=0.0;
#ifdef PROJECTION_GLOBE
    float at=projectLineThickness(p.y);
    vec4 p0=projectTile(p+o2/ra*at);
    vec2 ep=p+(o2+d)/ra*at;
    vec4 cp=projectTile(ep);
    ox=antimeridianClipX(ep);
    vec4 pe=cp-p0;
#else
    vec4 pe=m*vec4(d/ra,0.0,0.0);
    vec4 cp=applyLayerDepth(m*vec4(p+o2/ra,0.0,1.0)+pe);
#endif
    og=length(d)/length(pe.xy/cp.w*up);
    ow=vec2(ous,ins);
    return cp;
}
void line_sdf_uv(float ls,float ny,float fw,highp vec2 sa,highp vec2 sb,highp float ya,highp float yb,out highp vec2 ta,out highp vec2 tb){
    ta=vec2(ls*sa.x/fw,ny*sa.y+ya);
    tb=vec2(ls*sb.x/fw,ny*sb.y+yb);
}
#define LN_GEOM(gw,os,wi,tx) line_vertex_geom(vec2(a_pos_normal),da.xy,vec2(a_offset_normal),gw,os,wi,MLN_ELEM(drawableVector).ratio,DEVICE_PIXEL_RATIO,MLN_ELEM(drawableVector).matrix,paintParams.units_to_pixels,v_n,v_w,v_g,tx)
"
    };
}

/// Shared line fragment antialiasing, SDF dash, and pattern UV helpers.
#[macro_export]
macro_rules! glsl_line_fragment {
    () => {
        r"
highp float line_alpha(highp vec2 vn,highp vec2 vw,highp float vg,highp float bl,highp float pr){
    highp float d=length(vn)*vw.x,b=(bl+1.0/pr)*vg;
    return clamp(min(d-(vw.y-b),vw.x-d)/b,0.0,1.0);
}
highp float line_sdf_a(highp vec2 vn,highp vec2 vw,highp float vg,highp float bl,highp float pr,highp float da,highp float db,highp float mx,highp float sg,highp float fw){
    highp float g=sg/fw;
    return line_alpha(vn,vw,vg,bl,pr)*smoothstep(0.5-g,0.5+g,mix(da,db,mx));
}
highp vec2 line_pat_uv(highp float ls,highp vec4 r,highp float y,highp float pr,highp float tz,highp float sc,highp float fw,highp vec2 ts){
    highp vec2 ds=(r.zw-r.xy)/pr;
    highp float x=mod(ls/(ds.x*sc/tz)*(ds.y/fw),1.0);
    highp vec2 p=atlas_pos((r.xy-1.0)*ts,(r.zw-r.xy+2.0)*ts*vec2(x,y));
    return clamp(p,(r.xy-1.0)*ts+0.5*ts,(r.zw+1.0)*ts-0.5*ts);
}
"
    };
}

/// Shared symbol vertex projection helper (requires `MLN_PROJECTION`).
///
/// `md`: `0` = icon (`SYMBOL_ICON`), `1` = SDF (`SYMBOL_SDF`),
/// `2` = text+icon (`SYMBOL_TEXT_AND_ICON`).
#[macro_export]
macro_rules! glsl_symbol_vertex {
    () => {
        r"
vec4 symbol_project(vec4 po,vec2 sz,vec4 px,vec4 pp,float ho,vec2 tr,vec4 sp,ivec4 f0,ivec4 f1,vec2 cm,mat4 lm,mat4 cdm,int md,out float ofs,out float ogs,out bool oc){
    ofs=1.0;ogs=1.0;oc=false;
    vec2 ap=po.xy,ao=po.zw;
    float sm=floor(sz.x*0.5),s;
    highp float sa=-pp.z;
    if(f0.x==0&&f0.y==0){s=mix(sm,sz.y,sp.x)/128.0;}
    else if(f0.x!=0&&f0.y==0){s=sm/128.0;}
    else{s=sp.y;}
    int pw=f0.z;
    vec2 tp=ap+tr;
    vec4 pt=projectTileWithElevation(tp,ho);
    if(pw==0){
#ifdef PROJECTION_GLOBE
        bool ph=ho<=0.0&&pt.z>pt.w;
#else
        bool ph=f1.w!=0&&pt.z>pt.w;
#endif
        if(pt.w<=0.0||ph){oc=true;return vec4(-2.0,-2.0,-2.0,1.0);}
    }
    highp float dr=pw!=0?pt.w/cm.x:cm.x/pt.w;
    if(f0.w==0){s*=clamp(0.5+0.5*dr,0.0,4.0);}
    float fs=(md==2||sp.w!=0.0)?s/24.0:s;
    ofs=fs;
    highp float sr=0.0;
    if(f1.x!=0){
        vec4 op=projectTileWithElevation(tp+vec2(1.0,0.0),ho);
        vec2 a=pt.xy/pt.w,b=op.xy/op.w;
        sr=atan((b.y-a.y)/cm.y,b.x-a.x);
    }
    highp float sn=sin(sa+sr),cs=cos(sa+sr);
    mat2 rm=mat2(cs,-sn,sn,cs);
    int al=f1.y;
    vec4 q;
    if(al!=0||f1.z!=0){q=vec4(pp.xy,al!=0?pp.w:ho,1.0);}
    else if(pw!=0){q=lm*vec4(pp.xy+tr,ho,1.0);}
    else{q=lm*projectTileWithElevation(pp.xy+tr,ho);}
    float z=float(pw)*q.z/q.w,ps=1.0;
#ifdef PROJECTION_GLOBE
    if(pw!=0&&(md!=2||al==0)){
        float ay=(cdm*vec4(q.xy/q.w,z,1.0)).y;
        ps=mix(ps,1.0/circumferenceRatioAtTileY(ay)*sp.z,MLN_PROJECTION.projection_transition);
    }
#endif
    vec2 pr;
    if(md==0){pr=ao*max(px.zw/256.0,fs)/32.0+px.xy/16.0;}
    else if(md==1){pr=ao/32.0*fs+px.xy;}
    else{pr=ao/32.0*fs;}
    vec4 cp=cdm*vec4(q.xy/q.w+rm*pr*ps,z,1.0);
    if(pw!=0){cp=projectTileWithElevation(cp.xy,cp.z);}
    ogs=cp.w;
    return applyLayerDepth(cp);
}
#define SY_PROJ(px,ps,md) symbol_project(po,da.zw,px,a_projected_pos,a_height_offset,tr,vec4(MLN_ELEM(drawableVector).size_t,MLN_ELEM(drawableVector).size,ps,float(MLN_ELEM(drawableVector).is_text_prop)),ivec4(MLN_ELEM(drawableVector).is_size_zoom_constant,MLN_ELEM(drawableVector).is_size_feature_constant,MLN_ELEM(drawableVector).pitch_with_map,MLN_ELEM(drawableVector).is_offset),ivec4(MLN_ELEM(drawableVector).rotate_symbol,MLN_ELEM(drawableVector).is_along_line,MLN_ELEM(drawableVector).is_variable_anchor,paintParams.shows_horizon),vec2(paintParams.camera_to_center_distance,paintParams.aspect_ratio),MLN_ELEM(drawableVector).label_plane_matrix,MLN_ELEM(drawableVector).coord_matrix,md,fs,gs,cu)
"
    };
}

/// Shared symbol SDF fragment shading helper.
#[macro_export]
macro_rules! glsl_symbol_sdf_fragment {
    () => {
        r"
highp vec4 symbol_sdf_shade(lowp float d,highp vec4 fc,highp vec4 hc,lowp float o,float gs,float he,lowp int ih){
    highp vec4 c=ih!=0?hc:fc;
    highp float ie=0.75+(ih!=0?gs:0.0);
    lowp float a=smoothstep(ie-gs,ie+gs,d);
    if(ih!=0){a=min(smoothstep(he-gs,he+gs,d),1.0-a);}
    return c*(a*o);
}
"
    };
}

/// Shared fill extrusion plain shading helper (used in both vertex and fragment stages).
#[macro_export]
macro_rules! glsl_fill_extrusion_shade {
    () => {
        r"
highp vec4 fe_shade(highp vec4 c,highp vec2 l,highp float o,highp float li,highp vec3 lc){
    highp float lu=dot(c.rgb,vec3(0.2126,0.7152,0.0722));
    c+=vec4(0.03,0.03,0.03,1.0);
    highp float d=mix(1.0-li,max(1.0-lu+li,1.0),l.x)*l.y;
    return vec4(clamp(c.rgb*d*lc,mix(vec3(0.0),vec3(0.3),1.0-lc),vec3(1.0)),1.0)*o;
}
"
    };
}

/// Shared fill extrusion vertex lighting and wall-normal helpers (requires `MLN_PROJECTION`).
#[macro_export]
macro_rules! glsl_fill_extrusion_vertex {
    () => {
        r"
vec2 wall_normal(highp uint b,vec2 o){
    if((b&2u)==0u){return o;}
    highp float a=float(b>>2u)*(6.283185307179586/16384.0)-3.141592653589793;
    return vec2(cos(a),sin(a));
}
void fe_wall_geom(vec2 p1,vec2 p2,highp uint b1,highp uint b2,float px,out vec2 at,out vec3 nm){
    vec2 e=normalize(p2-p1),o=vec2(-e.y,e.x);
    nm=vec3(px==0.0?wall_normal(b1,o):wall_normal(b2,o),0.0);
    at=px==0.0?p1:p2;
}
#ifdef PROJECTION_GLOBE
vec3 fe_light_at(vec2 p,vec3 lp,vec3 glp){
    vec3 u=MLN_PROJECTION.anchor.xyz+projectToSphere(p+MLN_PROJECTION.translate,p);
    vec3 e=normalize(vec3(u.z,0.0,-u.x)),s=cross(e,u);
    return mix(lp,vec3(dot(glp,e),dot(glp,s),dot(glp,u)),MLN_PROJECTION.projection_transition);
}
#endif
vec2 fe_light_of(vec3 n,vec3 l,float t,float b,float h,float li,float vg){
    float df=clamp(dot(n,l),0.0,1.0),g=1.0;
    if(n.z==0.0){
        float f=clamp((t+b)*pow(h/150.0,0.5),mix(0.7,0.98,1.0-li),1.0);
        g=(1.0-vg)+vg*f;
    }
    return vec2(df,g);
}
vec4 fe_lighting_of(vec3 n,vec3 l,float t,float b,float h,float o,float li,float vg,vec3 lc){
    vec2 f=fe_light_of(n,l,t,b,h,li,vg);
    float d=mix(1.0-li,max(0.5+li,1.0),f.x)*f.y;
    return vec4(clamp(d*lc,mix(vec3(0.0),vec3(0.3),1.0-lc),vec3(1.0)),1.0)*o;
}
"
    };
}

/// Shared GL/GLSL ES ground-depth visibility helpers taking the depth sampler
/// as an argument, plus a `ground_visibility` macro that binds `u_ground_depth`.
#[macro_export]
macro_rules! glsl_ground_visibility_tex {
    () => {
        r"
highp float mln_ground_depth_opacity(highp sampler2D gd,highp vec2 nc,highp float w,highp float df){
    if(any(greaterThan(abs(nc),vec2(1.0)))){return 1.0;}
    ivec2 sz=textureSize(gd,0);
    ivec2 tx=clamp(ivec2(floor((nc*0.5+0.5)*vec2(sz))),ivec2(0),sz-1);
    highp uvec4 b=uvec4(round(texelFetch(gd,tx,0)*255.0));
    highp float g=uintBitsToFloat(b.x|(b.y<<8u)|(b.z<<16u)|(b.w<<24u));
    if(!(g>0.0)){return 1.0;}
    return 1.0-clamp(-500.0*(df*(1.0/w-1.0/g)+0.0001),0.0,1.0);
}
highp float ground_visibility_tex(highp sampler2D gd,highp vec4 cl,highp float vh){
    if(cl.w<=0.0){return 1.0;}
    highp vec2 nc=cl.xy/cl.w;
    highp float df=vh/25.0,v=mln_ground_depth_opacity(gd,nc,cl.w,df);
    if(v>0.95){return 1.0;}
    return(v+mln_ground_depth_opacity(gd,nc+vec2(0.0,0.01),cl.w,df))*0.5;
}
#define ground_visibility(c,h) ground_visibility_tex(u_ground_depth,c,h)
"
    };
}
