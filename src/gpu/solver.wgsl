// SPDX-License-Identifier: GPL-3.0-only
// High-order transport, reaction and relighting. Storage flows from
// rkPredict -> correct -> advect. The latter always commits the canonical
// velocity, ink and material history, including the velocity.w oxygen deficit.
@group(0) @binding(25) var medium:texture_3d<f32>;
@group(0) @binding(26) var beams:texture_3d<f32>;
@group(0) @binding(27) var indirect:texture_3d<f32>;

// Third-order Runge-Kutta back/forward characteristic in texture space.
// World-space distance 2 spans the domain. Stop a trace at solid geometry.
fn trajectory(uv:vec3f,k1:vec3f,h:f32)->vec3f {
    let k2=textureSampleLevel(field,filt,uv+h*0.5*k1,0.).xyz;
    let k3=textureSampleLevel(field,filt,uv+h*(2.*k2-k1),0.).xyz;
    let destination=uv+h*((k1+k3)/6.+(2./3.)*k2);
    return select(destination,uv,wallBetween(uv,destination));
}
@compute @workgroup_size(4,4,4)
fn rkPredict(@builtin(global_invocation_id) id:vec3u) {
    let pos=vec3i(id);
    let uv=(vec3f(id)+0.5)/f32(N);
    let departure=trajectory(uv,textureLoad(field,pos,0).xyz,-0.5);
    textureStore(inkOut,pos,textureSampleLevel(ink,filt,departure,0.));
    textureStore(flowOut,pos,textureSampleLevel(field,filt,departure,0.));
}

// BFECC corrects the source before the final advection. Clamping the final
// transported values (not these signed corrections) recovers bounds at the
// eight actual donor cells. The same operation applies to velocity and oxygen.
@compute @workgroup_size(4,4,4)
fn correct(@builtin(global_invocation_id) id:vec3u) {
    let pos=vec3i(id);
    let uv=(vec3f(id)+0.5)/f32(N);
    let oldInk=textureLoad(ink,pos,0);
    let oldFlow=textureLoad(field,pos,0);
    // Outside the plume there is no material to correct. Preserve the
    // carrier velocity for particles but avoid a reverse trace through air.
    if all(oldInk==vec4f(0.)) && oldFlow.w==0. {
        textureStore(inkOut,pos,oldInk);
        textureStore(flowOut,pos,oldFlow);
        return;
    }
    let forward=trajectory(uv,oldFlow.xyz,0.5);
    let gain=0.5*u.solver.y;
    let inkError=oldInk-textureSampleLevel(predicted,filt,forward,0.);
    let flowError=oldFlow-textureSampleLevel(transported,filt,forward,0.);
    textureStore(inkOut,pos,oldInk+gain*inkError);
    textureStore(flowOut,pos,oldFlow+gain*flowError);
}

// Curl averaged over a larger scale. Texture filtering keeps the two radii
// tied to the simulation size even at non-integral voxel distances.
fn curlBand(uv:vec3f,h:f32)->vec3f {
    let step=h/f32(N);
    let dx=textureSampleLevel(field,filt,uv+vec3f(step,0,0),0.).xyz-
           textureSampleLevel(field,filt,uv-vec3f(step,0,0),0.).xyz;
    let dy=textureSampleLevel(field,filt,uv+vec3f(0,step,0),0.).xyz-
           textureSampleLevel(field,filt,uv-vec3f(0,step,0),0.).xyz;
    let dz=textureSampleLevel(field,filt,uv+vec3f(0,0,step),0.).xyz-
           textureSampleLevel(field,filt,uv-vec3f(0,0,step),0.).xyz;
    return vec3f(dy.z-dz.y,dz.x-dx.z,dx.y-dy.x)*(0.5/h);
}
// Transfer circulation onto smaller folds where shear is resolved. A smooth
// tangential impulse is bounded in world units, then projected with all forces.
fn cascade(uv:vec3f,domain:vec3f,normal:vec3f,seed:vec3f,shear:f32)->vec3f {
    let radius=max(1.5,f32(N)/104.);
    let fine=curlBand(uv,radius);
    let broad=curlBand(uv,radius*2.65);
    let residual=fine-broad;
    let spin=cross(broad+residual*0.57,normal)*radius;
    let transfer=smoothstep(0.00055,0.012,length(residual)*radius+length(spin)*0.45);
    let subgrid=roll(domain*2.71+seed*0.125);
    return clamp(spin,vec3f(-0.017),vec3f(0.017))*0.18+
        (0.0004+0.003*transfer)*(0.36+0.64*shear)*subgrid;
}

const DIRECTION=array<vec3f,6>(vec3f(1,0,0),vec3f(-1,0,0),vec3f(0,1,0),
                              vec3f(0,-1,0),vec3f(0,0,1),vec3f(0,0,-1));
