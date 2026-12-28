// SPDX-License-Identifier: GPL-3.0-only
// Quadratic B-spline transfer. Momentum accumulation is order-independent.
// Positions are in cell space. Gradients store the difference per cell.
struct Settings {
    side:u32, count:u32, pic_flip:f32, affine:f32,
    projection:f32, correction:f32, timestep:f32, unused:f32,
}
struct Point {
    pos:vec4f, vel:vec4f, x:vec4f, y:vec4f, z:vec4f,
}
struct Sums { mass:atomic<i32>, x:atomic<i32>, y:atomic<i32>, z:atomic<i32> }
struct Node { v:vec4f, divergence:f32, p:f32, q:f32, pad:f32 }
struct List { count:atomic<u32>, indices:array<u32> }
@group(0) @binding(0) var<uniform> cfg:Settings;
@group(0) @binding(1) var<storage,read_write> parts:array<Point>;
@group(0) @binding(2) var<storage,read_write> acc:array<Sums>;
@group(0) @binding(3) var<storage,read_write> cells:array<Node>;
@group(0) @binding(4) var<storage,read_write> work:List;
@group(0) @binding(5) var<storage,read_write> dispatch:array<u32>;
const UNIT=65536.;
fn weights(x:vec3f)->mat3x3f {
    let d=x-vec3f(1.);
    return mat3x3f(0.5*(1.5-x)*(1.5-x),0.75-d*d,0.5*(x-0.5)*(x-0.5));
}
fn idx(x:vec3u)->u32 {return x.x+cfg.side*(x.y+cfg.side*x.z);}
@compute @workgroup_size(64)
fn deposit(@builtin(global_invocation_id) tid:vec3u) {
    if tid.x>=cfg.count{return;}
    let pt=parts[tid.x];
    let o=vec3u(pt.pos.xyz-0.5);
    let d=pt.pos.xyz-vec3f(o);
    let w=weights(d);
    for(var z=0u;z<3u;z++){ for(var y=0u;y<3u;y++){for(var x=0u;x<3u;x++){
        let weight=w[x].x*w[y].y*w[z].z;
        let m=round(UNIT*weight*pt.pos.w);
        if m<1.{continue;}
        let j=vec3u(x,y,z);
        let q=idx(o+j);
        let delta=vec3f(j)-d;
        let affine=vec3f(dot(pt.x.xyz,delta),dot(pt.y.xyz,delta),dot(pt.z.xyz,delta));
        let v=vec3i(round(clamp(pt.vel.xyz+affine*cfg.affine,vec3f(-0.5),vec3f(0.5))*m));
        if atomicAdd(&acc[q].mass,i32(m))==0 {
            let i=atomicAdd(&work.count,1u);work.indices[i]=q;
        }
        atomicAdd(&acc[q].x,v.x);atomicAdd(&acc[q].y,v.y);atomicAdd(&acc[q].z,v.z);
    }}}
}
@compute @workgroup_size(1)
fn prepare() {
    dispatch[0]=(atomicLoad(&work.count)+63u)/64u;dispatch[1]=1u;dispatch[2]=1u;
}
fn momentum(q:u32)->vec3f {
    return vec3f(f32(atomicLoad(&acc[q].x)),f32(atomicLoad(&acc[q].y)),f32(atomicLoad(&acc[q].z)));
}
fn raw(q:u32)->vec3f {
    return momentum(q)/max(1.,f32(atomicLoad(&acc[q].mass)));
}
fn old(q:u32,v:vec3f)->vec3f{
    if atomicLoad(&acc[q].mass)<48 {return v;}
    return raw(q);
}
@compute @workgroup_size(64)
fn divergence(@builtin(global_invocation_id) tid:vec3u){
    if tid.x>=atomicLoad(&work.count){return;}
    let q=work.indices[tid.x];
    let n=cfg.side;
    let val=raw(q);
    let density=f32(atomicLoad(&acc[q].mass))/UNIT;
    let div=0.5*(old(q+1u,val).x-old(q-1u,val).x+
        old(q+n,val).y-old(q-n,val).y+old(q+n*n,val).z-old(q-n*n,val).z);
    // Free surface: zero air pressure. A bounded density correction prevents clumping.
    let rhs=clamp(div-cfg.correction*clamp(density*0.125-1.,0.,2.)/cfg.timestep,-0.08,0.08);
    cells[q]=Node(vec4f(val,density),rhs,0.,0.,0.);
}
fn pressure(q:u32,odd:bool)->f32 {
    if atomicLoad(&acc[q].mass)<48 {return 0.;}
    if odd{return cells[q].q;}
    return cells[q].p;
}
fn jacobi(t:u32,odd:bool) {
    if t>=atomicLoad(&work.count){return;}
    let q=work.indices[t];
    let n=cfg.side;
    let val=(pressure(q-1u,odd)+pressure(q+1u,odd)+pressure(q-n,odd)+pressure(q+n,odd)+
        pressure(q-n*n,odd)+pressure(q+n*n,odd)-cells[q].divergence)/6.;
    if odd{cells[q].p=val;}else{cells[q].q=val;}
}
@compute @workgroup_size(64)
fn even_pass(@builtin(global_invocation_id) tid:vec3u){jacobi(tid.x,false);}
@compute @workgroup_size(64)
fn odd_pass(@builtin(global_invocation_id) tid:vec3u){jacobi(tid.x,true);}
@compute @workgroup_size(64)
fn projection(@builtin(global_invocation_id) tid:vec3u){
    if tid.x>=atomicLoad(&work.count){return;}
    let q=work.indices[tid.x];
    let n=cfg.side;
    let g=0.5*vec3f(pressure(q+1u,false)-pressure(q-1u,false),
        pressure(q+n,false)-pressure(q-n,false),pressure(q+n*n,false)-pressure(q-n*n,false));
    let v=cells[q].v;
    cells[q].v=vec4f(v.xyz-clamp(g*cfg.projection,vec3f(-0.022),vec3f(0.022)),v.w);
}
@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) tid:vec3u) {
    if tid.x>=cfg.count{return;}
    var pt=parts[tid.x];
    let o=vec3u(pt.pos.xyz-0.5);
    let d=pt.pos.xyz-vec3f(o);
    let w=weights(d);
    var pic=vec3f(0.);var diff=vec3f(0.);
    var ax=vec3f(0.);var ay=vec3f(0.);var az=vec3f(0.);
    var total=0.;
    for(var z=0u;z<3u;z++){ for(var y=0u;y<3u;y++){for(var x=0u;x<3u;x++){
        let a=w[x].x*w[y].y*w[z].z;
        let j=vec3u(x,y,z);
        let q=idx(o+j);
        if atomicLoad(&acc[q].mass)<48 {continue;}
        let gv=cells[q].v.xyz;
        pic+=a*gv;diff+=a*(gv-raw(q));
        let delta=4.*a*(vec3f(j)-d);
        ax+=delta*gv.x;ay+=delta*gv.y;az+=delta*gv.z;
        total+=a;
    }}}
    if total<0.01{return;}
    let v=mix(pic/total,pt.vel.xyz+diff/total,cfg.pic_flip);
    pt.vel=vec4f(v,1.);
    pt.x=vec4f(clamp(ax/total,vec3f(-0.09),vec3f(0.09)),0.);
    pt.y=vec4f(clamp(ay/total,vec3f(-0.09),vec3f(0.09)),0.);
    pt.z=vec4f(clamp(az/total,vec3f(-0.09),vec3f(0.09)),0.);
    parts[tid.x]=pt;
}
