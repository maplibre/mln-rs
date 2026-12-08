//! The engine's GLSL ES helpers, which every program's stages start with.

#[cfg(target_family = "wasm")]
macro_rules! gl_vertex_header {
    () => {
        "precision highp float;\n#define MLN_GL\n#define MLN_LOC(n)\n#define MLN_ELEM(buf) buf\n"
    };
}

#[cfg(not(target_family = "wasm"))]
macro_rules! gl_vertex_header {
    () => {
        "#ifdef GL_ES\nprecision highp float;\n#else\n#ifndef lowp\n#define lowp\n#endif\n#ifndef mediump\n#define mediump\n#endif\n#ifndef highp\n#define highp\n#endif\n#endif\n#define MLN_GL\n#define MLN_LOC(n)\n#define MLN_ELEM(buf) buf\n"
    };
}

#[cfg(target_family = "wasm")]
macro_rules! gl_fragment_header {
    () => {
        "#ifdef HIGHP_FRAGMENT\nprecision highp float;\n#else\nprecision mediump float;\n#endif\n#define MLN_GL\n#define MLN_LOC(n)\n#define MLN_ELEM(buf) buf\n"
    };
}

#[cfg(not(target_family = "wasm"))]
macro_rules! gl_fragment_header {
    () => {
        "#ifdef GL_ES\n#ifdef HIGHP_FRAGMENT\nprecision highp float;\n#else\nprecision mediump float;\n#endif\n#else\n#ifndef lowp\n#define lowp\n#endif\n#ifndef mediump\n#define mediump\n#endif\n#ifndef highp\n#define highp\n#endif\n#endif\n#define MLN_GL\n#define MLN_LOC(n)\n#define MLN_ELEM(buf) buf\n"
    };
}