// One quarter-resolution cell covers 4^3 voxels. Eight trilinear reads
// include every contributor. A packed red value of 3/255 can exceed the
// raymarch cutoff even alone. Test below (3/255)/8 before companding.
@compute @workgroup_size(4,4,4)
fn gather(@builtin(global_invocation_id) id:vec3u) {
    var sum=vec3f(0.);
    var peak=0.;
    for(var i=0u;i<8u;i++){
        let bit=vec3f(vec3u(i&1u,(i>>1u)&1u,(i>>2u)&1u));
        let uv=(vec3f(id)*4.+1.+2.*bit)/f32(N);
        let value=textureSampleLevel(ink,filt,uv,0.);
        let flame=textureSampleLevel(history,filt,uv,0.).w;
        sum+=vec3f(value.x*value.x*2.,value.y*value.y*3.0303,flame);
        peak=max(peak,value.x);
    }
    textureStore(flowOut,vec3i(id),vec4f(sum*0.125,select(0.,1.,peak>0.001)));
}
fn mediumAt(uv:vec3f)->vec3f {
    return textureSampleLevel(medium,filt,uv,0.).xyz;
}
// Integrate the sun cone and hemispheric sky separately from the animated
// flame and electric radiance. No light is baked into a solver checkpoint.
@compute @workgroup_size(4,4,4)
fn incident(@builtin(global_invocation_id) id:vec3u) {
    let uv=(vec3f(id)+0.5)*4./f32(N);
    let source=textureLoad(medium,vec3i(id),0).xyz;
    let sigma=u.ash.w*u.pyro.z;
    let sun=u.sun.xyz;
    let axis=normalize(cross(sun,select(vec3f(0.,1.,0.),vec3f(1.,0.,0.),abs(sun.y)>0.96)));
    let side=cross(sun,axis);
    var shadow=0.;
    for(var i=1;i<=9;i++) {
        let j=f32(i);
        let d=0.00455*j*j;
        let center=uv+sun*d;
        let cone=u.vertical.w*d*0.073*(axis*cos(j*2.39996)+side*sin(j*2.39996));
        shadow+=(mediumAt(center).x+mediumAt(center+cone).x+mediumAt(center-cone).x)*
                (j*0.146-0.047);
    }
    var sky=0.;
    var hot=0.;
    for(var i=0;i<6;i++) {
        let d=DIRECTION[i];
        let near=mediumAt(uv+d*0.029);
        let far=mediumAt(uv+d*0.082);
        let trans=exp(-sigma*(0.45*source.x+1.8*near.x+1.72*far.x));
        sky+=trans*(1.+d.y*0.86);
        hot+=(near.y+0.28*near.z)*exp(-0.46*sigma*(near.x+source.x))+
            (far.y+0.22*far.z)*trans*0.84;
    }
    var discharge=0.;
    if u.arcOptions.x>0. && u.arcTint.w>0. {
        let arc=textureSampleLevel(arcField,filt,uv,0.).r;
        discharge=arc*arc;
    }
    textureStore(flowOut,vec3i(id),vec4f(exp(-sigma*shadow*1.37),sky/6.,hot/6.,discharge));
}
// Add a second, wider bounce of sky, self-emission and local discharge.
// A negative fourth component denotes guaranteed empty space. A one-brick
// dilation protects interpolation across brick faces, edges and corners.
@compute @workgroup_size(4,4,4)
fn diffuse(@builtin(global_invocation_id) id:vec3u) {
    let uv=(vec3f(id)+0.5)*4./f32(N);
    var empty=false;
    if u.relief.z>0. {
        var occupied=0.;
        for(var i=0u;i<8u;i++){
            let corner=vec3f(vec3u(i&1u,(i>>1u)&1u,(i>>2u)&1u))-0.5;
            occupied+=textureSampleLevel(medium,filt,uv+corner*(4./f32(N)),0.).w;
        }
        empty=occupied==0.;
    }
    let first=textureLoad(beams,vec3i(id),0);
    if u.relief.x<=0. {
        textureStore(flowOut,vec3i(id),vec4f(first.xyz,select(0.,-1.,empty)));
        return;
    }
    let local=textureLoad(medium,vec3i(id),0).x;
    let sigma=u.ash.w*u.pyro.z;
    var bounce=vec3f(0.);
    for(var i=0;i<6;i++) {
        let d=DIRECTION[i];
        let q=uv+d*0.065;
        let density=mediumAt(q).x;
        let visibility=exp(-sigma*(0.39*local+1.47*density));
        let a=textureSampleLevel(beams,filt,q,0.);
        let b=textureSampleLevel(beams,filt,uv+d*0.123,0.);
        bounce+=visibility*vec3f(a.x*0.44+a.y*0.56,a.z+b.z*0.38,a.w+0.44*b.w);
    }
    let strength=u.relief.x/6.;
    let ambient=first.y+strength*(1.-first.y)*bounce.x*0.48;
    let emitted=first.z+strength*bounce.y*0.38;
    textureStore(flowOut,vec3i(id),vec4f(first.x,ambient,emitted,select(bounce.z*strength,-1.,empty)));
}
// Keep ray samples on the original jittered lattice when crossing empty
// bricks. Choosing the face opposite eye follows decreasing ray distance.
// Negative distances postpone the next occupancy test inside a filled brick.
fn emptySteps(p:vec3f,eye:vec3f,ds:f32)->i32 {
    let brick=f32(N)/8.;
    let point=(p+1.)*brick;
    let cell=clamp(floor(point),vec3f(0.),vec3f(f32(N/4-1)));
    let empty=textureLoad(indirect,vec3i(cell),0).w<0.;
    let delta=select(cell+1.-point,point-cell,eye>vec3f(0.));
    let steps=select(vec3f(1e6),delta/max(abs(eye),vec3f(1e-7)),abs(eye)>vec3f(1e-7));
    let span=max(1,i32(min(min(steps.x,steps.y),steps.z)/(ds*brick)));
    return select(-span,span,empty);
}
// Recover attenuated gradients along and across the material path. Limit
// the residual relative to the local signal to avoid overshoot and ringing.
fn reconstruct(loc:vec3f,raw:vec4f,footprint:f32)->vec4f {
    let cell=2./f32(N);
    let support=1.-smoothstep(0.65,2.45,footprint/cell);
    if support<=0. { return raw; }
    var low=vec4f(0.);
    for(var i=0;i<6;i++) {
        low+=sampleInk(loc+DIRECTION[i]*cell);
    }
    let residual=raw-low/6.;
    let limited=clamp(residual, -0.30*raw,0.37*raw);
    return raw+u.relief.y*support*limited*0.72;
}
