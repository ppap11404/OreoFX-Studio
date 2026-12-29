// SPDX-License-Identifier: GPL-3.0-only
// High-order transport, reaction and relighting. Storage flows from
// rkPredict -> correct -> advect. The latter always commits the canonical
// velocity, ink and material history, including the velocity.w oxygen deficit.
@group(0) @binding(25) var medium:texture_3d<f32>;
@group(0) @binding(26) var beams:texture_3d<f32>;
@group(0) @binding(27) var indirect:texture_3d<f32>;

// xyz inputs in simulation coordinates, overwritten in place. Reading the
// primary pressure buffer requires recomputing the requested projection.
@group(0) @binding(33) var<storage,read_write> probeSamples:array<vec4f>;
@compute @workgroup_size(64)
fn probeGas(@builtin(global_invocation_id) id:vec3u){
    let first=3u*id.x;
    if first+2u>=arrayLength(&probeSamples){return;}
    let point=probeSamples[first].xyz;
    let uv=clamp((point+1.)*0.5,vec3f(0.),vec3f(1.));
    let dye=textureSampleLevel(ink,filt,uv,0.);
    let flow=textureSampleLevel(field,filt,uv,0.);
    let parcel=textureSampleLevel(history,filt,uv,0.);
    let q=uv*f32(N)-0.5;
    let base=vec3i(floor(q));
    let f=fract(q);
    var pressureValue=0.;
    for(var k=0u;k<8u;k++){
        let bits=vec3i(i32(k&1u),i32((k>>1u)&1u),i32(k>>2u));
        let w=mix(1.-f,f,vec3f(bits));
        pressureValue+=pr(base+bits)*(w.x*w.y*w.z);
    }
    let spin=curl_at(vec3i(clamp(q,vec3f(0.),vec3f(f32(N)-1.))));
    probeSamples[first]=vec4f(flow.xyz,pressureValue);
    probeSamples[first+1u]=dye;
    probeSamples[first+2u]=vec4f(u.circulation.w*saturate(1.-flow.w),parcel.w,length(spin)*0.5*f32(N),length(flow.xyz));
}

