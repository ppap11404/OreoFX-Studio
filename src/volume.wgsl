struct Settings {
    time: vec4f, motion: vec4f, camera: vec4f, flame: vec4f, ash: vec4f, look: vec4f,
    sources: array<vec4f,56>
}
@group(0) @binding(0) var<uniform> u: Settings;
@group(0) @binding(1) var filt: sampler;
@group(0) @binding(2) var field: texture_3d<f32>;
@group(0) @binding(3) var ink: texture_3d<f32>;
@group(0) @binding(4) var flowOut: texture_storage_3d<rgba16float,write>;
@group(0) @binding(5) var inkOut: texture_storage_3d<rgba16float,write>;
@group(0) @binding(6) var<storage,read> pressure: array<vec2f>;
@group(0) @binding(7) var<storage,read_write> next: array<vec2f>;
@group(0) @binding(8) var<storage,read_write> image: array<u32>;
const N=112;
const cell=2.0/f32(N);
fn hash(p:vec3f)->f32{
    var h=fract(p*vec3f(0.1031,0.1030,0.0973));
    h+=dot(h,h.yzx+33.33);
    return fract((h.x+h.y)*h.z);
}
fn noise(p:vec3f)->f32{
    let q=floor(p);
    let d=fract(p);
    let f=d*d*(3.-2.*d);
    let x=vec3f(1,0,0);let y=x.zxy;let z=x.yzx;
    return mix(mix(mix(hash(q),hash(q+x),f.x),mix(hash(q+y),hash(q+x+y),f.x),f.y),
               mix(mix(hash(q+z),hash(q+x+z),f.x),mix(hash(q+y+z),hash(q+x+y+z),f.x),f.y),f.z);
}
fn edge(p:vec3f)->f32{
    let a=abs(p);
    return 1.-smoothstep(0.84,0.995,max(max(a.x,a.y),a.z));
}
// Semi-Lagrangian backtrace in world units. Ink holds smoke, heat and a passive tracer.
@compute @workgroup_size(4,4,4)
fn advect(@builtin(global_invocation_id) gid:vec3u){
    let ij=vec3i(gid);
    let t=u.time.x;
    let uv=(vec3f(gid)+0.5)/f32(N);
    let p=uv*2.-1.;
    let v0=textureLoad(field,ij,0).xyz;
    let mid=textureSampleLevel(field,filt,uv-v0*0.25,0.).xyz;
    let foot=uv-mid*0.5;
    var vel=textureSampleLevel(field,filt,foot,0.).xyz*0.944;
    var dye=textureSampleLevel(ink,filt,foot,0.);
    if t==0. {vel=vec3f(0);dye=vec4f(0);}
    dye*=vec4f(1.-0.019*u.motion.w,0.948,0.992,0.98);
    let q=p*13.+u.time.z%373.+vec3f(0,-t*0.21,t*0.08);
    let swirl=sin(q.yzx+1.7*cos(q.zxy*1.3))+0.64*cos(q.zxy*2.33+2.*sin(q.yzx*2.));
    vel+=u.motion.y*swirl*0.0027*(0.1+min(1.,dye.x+dye.y));
    vel+=vec3f(u.motion.z*0.0018,u.motion.x*min(1.,dye.x*0.7+dye.y)*0.0024,0.);
    if t<13. {
        let fade=1.-smoothstep(5.,13.,t);
        var src=0.;var impulse=vec3f(0);var amount=0.;
        for(var i=0;i<56;i+=2){
            let a=u.sources[i];let b=u.sources[i+1];
            // Feed a tapered trail from the shared origin to each advancing lobe.
            let axis=a.xyz-vec3f(0.,-0.36,0.);
            let h=clamp(dot(p-a.xyz,axis)/max(dot(axis,axis),0.00001),-0.93,0.);
            let trail=select(0.,u.look.y,i>=26);
            let radius=a.w*mix(1.,0.52-h*1.46,trail);
            let rel=(p-a.xyz-axis*h*trail)/radius;
            let w=max(0.,1.-dot(rel,rel)*0.52);
            let s=w*w*b.w*(1.+h*trail*0.23);
            src=max(src,s);
            impulse+=s*(b.xyz+rel*(0.006-0.004*trail));
            amount+=s;
        }
        if amount>0.{
            let grain=noise(p*26.+u.time.z%47.);
            let m=fade*src*(0.48+grain*0.97);
            let hot=1.-smoothstep(4.,12.,t);
            dye=max(dye,vec4f(m*1.12,m*1.55*hot,m*grain,m));
            vel=mix(vel,impulse/amount,min(1.,amount*2.3)*fade*0.82);
        }
    }
    if p.y< -0.39 {vel.y=max(vel.y,0.);}
    let mask=edge(p)*smoothstep(-0.54,-0.39,p.y);
    textureStore(flowOut,ij,vec4f(vel*mask,0.));
    textureStore(inkOut,ij,dye*mask);
}
const X=vec3i(1,0,0);const Y=vec3i(0,1,0);const Z=vec3i(0,0,1);
fn v(p:vec3i)->vec3f{return textureLoad(field,clamp(p,vec3i(0),vec3i(N-1)),0).xyz;}
fn idx(p:vec3i)->i32{
    let c=clamp(p,vec3i(0),vec3i(N-1));return (c.z*N+c.y)*N+c.x;
}
fn pr(p:vec3i)->f32{return pressure[idx(p)].x;}
@compute @workgroup_size(4,4,4)
fn divergence(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let div=0.5*((v(p+X)-v(p-X)).x+(v(p+Y)-v(p-Y)).y+(v(p+Z)-v(p-Z)).z);
    next[idx(p)]=vec2f(0.,div);
}
@compute @workgroup_size(4,4,4)
fn jacobi(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);let b=pressure[idx(p)].y;
    let sum=pr(p+X)+pr(p-X)+pr(p+Y)+pr(p-Y)+pr(p+Z)+pr(p-Z);
    next[idx(p)]=vec2f((sum-b)/6.,b);
}
@compute @workgroup_size(4,4,4)
fn project(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let grad=0.5*vec3f(pr(p+X)-pr(p-X),pr(p+Y)-pr(p-Y),pr(p+Z)-pr(p-Z));
    textureStore(flowOut,p,vec4f(v(p)-grad,0.));
}
fn sampleInk(p:vec3f)->vec4f{return textureSampleLevel(ink,filt,0.5*p+0.5,0.);}
fn shade(p:vec3f)->f32{
    let sun=vec3f(-0.56,0.78,0.28);
    var occlusion=0.;
    for(var j=1;j<=5;j++){
        let d=f32(j*j)*0.018;
        occlusion+=sampleInk(p+sun*d).x*(0.12+0.32*f32(j));
    }
    return exp(-occlusion*1.55*u.ash.w);
}
@compute @workgroup_size(8,8)
fn render(@builtin(global_invocation_id) id:vec3u){
    let n=u32(u.time.y);let t=u.time.x;
    let uv=(vec2f(id.xy)+0.5)/u.time.y*2.-1.;
    let az=u.camera.x;let el=u.camera.y;
    let right=vec3f(cos(az),0.,-sin(az));
    let eye=vec3f(sin(az)*cos(el),sin(el),cos(az)*cos(el));
    let up=cross(eye,right);
    let start=(right*uv.x-up*(uv.y-u.camera.w))/u.camera.z;
    var alpha=0.;var rgb=vec3f(0);
    let stepSize=select(0.014,0.009,n>=512u);
    let seed=(u.time.z%127.)*0.21;
    let endFade=1.-smoothstep(23.,59.,t);
    let drift=vec3f(t*u.motion.z*0.004,t*0.011*u.motion.x,0.);
    for(var dist=1.68;dist> -1.68;dist-=stepSize){
        let p=start+eye*dist;
        if any(abs(p)>vec3f(1.)) {continue;}
        let m=sampleInk(p);
        if m.x+m.y<0.0002{continue;}
        let q=(p-drift)*7.+seed;
        let warp=vec3f(noise(q),noise(q+19.),noise(q+41.))-0.5;
        let f=q*2.34+warp*2.4;
        let fold=vec3f(noise(f),noise(f+13.),noise(f-8.))-0.5;
        let g=f*1.85+fold*2.0;
        let fine=vec3f(noise(g),noise(g+23.),noise(g+71.))-0.5;
        let micro=noise(g*2.14+fine*1.32)-0.5;
        let loc=p+(warp*0.112+fold*0.052+fine*0.029+micro*0.018)*u.time.w;
        let s=sampleInk(loc);
        let detail=fold.x*0.31+fine.x*0.29+micro*0.23+(noise(g*4.37)-0.5)*0.17;
        let grain=max(0.,1.+(detail*5.2+warp.y*1.2)*u.time.w);
        let density=max(0.,s.x*(0.22+grain*0.78)-0.055)*endFade*smoothstep(0.,0.025,m.x);
        let heat=s.y*max(0.,0.44+grain*0.56+detail*2.7*u.time.w)*u.flame.w;
        let fire=smoothstep(0.25,0.83,heat);
        let ext=density*(u.ash.w*10.+fire*13.);
        if ext<0.001 {continue;}
        let light=shade(loc);
        let ambient=(0.25+light*1.09)*u.look.x;
        let soot=u.ash.xyz*ambient*(0.78+0.22*grain);
        let hot=mix(u.flame.xyz*mix(vec3f(0.55,0.4,0.32),vec3f(1.),smoothstep(0.6,1.48,heat)),vec3f(1.,0.96,0.84),smoothstep(1.4,2.5,heat));
        let color=soot*(1.-fire)+hot*(fire*1.58+0.08*heat*heat);
        let a=(1.-alpha)*(1.-exp(-ext*stepSize));
        rgb+=a*color;alpha+=a;
        if alpha>0.998 {break;}
    }
    let col=rgb/max(alpha,0.00001);
    image[id.x+id.y*n]=pack4x8unorm(vec4f(col,alpha));
}