/// The start of every program's vertex shader, after the version, the
/// defines and the engine's declarations: the engine's helpers, which any
/// program can use.
pub(crate) const PRELUDE_VERTEX: &str = mln_gfx::shader_es_vertex!(
    gl_vertex_header!(),
    r"const float PI=3.141592653589793;
vec2 unpack_float(float p){int i=int(p),v=i/256;return vec2(v,i-v*256);}
vec4 decode_color(vec2 e){return vec4(unpack_float(e.x)/255.0,unpack_float(e.y)/255.0);}
float unpack_mix_float(vec2 p,float t){return mix(p.x,p.y,t);}
vec4 unpack_mix_color(vec4 p,float t){return mix(decode_color(p.xy),decode_color(p.zw),t);}
#define GLOBE_POLE_NORTH_Y -32767.5
#define GLOBE_POLE_SOUTH_Y 32766.5
#ifdef PROJECTION_GLOBE
#define GLOBE_RADIUS 6371008.8
#define GLOBE_PI 3.1415926535897932384626433832795
#define GLOBE_ANCHOR 4096.0
float globeExpm1(float x){return abs(x)<0.01?x*(1.0+x*(0.5+x*(1.0/6.0+x*(1.0/24.0)))):exp(x)-1.0;}
float globeAtan(float x){float q=x*x;return abs(x)<0.05?x*(1.0-q*(1.0/3.0-q*(0.2-q/7.0))):atan(x);}
float globeTan(float a){float q=a*a;return abs(a)<0.1?a*(1.0+q*(1.0/3.0+q*(2.0/15.0))):tan(a);}
vec2 globeTurn(vec2 sc,float a){
    float q=a*a,s=a*(1.0-q/6.0*(1.0-q/20.0)),v=q*0.5*(1.0-q/12.0*(1.0-q/30.0));
    if(abs(a)>=0.1){float h=sin(a*0.5);s=sin(a);v=2.0*h*h;}
    return vec2(sc.y*s-sc.x*v,-sc.x*s-sc.y*v);
}
#ifdef MLN_PROJECTION
vec3 projectToSphere(vec2 tp,vec2 rp){
    vec2 d=tp-GLOBE_ANCHOR;
    vec4 an=MLN_PROJECTION.anchor_angles;
    float e=globeExpm1(d.y*MLN_PROJECTION.tile_mercator_coords.w*(-2.0*GLOBE_PI));
    vec2 lg=globeTurn(an.xy,d.x*MLN_PROJECTION.tile_mercator_coords.z*(2.0*GLOBE_PI));
    vec2 lt=globeTurn(an.zw,2.0*globeAtan(an.w*e/(2.0+(1.0+an.z)*e)));
    float cl=an.w+lt.y;
    vec3 o=vec3(lg.x*cl+an.x*lt.y,lt.x,lg.y*cl+an.y*lt.y);
    if(rp.y<GLOBE_POLE_NORTH_Y){o=vec3(0.0,1.0,0.0)-MLN_PROJECTION.anchor.xyz;}
    if(rp.y>GLOBE_POLE_SOUTH_Y){o=vec3(0.0,-1.0,0.0)-MLN_PROJECTION.anchor.xyz;}
    return o;
}
vec3 globeRotateVector(vec3 o,vec2 a){
    vec3 u=MLN_PROJECTION.anchor.xyz+o,r=normalize(vec3(u.z,0.0,-u.x)),p=normalize(cross(r,u));
    vec3 v=r*globeTan(a.x)+p*globeTan(a.y);
    float q=dot(v,v),l=sqrt(1.0+q);
    return o+(v-u*(q/(l+1.0)))/l;
}
float circumferenceRatioAtTileY(float y){
    float m=MLN_PROJECTION.tile_mercator_coords.y+MLN_PROJECTION.tile_mercator_coords.w*y;
    float t=exp(GLOBE_PI-m*GLOBE_PI*2.0);
    return(2.0*t)/(t*t+1.0);
}
float projectLineThickness(float y){
    float t=1.0/circumferenceRatioAtTileY(y),tr=MLN_PROJECTION.projection_transition;
    return tr<0.999?mix(1.0,t,tr):t;
}
float globeComputeClippingZ(vec3 o){return 1.0-(dot(o,MLN_PROJECTION.clipping_plane.xyz)+MLN_PROJECTION.anchor.w);}
vec3 globeElevate(vec3 o,float e){return o+(MLN_PROJECTION.anchor.xyz+o)*(e/GLOBE_RADIUS);}
vec4 interpolateProjection(vec2 p,vec3 so,float e){
    vec3 eo=globeElevate(so,e);
    vec4 g=MLN_PROJECTION.matrix*vec4(eo,1.0);
    g.z=globeComputeClippingZ(eo)*g.w-MLN_PROJECTION.depth_offset;
    float tr=MLN_PROJECTION.projection_transition;
    if(tr>0.999){return g;}
    vec4 f=MLN_PROJECTION.fallback_matrix*vec4(p,e,1.0),r=g;
    r.z=mix(0.0,g.z,clamp((tr-0.2)/0.8,0.0,1.0));
    r.xyw=mix(f.xyw,g.xyw,tr);
    if(p.y<GLOBE_POLE_NORTH_Y||p.y>GLOBE_POLE_SOUTH_Y){
        r=g;r.z=mix(g.z,100.0,pow(max((1.0-tr)/0.02,0.0),8.0));
    }
    return r;
}
vec4 interpolateProjectionFor3D(vec2 p,vec3 so,float e){
    vec4 g=MLN_PROJECTION.matrix*vec4(globeElevate(so,e),1.0);
    float tr=MLN_PROJECTION.projection_transition;
    if(tr>0.999){return g;}
    return mix(MLN_PROJECTION.fallback_matrix*vec4(p,e,1.0),g,tr);
}
vec4 projectTile(vec2 p){return interpolateProjection(p,projectToSphere(p+MLN_PROJECTION.translate,vec2(0.0)),0.0);}
float antimeridianClipX(vec2 p){return MLN_PROJECTION.tile_mercator_coords.z*8192.0>=1.0?p.x:0.0;}
vec4 projectTile(vec2 p,vec2 r){return interpolateProjection(p,projectToSphere(p+MLN_PROJECTION.translate,r),0.0);}
vec4 projectTileWithElevation(vec2 p,float e){return interpolateProjection(p,projectToSphere(p+MLN_PROJECTION.translate,vec2(0.0)),e);}
vec4 projectTileFor3D(vec2 p,float e){return interpolateProjectionFor3D(p,projectToSphere(p+MLN_PROJECTION.translate,p),e);}
vec4 applyLayerDepth(vec4 p){return p;}
#endif
#else
#ifdef MLN_PROJECTION
vec4 applyLayerDepth(vec4 p){
#ifdef CLIP_LAYER_DEPTH
    if(MLN_PROJECTION.depth_offset>0.0){p.z=(MLN_PROJECTION.depth_offset*2.0-1.0)*p.w;}
#endif
    return p;
}
vec4 projectTile(vec2 p){return applyLayerDepth(MLN_PROJECTION.matrix*vec4(p,0.0,1.0));}
vec4 projectTile(vec2 p,vec2 r){
    vec4 q=applyLayerDepth(MLN_PROJECTION.matrix*vec4(p,0.0,1.0));
    if(r.y<GLOBE_POLE_NORTH_Y||r.y>GLOBE_POLE_SOUTH_Y){q.z=-10000000.0;}
    return q;
}
vec4 projectTileWithElevation(vec2 p,float e){return MLN_PROJECTION.matrix*vec4(p,e,1.0);}
vec4 projectTileFor3D(vec2 p,float e){return MLN_PROJECTION.matrix*vec4(p,e,1.0);}
#endif
float projectLineThickness(float y){return 1.0;}
#endif
",
    mln_gfx::glsl_pattern_pos!(),
    mln_gfx::glsl_round_corner!(),
    mln_gfx::glsl_outline_corner!(),
    mln_gfx::glsl_unpack_opacity!(),
    mln_gfx::glsl_ground_visibility_tex!(),
    mln_gfx::glsl_fill_extrusion_shade!(),
    "\n#ifdef MLN_PROJECTION\n",
    mln_gfx::glsl_line_vertex!(),
    mln_gfx::glsl_symbol_vertex!(),
    mln_gfx::glsl_fill_extrusion_vertex!(),
    "\n#endif\n"
);

/// The start of every program's fragment shader, as [`PRELUDE_VERTEX`] is
/// of its vertex shader.
pub(crate) const PRELUDE_FRAGMENT: &str = mln_gfx::shader_es!(
    gl_fragment_header!(),
    r"const float PI=3.141592653589793;
out highp vec4 fragColor;
highp vec2 atlas_pos(highp vec2 o,highp vec2 d){return o+roundEven(d*16777216.0)/16777216.0;}
#ifdef PROJECTION_GLOBE
bool clippedAtAntimeridian(highp float x){return x<0.0||x>=8192.0;}
#endif
",
    mln_gfx::glsl_pattern_fragment!(),
    mln_gfx::glsl_line_fragment!(),
    mln_gfx::glsl_symbol_sdf_fragment!(),
    mln_gfx::glsl_fill_extrusion_shade!(),
);