// Third-order Runge-Kutta back/forward characteristic in texture space.
// World-space distance 2 spans the domain. Stop a trace at solid geometry.
fn trajectory(uv:vec3f,k1:vec3f,h:f32)->vec3f {
    let k2=textureSampleLevel(field,filt,uv+h*0.5*k1,0.).xyz;
    let k3=textureSampleLevel(field,filt,uv+h*(2.*k2-k1),0.).xyz;
    let destination=uv+h*((k1+k3)/6.+(2./3.)*k2);
    return select(destination,uv,wallBetween(uv,destination));
}
// Bound each characteristic segment in voxel units. Recompute velocity at
// its endpoint, so a high-speed trajectory can turn within a single frame.
// Atmospheric advection, back-error transport and final sampling use the
// very same integrator. Velocity itself is measured per frame, not per step.
fn adaptiveTrace(uv:vec3f,v0:vec3f,h:f32)->vec3f{
    let distance=length(v0)*abs(h)*f32(N);
    let n=u32(clamp(ceil(distance/u.adaptive.y),1.,u.adaptive.x));
    if n<=1u {return trajectory(uv,v0,h);}
    let dt=h/f32(n);
    var at=uv;
    var v1=v0;
    for(var i=0u;i<n;i++){
        let targetUV=trajectory(at,v1,dt);
        if all(at==targetUV){break;}
        at=targetUV;
        if i+1u<n{ v1=textureSampleLevel(field,filt,at,0.).xyz; }
    }
    return at;
}
@compute @workgroup_size(4,4,4)
fn rkPredict(@builtin(global_invocation_id) id:vec3u) {
    let pos=vec3i(id);
    let uv=(vec3f(id)+0.5)/f32(N);
    let departure=adaptiveTrace(uv,textureLoad(field,pos,0).xyz,-0.5);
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
    let forward=adaptiveTrace(uv,oldFlow.xyz,0.5);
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

// Subcell chemistry. One indirect workgroup per occupied 4³ block. The
// velocity projection uses the same divergence buffer *later*, after all
// parcels have consumed the reaction fraction at their departure points.
// No persistent higher-resolution arrays are needed for these 2³ samples.
var<workgroup> burnFlag:atomic<u32>;
@compute @workgroup_size(4,4,4)
fn scanFront(@builtin(global_invocation_id) id:vec3u,
             @builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32){
    if lane==0u{atomicStore(&burnFlag,0u);}
    workgroupBarrier();
    let xyz=vec3i(id);
    let old=textureLoad(ink,xyz,0);
    divergenceField[idx(xyz)]=0.;
    if old.z>0.0008 && old.x>0.001 && (old.y>0.014 || textureLoad(history,xyz,0).w>0.02){
        atomicOr(&burnFlag,1u);
    }
    workgroupBarrier();
    if lane==0u && atomicLoad(&burnFlag)!=0u{
        let slot=atomicAdd(&finePage.count,1u);
        finePage.words[slot]=tileKey(group);
    }
}
@compute @workgroup_size(1)
fn launchFront(){
    let count=atomicLoad(&finePage.count);
    fineWork[0]=min(count,1024u);
    fineWork[1]=(count+1023u)/1024u;
    fineWork[2]=1u;
}
@compute @workgroup_size(4,4,4)
fn resolveFront(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_id) lane:vec3u){
    let slot=group.x+1024u*group.y;
    if slot>=atomicLoad(&finePage.count){return;}
    let n=u32(N/4);
    let key=finePage.words[slot];
    let id=vec3u(key%n,key/n%n,key/(n*n))*4u+lane;
    let cell=vec3i(id);
    let previous=textureLoad(ink,cell,0);
    if previous.x<0.00025 || previous.z<0.0001 || solid(cell){return;}
    let uv=(vec3f(id)+0.5)/f32(N);
    let heat=textureLoad(history,cell,0).w*0.27;
    let omega=u.fuel.z*u.kinetics.y;
    let ignition=max(0.001,u.kinetics.x);
    var fuel=0.;
    var consumed=0.;
    for(var i=0u;i<8u;i++){
        let bit=vec3f(vec3u(i&1u,(i>>1u)&1u,i>>2u))-0.5;
        let x=uv+bit*(0.5/f32(N));
        let parcel=textureSampleLevel(ink,filt,x,0.);
        if parcel.z<0.0001{continue;}
        let gas=textureSampleLevel(field,filt,x,0.);
        // Resolve sheltered fuel and exposed contact sheets separately
        // before reducing the burned mass back into the parent cell.
        let gradient=abs(previous.x-parcel.x)/(0.075+parcel.x);
        let exposed=saturate(0.72-0.55*parcel.x+gradient*1.8);
        let preheat=max(0.,previous.y-parcel.y)*0.26*u.reactive.z;
        let reactionConstant=omega*(0.064+0.205*exposed);
        var available=0.78*u.circulation.w*saturate(1.-gas.w);
        var left=parcel.z;
        var temp=parcel.y+heat+preheat;
        let fast=temp>0.35 || gradient>0.19 || reactionConstant>0.26;
        let steps=select(2u,4u,fast);
        for(var j=0u;j<steps;j++){
            let rate=reactionConstant*smoothstep(0.034,0.40,temp/ignition);
            let mixture=min(1.8,available*1.28);
            let delta=min(available,left*(1.-exp(-rate*mixture/f32(steps))));
            temp+=delta*(0.66+0.55*exposed)*u.kinetics.z;
            left-=delta;
            available-=delta;
        }
        fuel+=parcel.z;
        consumed+=max(0.,parcel.z-left);
    }
    divergenceField[idx(cell)]=saturate(consumed/max(1e-5,fuel));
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
    if u.reactive.x>0.{
        let edge=(peak*peak*2.-sum.x*0.125);
        let scale=sqrt(f32(N)/128.);
        let occupiedFine=peak>0.033&&(sum.y>0.11*scale||sum.z>0.19*scale||edge>0.028*scale);
        let score=max(0.,edge)*6.2+sum.z*0.166+sum.y*0.056;
        markFine(id,occupiedFine,score/(1.+score));
    }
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

// Each extra pass exchanges radiance over successively scattered paths.
// Jacobi ping-pong bounds the gain and keeps the occupancy sentinel out
// of interpolation. Direct sun remains unblurred to retain self-shadowing.
@compute @workgroup_size(4,4,4)
fn diffuseFar(@builtin(global_invocation_id) id:vec3u){
    let uv=(vec3f(id)+0.5)*4./f32(N);
    let here=textureLoad(beams,vec3i(id),0);
    let density=textureLoad(medium,vec3i(id),0).x;
    if density<0.000001 || here.w<0.{
        textureStore(flowOut,vec3i(id),here);return;
    }
    var sum=vec3f(0.);
    var weights=0.;
    let sigma=max(u.pyro.z*u.ash.w,0.);
    let radius=clamp(0.043/(0.48+density),0.013,0.074);
    for(var j=0;j<6;j++){
        let axis=DIRECTION[j];
        let at=uv+axis*radius;
        let q=textureSampleLevel(beams,filt,at,0.);
        let opacity=mediumAt(at).x;
        let weight=exp(-sigma*radius*5.5*(density+opacity));
        let indirectSky=q.y*0.7+q.x*0.3;
        sum+=vec3f(indirectSky,q.z,max(0.,q.w))*weight;
        weights+=weight;
    }
    let scatter=(1.-exp(-density*1.9))*u.relief.x;
    let alpha=clamp(scatter*0.38,0.,0.64);
    let local=mix(here.yzw,sum/max(2.,weights),alpha);
    let fill=0.031*scatter*sum/max(2.,weights);
    textureStore(flowOut,vec3i(id),vec4f(here.x,max(local,here.yzw*0.88)+fill));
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

// Adaptive radiance source. The base field remains regular for pressure.
// Active combustion / smoke boundaries alone receive a second 2x lattice.
// An unassigned tile samples the continuous coarse field, including across
// boundaries. On oversubscription rank edge contrast, hot and reactive
// areas first. Static spatial hash breaks ties within priority strata. The
// workgroups can run in any order; atlas indices never select the winners.
struct FineTiles { count:atomic<u32>, words:array<u32> }
@group(0) @binding(29) var<storage,read_write> finePage:FineTiles;
@group(0) @binding(30) var<storage,read_write> fineWork:array<u32>;
struct Ranks { bins:array<atomic<u32>,4096>, threshold:atomic<u32>, cursor:atomic<u32> }
@group(0) @binding(35) var<storage,read_write> ranks:Ranks;
fn tileCount()->u32{return u32(N/4)*u32(N/4)*u32(N/4);}
fn fineCapacity()->u32{return (arrayLength(&finePage.words)-tileCount())/513u;}
fn tileKey(c:vec3u)->u32{return c.x+u32(N/4)*(c.y+u32(N/4)*c.z);}
fn markFine(id:vec3u,activeCell:bool,priority:f32){
    let q=tileKey(id);
    var rank=0u;
    if activeCell{
        var h=(q^(q>>16u))*2246822519u;
        h=(h^(h>>13u))*3266489917u;
        h=h^(h>>16u);
        let bucket=256u*min(15u,u32(priority*16.))+(h&255u);
        atomicAdd(&ranks.bins[bucket],1u);
        atomicAdd(&finePage.count,1u);
        rank=bucket+1u;
    }
    finePage.words[q]=rank;
}
@compute @workgroup_size(1)
fn launchFine(){
    let n=atomicLoad(&finePage.count);
    let capacity=fineCapacity();
    var selected=n;
    var threshold=1u;
    if n>capacity {
        selected=0u;
        threshold=4097u;
        for(var k=4096u;k>0u;k--){
            let amount=atomicLoad(&ranks.bins[k-1u]);
            if selected+amount>capacity{break;}
            selected+=amount;
            threshold=k;
        }
    }
    atomicStore(&ranks.threshold,threshold);
    atomicStore(&ranks.cursor,0u);
    fineWork[0]=selected;fineWork[1]=1u;fineWork[2]=1u;
}
@compute @workgroup_size(4,4,4)
fn compactFine(@builtin(global_invocation_id) id:vec3u){
    let q=tileKey(id);
    let rank=finePage.words[q];
    var slot=0u;
    if rank>=atomicLoad(&ranks.threshold){
        let j=atomicAdd(&ranks.cursor,1u);
        finePage.words[tileCount()+j]=q;
        slot=j+1u;
    }
    finePage.words[q]=slot;
}
fn fineAddr(slot:u32,id:vec3u)->u32{
    return tileCount()+fineCapacity()+slot*512u+id.x+8u*(id.y+8u*id.z);
}
@compute @workgroup_size(8,8,4)
fn resolveFine(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_id) k:vec3u){
    let q=finePage.words[tileCount()+group.x];
    let side=u32(N/4);
    let origin=vec3u(q%side,(q/side)%side,q/(side*side))*8u;
    for(var z=0u;z<2u;z++){
        let id=k+vec3u(0,0,4u*z);
        let uv=(vec3f(origin+id)+0.5)/(2.*f32(N));
        let a=textureSampleLevel(ink,filt,uv,0.);
        let tr=textureSampleLevel(history,filt,uv,0.);
        let d=tr.xyz-vec3f(ZERO_PATH);
        let axis=d*min(6.,1./max(0.001,length(d)))/f32(N);
        let along=textureSampleLevel(ink,filt,uv+axis,0.);
        let behind=textureSampleLevel(ink,filt,uv-axis,0.);
        let v=uv*2.-1.-d*0.67;
        let ripple=grains(v*(f32(N)/37.)).xyz-0.5;
        let wrinkle=ripple*1.43/f32(N);
        let crossSection=textureSampleLevel(ink,filt,uv+wrinkle,0.);
        let burn=smoothstep(0.08,0.52,a.y+a.z*0.32+tr.w*0.23);
        let high=mix(a,crossSection,0.60)+0.55*(a-0.5*(along+behind));
        let f=saturate(high.xyz);
        let flame=burn*f.z*(1.-f.x*0.55);
        let channel=vec4f(f.x,clamp(f.y+flame*0.11,0.,1.),f.z,high.w);
        finePage.words[fineAddr(group.x,id)]=pack4x8unorm(channel);
    }
}
fn fineRead(p:vec3u,original:vec4f)->vec4f{
    let slot=finePage.words[tileKey(p/8u)];
    if slot==0u{return original;}
    let v=unpack4x8unorm(finePage.words[fineAddr(slot-1u,p%8u)]);
    return v*v*vec4f(2.,3.0303,2.,2.);
}
fn sampleRefined(p:vec3f,coarse:vec4f,footprint:f32)->vec4f{
    if any(abs(p)>vec3f(0.997)){return coarse;}
    let c=clamp((1.+p)*f32(N)-0.5,vec3f(0.),vec3f(2.*f32(N)-1.001));
    let cell=vec3u(c);
    let fraction=fract(c);
    var result=vec4f(0.);
    for(var i=0u;i<8u;i++){
        let bits=vec3u(i&1u,(i>>1u)&1u,(i>>2u)&1u);
        let w=mix(1.-fraction,fraction,vec3f(bits));
        result+=fineRead(cell+bits,coarse)*(w.x*w.y*w.z);
    }
    let gain=0.79*u.reactive.x*(1.-0.82*smoothstep(0.75,3.6,footprint*f32(N)));
    return max(vec4f(0.),mix(coarse,result,gain));
}
