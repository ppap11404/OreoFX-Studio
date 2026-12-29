// SPDX-License-Identifier: GPL-3.0-only

struct Settings {
    time: vec4f, motion: vec4f, camera: vec4f, flame: vec4f, ash: vec4f, look: vec4f,
    ember:vec4f, core:vec4f, pyro:vec4f, accents:vec4f,
    wave:vec4f, stages:array<vec4f,3*STAGE_WORDS>, detail:vec4f, arcTint:vec4f, arcOptions:vec4f, vapor:vec4f,
    fuel:vec4f, circulation:vec4f, center:vec4f, breeze:vec4f, axis:vec4f,
    horizontal:vec4f, vertical:vec4f, eye:vec4f, sun:vec4f,
    solver:vec4f, relief:vec4f, reactive:vec4f, sunColor:vec4f, skyColor:vec4f, groundColor:vec4f,
    adaptive:vec4f, kinetics:vec4f, optical:vec4f,
    jets:array<vec4f,36>, procedural:array<vec4f,PROC_WORDS>
}
@group(0) @binding(0) var<uniform> u: Settings;
@group(0) @binding(1) var filt: sampler;
@group(0) @binding(2) var field: texture_3d<f32>;
@group(0) @binding(3) var ink: texture_3d<f32>;
@group(0) @binding(4) var flowOut: texture_storage_3d<rgba16float,write>;
@group(0) @binding(5) var inkOut: texture_storage_3d<rgba16float,write>;
@group(0) @binding(6) var<storage,read> pressure: array<f32>;
@group(0) @binding(7) var<storage,read_write> next: array<f32>;
@group(0) @binding(8) var<storage,read_write> image: array<u32>;
@group(0) @binding(9) var packed: texture_storage_3d<rgba8unorm,write>;
@group(0) @binding(10) var pattern: texture_3d<f32>;
@group(0) @binding(11) var wrap: sampler;
@group(0) @binding(12) var<storage,read_write> lighting:array<vec4f>;
@group(0) @binding(13) var<storage,read_write> blurred:array<vec4f>;
@group(0) @binding(14) var predicted:texture_3d<f32>;
@group(0) @binding(15) var<storage,read_write> divergenceField:array<f32>;
@group(0) @binding(16) var transported:texture_3d<f32>;
// Short material trajectories and recent heat release travel with the ink.
@group(0) @binding(17) var history:texture_3d<f32>;
@group(0) @binding(18) var historyOut:texture_storage_3d<rgba16float,write>;
@group(0) @binding(19) var packedHistory:texture_storage_3d<rgba8unorm,write>;
@group(0) @binding(21) var<storage,read> strands:array<vec4f>;
@group(0) @binding(22) var arcField:texture_3d<f32>;
@group(0) @binding(20) var<storage,read> cells:array<u32>;
@group(0) @binding(23) var<storage,read_write> profileOut:array<vec4u>;
@group(0) @binding(24) var<storage,read_write> coarseFlow:array<vec4f>;
@group(0) @binding(28) var<storage,read> wetField:array<vec4f>;
const N=GRID_SIZE;
override HIGH_ORDER:bool=false;
// Read projected velocities in world units per frame. Filter over each
// coarse cell so individual vortices can entrain particles outside dense smoke.
@compute @workgroup_size(4,4,4)
fn sampleFlow(@builtin(global_invocation_id) id:vec3u) {
    let center=(vec3f(id)+0.5)/f32(FLOW_RES);
    var vel=vec3f(0.);
    for(var i=0u;i<8u;i++){
        let d=vec3f(vec3u(i&1u,(i>>1u)&1u,(i>>2u)&1u))-0.5;
        vel+=textureSampleLevel(field,filt,center+d/(2.*f32(FLOW_RES)),0.).xyz;
    }
    coarseFlow[id.x+u32(FLOW_RES)*(id.y+u32(FLOW_RES)*id.z)]=vec4f(vel*0.125,textureSampleLevel(ink,filt,center,0.).y);
}
fn occupied(p:vec3i)->bool{
    let i=u32(idx(p));
    return (cells[1u+(i>>5u)] & (1u<<(i&31u)))!=0u;
}
fn mesh_power(p:vec3i)->f32{
    if (cells[0]&4u)==0u{return select(0.,u.accents.w,occupied(p));}
    let i=u32(idx(p));
    let value=cells[1u+u32(N*N*N)/32u+(i>>2u)];
    return f32((value>>((i&3u)*8u))&255u)/25.5;
}
fn solid(p:vec3i)->bool{return (cells[0]&1u)!=0u && occupied(p);}
fn wallBetween(a:vec3f,b:vec3f)->bool{
    if (cells[0]&1u)==0u{return false;}
    let n=max(1,i32(ceil(length(b-a)*f32(N)*1.2)));
    for(var i=0;i<=n;i++){
        if occupied(vec3i(mix(a,b,f32(i)/f32(n))*f32(N))){return true;}
    }
    return false;
}
fn slide(p:vec3i,vel:vec3f)->vec3f{
    if (cells[0]&1u)==0u{return vel;}
    if occupied(p){return vec3f(0);}
    var v1=vel;
    if occupied(p+vec3i(1,0,0)){v1.x=min(v1.x,0.);}
    if occupied(p-vec3i(1,0,0)){v1.x=max(v1.x,0.);}
    if occupied(p+vec3i(0,1,0)){v1.y=min(v1.y,0.);}
    if occupied(p-vec3i(0,1,0)){v1.y=max(v1.y,0.);}
    if occupied(p+vec3i(0,0,1)){v1.z=min(v1.z,0.);}
    if occupied(p-vec3i(0,0,1)){v1.z=max(v1.z,0.);}
    return v1;
}
const ZERO_PATH=128./255.;
fn shoulder(x:f32,knee:f32,span:f32)->f32{
    let e=max(0.,x-knee);
    return min(x,knee)+e/(1.+e/span);
}
fn edge(p:vec3f)->f32{
    let a=abs(p);
    return 1.-smoothstep(0.84,0.995,max(max(a.x,a.y),a.z));
}
// Bake a tileable multi-scale cellular field and independent turbulence channels.
fn rnd3(p:vec3i,period:i32)->vec3f{
    let a=vec3u((p+period)%period);
    var n=(a.x*1597334677u)^(a.y*3812015801u)^(a.z*2798796415u);
    n=(n^(n>>16u))*2246822519u;
    n=(n^(n>>13u))*3266489917u;
    n=n^(n>>16u);
    return vec3f(vec3u(n,n>>10u,n>>20u)&vec3u(1023u))/1023.;
}
fn cellular(uv:vec3f,period:i32)->f32{
    let scaled=uv*f32(period);let q=vec3i(floor(scaled));let f=fract(scaled);
    var d=3.;
    for(var z= -1;z<=1;z++){
        for(var y= -1;y<=1;y++){
            for(var x= -1;x<=1;x++){
                let ix=vec3i(x,y,z);
                let rel=vec3f(ix)+rnd3(q+ix,period)-f;
                d=min(d,dot(rel,rel));
            }
        }
    }
    return 1.-sqrt(d);
}
fn band(uv:vec3f,period:i32)->vec3f{
    let a=uv*f32(period);
    let i=vec3i(floor(a));let f=smoothstep(vec3f(0),vec3f(1),fract(a));
    return mix(mix(mix(rnd3(i,period),rnd3(i+X,period),f.x),mix(rnd3(i+Y,period),rnd3(i+X+Y,period),f.x),f.y),
               mix(mix(rnd3(i+Z,period),rnd3(i+Z+X,period),f.x),mix(rnd3(i+Y+Z,period),rnd3(i+X+Y+Z,period),f.x),f.y),f.z);
}
@compute @workgroup_size(4,4,4)
fn bake(@builtin(global_invocation_id) gid:vec3u){
    let x=(vec3f(gid)+0.5)/128.;
    let balls=0.74*cellular(x,8)+0.26*cellular(x,16);
    let bands=band(x,8)*0.61+band(x,16)*0.26+band(x,32)*0.13;
    textureStore(packed,vec3i(gid),vec4f(bands,balls));
}
fn grains(p:vec3f)->vec4f{return textureSampleLevel(pattern,wrap,p,0.);}
fn curl_at(p:vec3i)->vec3f{
    let dx=v(p+X)-v(p-X);let dy=v(p+Y)-v(p-Y);let dz=v(p+Z)-v(p-Z);
    return 0.5*vec3f(dy.z-dz.y,dz.x-dx.z,dx.y-dy.x);
}
fn confinement(p:vec3i)->vec3f{
    let grad=vec3f(length(curl_at(p+X))-length(curl_at(p-X)),
                   length(curl_at(p+Y))-length(curl_at(p-Y)),
                   length(curl_at(p+Z))-length(curl_at(p-Z)));
    return cross(grad/max(length(grad),0.0002),curl_at(p));
}
@compute @workgroup_size(4,4,4)
fn snapshot(@builtin(global_invocation_id) gid:vec3u){
    let f=textureLoad(ink,vec3i(gid),0);
    let h=textureLoad(history,vec3i(gid),0);
    textureStore(packedHistory,vec3i(gid),vec4f(h.xyz*1.5+ZERO_PATH,h.w));
    // Square-root companding keeps weak smoke in RGBA8.
    textureStore(packed,vec3i(gid),sqrt(max(vec4f(0),f*vec4f(0.5,0.33,0.5,0.5))));
}
// First leg of a limited MacCormack transport. The reverse leg must sample a
// complete predicted volume, so injection happens only in the second pass.
@compute @workgroup_size(4,4,4)
fn predict(@builtin(global_invocation_id) gid:vec3u){
    let uv=(vec3f(gid)+0.5)/f32(N);
    let v0=textureLoad(field,vec3i(gid),0).xyz;
    let mid=textureSampleLevel(field,filt,uv-v0*0.25,0.).xyz;
    let targetPos=uv-mid*0.5;
    let foot=select(targetPos,uv,wallBetween(uv,targetPos));
    textureStore(inkOut,vec3i(gid),textureSampleLevel(ink,filt,foot,0.));
    textureStore(flowOut,vec3i(gid),textureSampleLevel(field,filt,foot,0.));
}
// Curl of a vector potential produces rotating eddies without a local source term.
fn roll(q:vec3f)->vec3f{
    let h=0.018;
    let dx=grains(q+vec3f(h,0.,0.)).xyz-grains(q-vec3f(h,0.,0.)).xyz;
    let dy=grains(q+vec3f(0.,h,0.)).xyz-grains(q-vec3f(0.,h,0.)).xyz;
    let dz=grains(q+vec3f(0.,0.,h)).xyz-grains(q-vec3f(0.,0.,h)).xyz;
    return vec3f(dy.z-dz.y,dz.x-dx.z,dx.y-dy.x);
}
// PROCEDURAL_VOLUME
// SOLVER_VOLUME
@compute @workgroup_size(4,4,4)
fn advect(@builtin(global_invocation_id) gid:vec3u){
    let ij=vec3i(gid);
    if solid(ij){
        textureStore(flowOut,ij,vec4f(0));textureStore(historyOut,ij,vec4f(0));textureStore(inkOut,ij,vec4f(0));return;
    }
    let t=u.time.x;
    let uv=(vec3f(gid)+0.5)/f32(N);
    let p=uv*2.-1.;
    var vel=vec3f(0);var dye=vec4f(0);
    var path=vec3f(0);var reaction=0.;
    var deficit=0.;
    let advanced=HIGH_ORDER;
    let curlPower=shoulder(u.motion.y*u.accents.y,1.8,2.4);
    if t>0.{
        let v0=textureLoad(field,ij,0).xyz;
        var mid=vec3f(0.);
        var foot=uv;
        if advanced {
            foot=adaptiveTrace(uv,v0,-0.5);
            mid=(uv-foot)*2.;
            let parcel=textureSampleLevel(transported,filt,foot,0.);
            vel=parcel.xyz;
            deficit=saturate(parcel.w)*exp(-0.012*u.solver.w);
            dye=textureSampleLevel(predicted,filt,foot,0.);
        } else {
            mid=textureSampleLevel(field,filt,uv-v0*0.25,0.).xyz;
            foot=select(uv-mid*0.5,uv,wallBetween(uv,uv-mid*0.5));
            vel=textureLoad(transported,ij,0).xyz;
            dye=textureLoad(predicted,ij,0);
        }
        if dye.x>0.001 {
            let prev=textureSampleLevel(history,filt,foot,0.);
            reaction=prev.w*0.73;
            let lo=vec3i(floor(foot*f32(N)-0.5));
            var mn=vec4f(10.);var mx=vec4f(0);
            var vmin=select(vel,vec3f(10.),advanced);
            var vmax=select(vel,vec3f(-10.),advanced);
            var lowDebt=1.;var highDebt=0.;
            var refinedConsumption=0.;
            let fraction=fract(foot*f32(N)-0.5);
            for(var j=0;j<8;j++){
                let a=lo+vec3i(j&1,(j>>1u)&1,(j>>2u)&1);
                let val=textureLoad(ink,clamp(a,vec3i(0),vec3i(N-1)),0);
                mn=min(mn,val);mx=max(mx,val);
                let flow=textureLoad(field,clamp(a,vec3i(0),vec3i(N-1)),0);
                vmin=min(vmin,flow.xyz);vmax=max(vmax,flow.xyz);
                lowDebt=min(lowDebt,flow.w);highDebt=max(highDebt,flow.w);
                if advanced && u.adaptive.z>0. {
                    let bits=vec3f(vec3i(j&1,(j>>1u)&1,(j>>2u)&1));
                    let w=mix(1.-fraction,fraction,bits);
                    refinedConsumption+=divergenceField[idx(a)]*w.x*w.y*w.z;
                }
            }
            if advanced {
                dye=clamp(dye,mn,mx);
                vel=clamp(vel,vmin,vmax);
                deficit=clamp(deficit,lowDebt,highDebt);
            } else {
                let forth=textureSampleLevel(field,filt,uv+v0*0.25,0.).xyz;
                let returned=textureSampleLevel(predicted,filt,uv+forth*0.5,0.);
                let original=textureLoad(ink,ij,0);
                let error=original-returned;
                let limiter=1.-0.58*smoothstep(0.04,0.13,length(v0));
                dye=clamp(dye+0.46*limiter*error,mn,mx);
                // Limit the corrected velocity to its departure stencil.
                let back=textureSampleLevel(transported,filt,uv+forth*0.5,0.).xyz;
                vel=clamp(vel+0.39*limiter*(v0-back),vmin,vmax);
            }
            // Preserve the material path in a rolling core. Relax it faster
            // on a stretched sheet before the packed history reaches its limit.
            let strain=smoothstep(0.025,0.13,length(vmax-vmin));
            let trace=(0.908-0.119*strain)*prev.xyz+mid;
            path=trace*min(1.,0.318/max(0.001,length(trace)));
            let spin=confinement(ij);
            vel+=clamp(spin,vec3f(-0.012),vec3f(0.012))*0.278*curlPower;
            let marker=dye.w/(dye.x+0.1);
            let domain=p-path*0.70;
            let vort=roll(domain*0.46+vec3f(marker*0.04,-0.004*t,0.)+(u.time.z%97.)*0.093);
            let mixZone=smoothstep(0.005,0.18,dye.x)*(1.-smoothstep(0.32,1.4,dye.x));
            let shear=smoothstep(0.04,0.48,(mx.x-mn.x)/(dye.x+0.12));
            let small=roll(domain*1.26+vort*0.095+marker*0.12);
            vel+=(vort*(0.0026+0.0047*mixZone)+small*(0.001+0.0036*shear))*curlPower;

            // Material on folded surfaces flares first, dense pockets outlast the rim.
            let exposed=clamp(mixZone*0.64+shear*0.62,0.,1.);
            // Rolling caps lift from the hot interior and turn outward under
            // a cooler surface. Feed the local shear back into the flow.
            let buoyancy=smoothstep(0.12,0.85,dye.y+reaction*0.35);
            // Misaligned density and temperature fronts generate a curl.
            // Use the tangential component, without adding normal expansion.
            let dx=frontAt(ij-X)-frontAt(ij+X);
            let dy=frontAt(ij-Y)-frontAt(ij+Y);
            let dz=frontAt(ij-Z)-frontAt(ij+Z);
            let normal=vec3f(dx.x,dy.x,dz.x);
            let thermal=vec3f(dx.y,dy.y,dz.y);
            let outward=normal/max(0.13,length(normal));
            let slip=cross(cross(outward,thermal/max(0.14,length(thermal))),outward);
            let entrain=min(1.,length(slip)+strain*0.34)*buoyancy;
            if advanced && u.solver.z>0. {
                vel+=cascade(uv,domain,outward,small,shear)*curlPower*u.solver.z;
            }
            if advanced && u.adaptive.w>0.{
                let braid=roll(domain*(f32(N)/47.)+small*0.14+vort*0.11);
                // Modulate tangential stretching by the local curl residual.
                let plane=braid-dot(braid,outward)*outward;
                let spinRate=length(curl_at(ij));
                let gain=(0.00066+0.0042*smoothstep(0.0008,0.018,spinRate))*(0.27+shear*0.73);
                vel+=plane*gain*curlPower*u.adaptive.w;
            }
            vel+=slip*curlPower*(0.0019+0.0028*entrain);
            let cap=vec3f(outward.x*max(0.,outward.y),-0.31*dot(outward.xz,outward.xz),outward.z*max(0.,outward.y));
            vel+=curlPower*0.0032*cap*mixZone;
            vel.y+=u.motion.x*(0.00091*buoyancy-0.00046*mixZone*(1.-buoyancy));
            let hotZone=smoothstep(0.05,0.39,dye.y);
            // A hot shell with access to air burns ahead of sheltered fuel.
            // Exhausted pockets cool slowly and shed dark soot as oxygen drops.
            var air=clamp(u.circulation.w*(0.71+0.49*exposed+0.18*entrain)/(1.+0.19*max(0.,dye.x-0.65)),0.,1.8);
            let rate=u.fuel.z*hotZone*(0.043+0.152*exposed+0.057*min(1.,marker));
            var consume=dye.z*min(0.92,air*rate);
            if advanced {
                // Deficit=0 means fresh air. Advection transports old exhaust.
                // Corrugated outer sheets entrain more air than trapped cores.
                let refill=0.016+0.23*exposed+0.12*entrain+0.16*(highDebt-lowDebt);
                deficit*=exp(-refill*u.solver.w);
                let available=u.circulation.w*(1.-deficit);
                air=min(1.8,available*(0.75+0.54*exposed+0.18*entrain)/(1.+0.16*max(0.,dye.x-0.65)));
                // Integrate a first-order fuel reaction, limiting by local
                // oxygen mass even for the largest allowed artist gain.
                let ignition=smoothstep(0.04,0.52,(dye.y+reaction*0.22)/u.kinetics.x);
                if u.reactive.z>0.{
                    // A bounded scalar diffusion step. Oxygen deficiency and hot
                    // fresh fuel cross the interface at different rates.
                    let dx=vec3f(1./f32(N),0.,0.);
                    let sum=textureSampleLevel(ink,filt,foot+dx,0.)+textureSampleLevel(ink,filt,foot-dx,0.)+
                        textureSampleLevel(ink,filt,foot+dx.yxz,0.)+textureSampleLevel(ink,filt,foot-dx.yxz,0.)+
                        textureSampleLevel(ink,filt,foot+dx.zyx,0.)+textureSampleLevel(ink,filt,foot-dx.zyx,0.);
                    let k=u.reactive.z*(0.085+0.12*shear);
                    dye+=vec4f(0.18,1.,0.22,0.28)*(sum/6.-dye)*k;
                }
                let reactionRate=rate*air*(0.84+0.36*ignition)*u.kinetics.y;
                consume=min(available*0.78,dye.z*(1.-exp(-reactionRate)));
                if u.reactive.y>0. && dye.z>0.002 && available>0.008 {
                    // Predictor/corrector across three reaction substeps. Resolve
                    // the ignition interval bounded by the eight donor cells.
                    let hotSpread=max(0.,mx.y-mn.y);
                    let front=smoothstep(0.015,0.47,hotSpread);
                    var drive=dye.y+reaction*0.22;
                    var oxygenLeft=available;
                    var fuelLeft=dye.z;
                    let sigma=0.32*(mx.y-mn.y)*front;
                    for(var step=0;step<3;step++){
                        let left=smoothstep(0.028,0.45,(drive-sigma)/u.kinetics.x);
                        let right=smoothstep(0.028,0.45,(drive+sigma)/u.kinetics.x);
                        let lit=0.5*(left+right);
                        let contact=air*oxygenLeft/max(0.0001,available);
                        let rate0=u.fuel.z*(0.04+0.125*exposed+0.071*shear+0.085*front)*u.kinetics.y;
                        let moles=min(oxygenLeft*0.78,fuelLeft*(1.-exp(-rate0*contact*lit/3.)));
                        oxygenLeft-=moles/0.78;
                        fuelLeft-=moles;
                        drive+=moles*(0.83+0.36*entrain)*u.kinetics.z;
                    }
                    consume=mix(consume,max(0.,dye.z-fuelLeft),saturate(u.reactive.y*0.7));
                }
                if u.adaptive.z>0. && refinedConsumption>0. {
                    let burned=min(available*0.78,dye.z*refinedConsumption);
                    let blend=saturate(u.adaptive.z*(0.39+0.26*shear+0.11*entrain));
                    consume=mix(consume,burned,blend);
                }
                deficit=saturate(deficit+consume/(0.78*max(0.0001,u.circulation.w)));
                dye.x+=consume*deficit*(0.13+u.reactive.w*0.26)*u.kinetics.w;
                if u.reactive.w>0. {
                    let residue=smoothstep(0.09,0.93,deficit)*(1.-smoothstep(0.18,0.96,dye.y));
                    let charred=min(max(0.,dye.z-consume),dye.z*residue*0.031*u.reactive.w*u.kinetics.w);
                    dye.z-=charred;dye.x+=charred*0.62;
                    dye.y*=exp(-residue*u.reactive.w*0.015);
                }
                dye.y+=consume*(0.15*ignition+0.24*exposed)*u.kinetics.z;
            }
            let plume=min(0.08,0.019*u.circulation.x*consume);
            vel+=outward*plume*(0.38+shear*0.62);
            dye.x+=consume*max(0.,1.-air)*0.19;
            dye.z-=consume;
            reaction=min(1.,reaction+consume*(2.62+0.47*entrain));
            dye.y+=consume*(0.42+0.87*exposed+0.21*entrain)*select(1.,u.kinetics.z,advanced);
            // Leave a curling trace where the luminous front has cooled.
            let cooling=1.-smoothstep(0.15,0.87,dye.y);
            dye.x+=(consume*0.085+reaction*cooling*(0.052+0.024*shear)*min(1.,dye.x*8.))*select(1.,u.kinetics.w,advanced);
            dye.y*=exp(-0.042*exposed*u.fuel.w);
        }
        vel*=0.95;
        let cool=0.896+0.023*smoothstep(0.09,0.85,dye.x);
        dye*=vec4f(exp(-0.016*u.motion.w),pow(cool,u.fuel.w),0.985,0.984);
    }
    // Coupled clips reserve the material marker for the mass of steam.
    let vaporMass=dye.w*0.966;
    let seed=(u.time.z%109.)*0.213;
    let q=(p-path*0.45)*0.69+vec3f(0,-t*0.009,t*0.002)+seed;
    let smallEddy=grains(q.yzx*2.73).yzx-0.5;
    let eddy=(grains(q).xyz-0.5)+0.5*smallEddy;
    vel+=shoulder(u.motion.y,2.,3.)*eddy*0.0055*(0.045+min(1.,dye.x*1.7+dye.y));
    vel+=vec3f(u.motion.z*0.0015,u.motion.x*min(1.,dye.x*0.42+dye.y*1.54)*0.00265,0.);
    for(var j=0;j<3*STAGE_WORDS;j+=STAGE_WORDS){
        let event=u.stages[j];
        let age=event.x;
        if age<0. || age>=14. || event.y<=0. || length(p-vec3f(0.,-0.36,0.))>u.look.z*1.28*event.z {continue;}
        let fade=(1.-smoothstep(5.,14.,age))*shoulder(event.y*u.accents.x,1.5,4.);
        if fade<=0.{continue;}
        var src=0.;var hottest=0.;var impulse=vec3f(0);var amount=0.;
        let origin=vec3f(0.,-0.36,0.);
        for(var i=0;i<STAGE_WORDS-1;i+=3){
            let a=u.stages[j+1+i];let b=u.stages[j+2+i];
            let stem=u.stages[j+3+i];
            let axis=a.xyz-stem.xyz;
            let h=clamp(dot(p-a.xyz,axis)/max(dot(axis,axis),0.00001),-0.98,0.);
            let trail=select(select(0.1,min(1.,0.55+0.45*u.look.y),i>=39),0.97,u.look.w==1.);
            // Taper the plume, with animated filament breakup carried into the flow.
            let split=select(1.,0.92+smallEddy.x*0.68+eddy.y*0.46,u.look.w==1.);
            let radius=max(0.0005,a.w*mix(1.,0.59-h*0.71,trail)*split);
            let bend=4.*(-h)*(1.+h)*shoulder(u.detail.x,1.,1.);
            let rel=(p-a.xyz-axis*h*trail)/radius + (eddy*(0.59+0.98*bend)+smallEddy*0.67)*trail;
            let tip=smoothstep(-0.42,0.,h)*trail;
            let w=max(0.,1.-dot(rel,rel)*(0.58-0.18*tip));
            let s=w*w*b.w*(1.+h*trail*select(0.29,0.47,u.look.w==1.));
            hottest=max(hottest,s*stem.w);
            src=max(src,s);
            impulse+=s*(b.xyz+rel*(0.008-0.002*trail)+smallEddy*(0.011+0.018*trail));
            amount+=s;
        }
        if u.look.w==1. && age<6.{
            let offset=p-origin;
            let core=(1.-smoothstep(2.,6.,age))*max(0.,1.-dot(offset,offset)/pow(0.05+age*0.021,2.));
            src=max(src,core);
            hottest=max(hottest,core);
            amount+=core;
        }
        if amount>0. && !wallBetween(origin*0.5+0.5,uv){
            let grain=grains(p*2.1+seed);
            let threads=grains(p*3.85-impulse/amount*0.66+grain.xyz*0.11+seed);
            let gaps=smoothstep(0.25,0.65,threads.x*0.43+grain.z*0.57);
            let m=fade*src*(0.25+grain.w*1.03+0.22*grain.x+0.25*threads.w)*(0.51+gaps*0.79);
            // The forks do not all dim on the same frame.
            let phase=(hottest/max(src,0.00001)-1.)*3.+(grain.z-0.5)*2.5;
            let hot=select(1.-smoothstep(5.,12.,age-phase),0.,u.look.w==3.);
            let spark=0.71+smoothstep(0.20,0.81,0.48*threads.z+0.52*grain.y)*0.52;
            let fresh=m*hot*spark*mix(1.,hottest/max(src,0.00001),0.77);
            reaction=max(reaction,min(1.,fresh*0.52*u.fuel.y));
            dye=max(dye,vec4f(m,fresh*1.33*u.fuel.y,m*hot*(0.12+1.13*grain.z)*u.fuel.x,m*grain.y));
            vel=mix(vel,impulse/amount,min(1.,amount*2.5*fade)*min(fade,1.)*0.9);
        }
    }
    if u.arcOptions.z>1. {crownSource(p,t,eddy,&vel,&dye,&reaction);}
    if (cells[0]&2u)!=0u && u.accents.w>0.{
        let strength=max(mesh_power(ij),max(max(mesh_power(ij+X),mesh_power(ij-X)),
            max(max(mesh_power(ij+Y),mesh_power(ij-Y)),max(mesh_power(ij+Z),mesh_power(ij-Z)))));
        if strength>0.{
            let amount=strength*u.accents.x*(0.71+0.58*grains(p*2.+seed).w);
            let hot=select(amount,0.,u.look.w==3.);
            dye=max(dye,vec4f(amount,hot*1.3*u.fuel.y,hot*0.55*u.fuel.x,amount*0.64));
            let tilt=u.stages[0].w;
            vel+=vec3f(0.,0.011+0.029*u.detail.w*sin(tilt),-0.029*u.detail.w*cos(tilt))*min(2.,amount)+eddy*0.01;
            reaction=max(reaction,min(1.,hot*u.fuel.y));
        }
    }
    // Independently animated jets share the same pressure projection,
    // temperature, fuel and velocity buffers as the mesh and radial sources.
    for(var j=0;j<36;j+=3){
        let src=u.jets[j];
        if src.w==0.{break;}
        let rel=(p-src.xyz)/src.w;
        let d=length(rel);
        if d>1.25 {continue;}
        let impulse=u.jets[j+1];let add=u.jets[j+2];
        let w=1.-smoothstep(0.12,1.06,d+dot(eddy,rel)*0.24*impulse.w);
        let amount=w*(0.83+smallEddy.x*0.32);
        let axis=impulse.xyz/max(length(impulse.xyz),0.005);
        let torque=cross(axis,rel)*add.w*0.036;
        vel=mix(vel,impulse.xyz+torque+eddy*impulse.w*0.024,w*0.83);
        dye=max(dye,amount*vec4f(add.x,add.y*u.fuel.y,add.z*u.fuel.x,0.41*add.x));
        reaction=max(reaction,saturate(amount*add.y*u.fuel.y*0.49));
    }
    let zone=(p-u.center.xyz)/u.center.w;
    if dot(zone,zone)<1. && (any(abs(u.breeze.xyz)>vec3f(0.))||u.circulation.y>0.||u.circulation.z!=0.){
        let atten=1.-smoothstep(0.15,1.,length(zone));
        let rotor=cross(u.axis.xyz,zone);
        let jitter=roll(zone*0.63+eddy*0.085+vec3f(t*0.009,0.,0.));
        vel+=atten*(u.breeze.xyz*0.003+rotor*u.circulation.z*0.012+jitter*u.circulation.y*0.012);
    }
    if u.procedural[0].w>0. { procedural(p,t,eddy,&vel,&dye,&reaction); }
    if inputs[0]>0. { injectChannels(uv,&vel,&dye,&reaction,&deficit); }
    if u.relief.w>0.{dye.w=vaporMass;}
    if wetField[0].x>0. {
        let policy=wetField[0];
        let wetGrid=u32(policy.x);
        let pt=clamp(uv*policy.x-0.5,vec3f(0.),vec3f(policy.x-1.001));
        let o=vec3u(pt);
        let alpha=fract(pt);
        var packet=vec4f(0.);
        for(var j=0u;j<8u;j++){
           let bits=vec3u(j&1u,(j>>1u)&1u,(j>>2u)&1u);
           let weight=mix(1.-alpha,alpha,vec3f(bits));
           let k=o+bits;
           let f=wetField[1u+k.x+wetGrid*(k.y+wetGrid*k.z)];
           packet+=vec4f(f.xyz*f.w,f.w)*(weight.x*weight.y*weight.z);
        }
        if packet.w>0.0005{
            let absorbed=dye.y*(1.-exp(-packet.w*policy.z*0.52));
            dye.y=max(0.,dye.y-absorbed);
            dye.z*=exp(-packet.w*policy.z*0.25);
            reaction*=exp(-packet.w*policy.z*0.82);
            let steam=policy.y*(0.29*absorbed+0.004*packet.w*length(packet.xyz)*10.);
            dye.x+=steam;
            dye.w+=steam;
            vel=mix(vel,packet.xyz/packet.w,saturate(packet.w*policy.w*0.28));
            vel.y+=min(0.022,steam*0.033);
        }
    }
    dye=clamp(dye,vec4f(0.),vec4f(8.,10.,10.,8.));
    if p.y< -0.39 {vel.y=max(vel.y,0.);}
    // Diffuse cold wisps at the outer corners of the volume. A cube alone
    // otherwise lets faint diagonals travel far beyond a camera-facing cap.
    let fringe=1.-smoothstep(0.86,1.04,length(p));
    let mask=edge(p)*smoothstep(-0.54,-0.39,p.y)*mix(fringe,1.,smoothstep(0.015,0.36,dye.y));
    textureStore(historyOut,ij,vec4f(path,reaction)*mask);
    vel*=min(1.,0.21/max(length(vel),0.0001));
    textureStore(flowOut,ij,vec4f(slide(ij,vel)*mask,deficit*mask));
    textureStore(inkOut,ij,dye*mask);
}
const X=vec3i(1,0,0);const Y=vec3i(0,1,0);const Z=vec3i(0,0,1);
fn frontAt(p:vec3i)->vec2f{return textureLoad(ink,clamp(p,vec3i(0),vec3i(N-1)),0).xy;}
fn v(p:vec3i)->vec3f{return textureLoad(field,clamp(p,vec3i(0),vec3i(N-1)),0).xyz;}
fn idx(p:vec3i)->i32{
    let c=clamp(p,vec3i(0),vec3i(N-1));return (c.z*N+c.y)*N+c.x;
}
fn pr(p:vec3i)->f32{return pressure[idx(p)];}
fn boundary(p:vec3i,delta:vec3i)->f32{return pr(select(p+delta,p,solid(p+delta)));}
@compute @workgroup_size(4,4,4)
fn divergence(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let div=0.5*((v(p+X)-v(p-X)).x+(v(p+Y)-v(p-Y)).y+(v(p+Z)-v(p-Z)).z);
    next[idx(p)]=0.;divergenceField[idx(p)]=select(div,0.,solid(p));
}
@compute @workgroup_size(4,4,4)
fn jacobi(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);let b=divergenceField[idx(p)];
    let sum=boundary(p,X)+boundary(p,-X)+boundary(p,Y)+boundary(p,-Y)+boundary(p,Z)+boundary(p,-Z);
    next[idx(p)]=(sum-b)/6.;
}
@compute @workgroup_size(4,4,4)
fn project(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let grad=0.5*vec3f(boundary(p,X)-boundary(p,-X),boundary(p,Y)-boundary(p,-Y),boundary(p,Z)-boundary(p,-Z));
    let parcel=textureLoad(field,p,0);
    textureStore(flowOut,p,vec4f(slide(p,parcel.xyz-grad),parcel.w));
}
fn sampleInk(p:vec3f)->vec4f{
    let f=textureSampleLevel(ink,filt,p*0.5+0.5,0.);
    return f*f*vec4f(2.,3.0303,2.,2.);
}
// Separate direct sun visibility, diffuse sky visibility and internal light.
// Short samples in several directions find nearby hot folds even on the
// unlit side. The intervening smoke attenuates distant pockets more strongly.
fn shade(p:vec3f,sun:vec3f,local:f32)->vec3f{
    let extinction=u.ash.w*u.pyro.z;
    var optical=0.;
    let axis=normalize(cross(sun,select(vec3f(0.,1.,0.),vec3f(1.,0.,0.),abs(sun.y)>0.96)));
    let axisB=cross(sun,axis);
    let soft=u.vertical.w*0.073;
    for(var j=1;j<=8;j++){
        let d=f32(j*j)*0.010;
        let a=f32(j)*2.399963;
        let ray=p+sun*d;
        let cone=soft*d*(axis*cos(a)+axisB*sin(a));
        let middle=sampleInk(ray).x;
        let trans=(sampleInk(ray+cone).x+sampleInk(ray-cone).x)*0.5;
        optical+=mix(middle,trans,0.67)*(0.24*f32(j)*2.-0.15);
    }
    let direct=exp(-extinction*optical*1.37);
    let directions=array<vec3f,6>(vec3f(1,0,0),vec3f(-1,0,0),vec3f(0,1,0),
                                  vec3f(0,-1,0),vec3f(0,0,1),vec3f(0,0,-1));
    var sky=0.;var fill=0.;
    for(var j=0;j<6;j++){
        let axis=directions[j];
        let a=sampleInk(p+axis*0.052);
        let b=sampleInk(p+axis*0.16);
        let visibility=exp(-extinction*(0.55*local+1.81*a.x+1.82*b.x));
        sky+=visibility*(1.+axis.y*0.86);
        let tail=sampleInk(p+axis*0.30);
        let scatter=exp(-extinction*(a.x*0.64+b.x+0.31*local));
        fill+=a.y*exp(-0.43*extinction*(a.x+local))+b.y*visibility*0.83+tail.y*scatter*0.26;
    }
    return vec3f(direct,sky/6.,fill*u.axis.w/6.);
}
// CROWN_VOLUME
// VAPOR_VOLUME
// Three editable ramp knots, evaluated in scene-linear radiance.
fn ramp(h:f32)->vec3f{
    let base=mix(u.ember.xyz,u.flame.xyz,smoothstep(0.24,0.82,h));
    let hdr=mix(base,u.core.xyz,smoothstep(1.42,3.14,h));
    return hdr*hdr;
}
@compute @workgroup_size(8,8)
fn render(@builtin(global_invocation_id) id:vec3u){
    let n=u32(u.time.y);let t=u.time.x;
    let uv=(vec2f(id.xy)+0.5)/u.time.y*2.-1.;
    let right=u.horizontal.xyz;
    let eye=u.eye.xyz;
    let up=u.vertical.xyz;
    let sun=u.sun.xyz;
    let start=(right*(uv.x-u.horizontal.w)-up*(uv.y-u.camera.w))/u.camera.z;
    var bins:array<f32,16>;
    let record=(u32(u.eye.w)&1u)!=0u;
    let imported=u.sun.w>0.;
    var alpha=0.;var rgb=vec3f(0);
    let pixel=id.x+id.y*n;
    // +eye points toward the viewer. Stop marching at the actual surface
    // depth, leaving the foreground portion of a partially intersected cloud.
    var sceneZ=-1e8;
    if u.eye.w>=2. {sceneZ=bitcast<f32>(profileOut[pixel].x);}
    let arcing=u.arcOptions.x>0.;
    let clock=crownClock(t);
    var strand=vec4f(0.);
    if arcing{
        strand=strands[pixel];
        if strand.y<sceneZ {strand.x=0.;}
        if strand.w<sceneZ {strand.z=0.;}
    }
    var transmission=vec2f(1.);
    let stride=select(0.0058,0.0041,n>=512u);
    let stepSize=select(stride,select(0.0068,0.0043,n>=512u),u.arcOptions.z<=0. && u.vapor.x>0.)*min(1.15,210./f32(N));
    let seed=(u.time.z%127.)*0.223;
    let finish=u.accents.z;
    let endFade=select(1.-smoothstep(max(finish*0.42,finish-42.),finish,t),1.,imported);
    let d=shoulder(u.time.w,1.55,1.75);
    let breakup=shoulder(u.pyro.x,1.7,2.1);
    let curls=shoulder(u.pyro.y,1.7,2.1);
    let heatScale=u.flame.w;
    // Fade cellular octaves that cross the pixel/ray footprint. This is a
    // continuous filter tied to the camera, never to the animation clock.
    let footprint=max(2./(u.time.y*u.camera.z),0.62*stepSize);
    let response=vec3f(1.)-vec3f(0.64,0.87,0.94)*smoothstep(vec3f(0.23),vec3f(0.88),footprint*vec3f(82.,172.,316.));
    let stepOffset=fract(52.982*(fract(dot(vec2f(id.xy),vec2f(0.06711,0.00584)))));
    let vapor=u.vapor.x>0. && u.wave.x>0. && u.wave.y>0. && u.wave.z>0.;
    var fronts:array<Front,3>;
    var frontCount=0;
    if vapor {
        for(var i=0;i<3;i++){
            let event=u.stages[i*STAGE_WORDS];
            let phase=event.x/max(u.wave.w,1.);
            let gain=vec3f(1.,u.vapor.zw)[i];
            if phase>0. && phase<1. && gain>0. {
                fronts[frontCount]=makeFront(phase,event.z,gain,seed+f32(i)*2.11);
                frontCount++;
            }
        }
    }
    // If a delayed wave overlaps a fading crown, blend towards an
    // independent wave pass so the crown's fade doesn't erase the white rim.
    let fading=u.arcOptions.z>0. && clock.y>0.;
    var freeWave=vec4f(0.);
    var waveTransmission=vec2f(1.);
    let firstSample=1.72-stepSize*stepOffset;
    var dist=firstSample;
    let advanced=HIGH_ORDER;
    let lattice=advanced && frontCount==0 && u.arcOptions.z<=0. && (u.flame.w>0. || u.ash.w>0.);
    var cursor=0;
    var nextBrick=0;
    var lastSample=-1.72;
    if lattice {
        // Intersect the local cube. Keep the original jitter phase even
        // for axis-parallel cameras and a layer viewed from its back.
        let denom=select(vec3f(1e-8),eye,abs(eye)>vec3f(1e-8));
        let a=(-1.-start)/denom;
        let b=(1.-start)/denom;
        let hi=max(a,b);
        let lo=min(a,b);
        let enter=min(hi.x,min(hi.y,hi.z));
        lastSample=max(-1.72,max(lo.x,max(lo.y,lo.z)));
        cursor=max(0,i32(floor((firstSample-max(-1.72,enter))/stepSize)));
    }
    lastSample=max(lastSample,sceneZ);
    loop{
        if lattice {
            dist=firstSample-stepSize*f32(cursor);
            cursor++;
        }
        if dist<lastSample || (alpha>0.998 && !(fading && frontCount>0 && freeWave.a<0.998)) {break;}
        let p=start+eye*dist;
        dist-=stepSize;
        if any(abs(p)>vec3f(1.)){continue;}
        var safeStep=0.08;
        for(var j=0;j<frontCount;j++){
            let mist=vaporSample(p,sun,fronts[j]);
            safeStep=min(safeStep,max(0.,-mist.w));
            if mist.w>0.0001 {
                let opacity=1.-exp(-mist.w*stepSize);
                if fading {
                    freeWave+=vec4f(mist.rgb,1.)*((1.-freeWave.a)*opacity);
                    if arcing {
                        waveTransmission=select(waveTransmission,vec2f(1.-freeWave.a),vec2f(dist+stepSize)>=strand.yw);
                    }
                }
                let a=(1.-alpha)*opacity;
                rgb+=a*mist.rgb;
                alpha+=a;
                if record {bins[u32(clamp(8.-4.5*(dist+stepSize),0.,15.))]=alpha;}
                if arcing {
                    transmission=select(transmission,vec2f(1.-alpha),vec2f(dist+stepSize)>=strand.yw);
                }
            }
        }
        if u.flame.w<=0. && u.ash.w<=0. {
            dist-=safeStep;
            continue;
        }
        if u.arcOptions.z>0. {
            let sample=crownVolume(p,sun,clock,seed);
            if sample.w<0. {
                dist-=min(safeStep,-sample.w);
                continue;
            }
            if sample.w<0.0001 {continue;}
            let a=(1.-alpha)*(1.-exp(-sample.w*stepSize));
            rgb+=a*sample.rgb;
            alpha+=a;
            if record {bins[u32(clamp(8.-4.5*(dist+stepSize),0.,15.))]=alpha;}
            if arcing {
                transmission=select(transmission,vec2f(1.-alpha),vec2f(dist+stepSize)>=strand.yw);
                if u.arcTint.w>0. && u.ash.w>0. {
                    let l=textureSampleLevel(arcField,filt,p*0.5+0.5,0.).r;
                    rgb+=a*(u.arcTint.rgb*u.arcTint.rgb+vec3f(0.18*l*l))*(l*l*3.1*u.arcTint.w);
                }
            }
            continue;
        }
        if lattice && u.relief.z>0. && cursor>=nextBrick {
            let skip=emptySteps(p,eye,stepSize);
            if skip>0 {
                cursor+=skip-1;
                continue;
            }
            nextBrick=cursor-skip;
        }
        let m=sampleInk(p);
        if m.x<0.00025 {
            if !lattice {dist-=min(safeStep,0.008);}
            continue;
        }
        let trail=vec2f(m.z-0.32*m.y,m.w-0.48*m.x)*d;
        let carried=trail/(0.16+m.x);
        let flow=textureSampleLevel(history,filt,p*0.5+0.5,0.);
        // Along-stream filtering suppresses quantization shimmer while
        // preserving the discontinuities between adjacent rolling vortices.
        let rawPath=(flow.xyz-ZERO_PATH)/1.5;
        let lookAhead=rawPath*min(0.11,0.007/max(0.001,length(rawPath)));
        let fore=textureSampleLevel(history,filt,p*0.5+0.5+lookAhead,0.);
        let aft=textureSampleLevel(history,filt,p*0.5+0.5-lookAhead,0.);
        let path=mix(rawPath,(fore.xyz+aft.xyz-2.*ZERO_PATH)/3.,0.39);
        let material=p-path*0.94;
        let q=material*0.76+seed+vec3f(carried.y,-carried.x,carried.x+carried.y)*0.049;
        let coarse=grains(q);
        let warp=coarse.xyz-0.5;
        // A shorter path for small scales keeps shear from stretching every octave.
        let f=(q+path*0.20)*2.65+warp*0.064;
        let b=grains(f);
        let fold=b.xyz-0.5;
        let g=f*2.21+fold*0.091;
        let c=grains(g);
        let fine=c.xyz-0.5;
        let microUV=g*2.32+fine*0.13;
        let micro=vec4f(0.5)+(grains(microUV)-0.5)*response.x;
        let laceUV=g*4.84+micro.xyz*0.15;
        let lace=vec4f(0.5)+(grains(laceUV)-0.5)*response.y;
        let cooling=1.-smoothstep(0.06,0.38,m.y+flow.w*0.47);
        let loc=p+(warp*0.091+fold*0.045+(fine*0.025+(micro.xyz-0.5)*0.010)*(1.-0.34*cooling))*d;
        var s=sampleInk(loc);
        if advanced && u.reactive.x>0.{s=sampleRefined(loc,s,footprint);}
        if advanced && u.relief.y>0. {
            s=reconstruct(loc,s,footprint);
        }
        if advanced && u.optical.z>0. && !imported {
            // Frame-local exposure along advected trajectories. The global
            // post shutter can still integrate whole layers and transforms.
            let distance=length(path);
            let blurAxis=path*min(0.09,0.018/max(0.0001,distance))*u.optical.z;
            let average=0.5*(sampleInk(loc-blurAxis)+sampleInk(loc+blurAxis));
            s=mix(s,average,0.39*smoothstep(footprint,footprint*5.,length(blurAxis)));
        }
        let puffs=dot(vec4f(coarse.w,b.w,c.w,micro.w)-0.495,vec4f(0.31,0.43,0.19,0.07));
        let turbulence=dot(vec4f(fold.x,fine.x,micro.z-0.5,lace.y-0.5),vec4f(0.33,0.28,0.23,0.16));
        let silkUV=g*8.87+(lace.xyz-0.5)*0.22;
        let silk=vec4f(0.5)+(grains(silkUV)-0.5)*response.z;
        let wisps=((micro.w-0.5)*0.32+(lace.w-0.5)*0.19+(silk.w-0.5)*0.085)*shoulder(u.breeze.w,1.5,1.3);
        let billow=(puffs+wisps)*curls*d;
        let rim=max(0.,1.+4.66*billow+(1.38-0.21*cooling)*turbulence*d);
        let column=mix(s.x,m.x,0.28)*rim;
        let fissure=abs(fold.z+fine.x*0.46+(micro.y-0.5)*0.24);
        let ridge=1.-smoothstep(0.012,0.128,fissure);
        let detailed=select(max(0.,column-0.052+0.042*(lace.w-0.5)*d),max(0.,column),imported);
        let fringe=smoothstep(0.006,0.185,m.x);
        let density=detailed*endFade*smoothstep(0.,0.033,m.x)*(0.54+0.46*fringe);
        if density<0.00001{continue;}
        let foldHeat=1.-smoothstep(0.03,0.18,abs(carried.y-carried.x+fine.z*0.36+0.18*(lace.w-0.5)));
        let fresh=s.z/(s.x+0.18);
        let contact=smoothstep(0.03,0.16,fresh)*(1.-smoothstep(0.32,0.76,fresh));
        let pockets=1.-smoothstep(0.08,0.22,abs(warp.z+0.55*fold.z+carried.y*1.44));
        // Filter noise along the local streamline to draw long, broken tongues.
        let tangent=path+vec3f(0.,0.028,0.);
        let axis=tangent/max(length(tangent),0.001);
        let filamentUV=g*1.37+fold*0.16;
        let stepAxis=axis*(0.042+0.055*smoothstep(0.02,0.23,length(path)));
        let filament=grains(filamentUV)*0.32+(grains(filamentUV+stepAxis)+grains(filamentUV-stepAxis))*0.23+
            (grains(filamentUV+stepAxis*1.9)+grains(filamentUV-stepAxis*1.9))*0.11;
        let rib=1.-smoothstep(0.012,0.128,abs((b.y-0.5)*0.29+(filament.x-0.5)*0.76+0.29*(micro.z-0.5)));
        let thread=rib*smoothstep(0.25,0.61,filament.w+0.27*(lace.x-0.5));
        let variation=((foldHeat-0.40)*0.48+(ridge-0.36)*0.48+turbulence*2.35+0.74*(c.w-0.51)+0.38*(micro.w-0.5)+1.04*carried.y+0.81*warp.z+0.72*(pockets-0.56)+1.29*(thread-0.19))*breakup*d;
        let radial=length(p-vec3f(0.,-0.36,0.));
        let profile=select(1.,mix(0.70,1.07,smoothstep(0.09,0.58,radial)),u.look.w==1.);
        let blast=smoothstep(0.18,0.85,flow.w);
        let age=clamp(-log(max(0.075,s.y/(s.x+0.025)))*10.+2.,0.,26.);
        let heatLife=exp(0.065*age*(1.-1./u.ember.w));
        // Hot gas immediately upstream can still light a narrow, cooler tip.
        let upstream=sampleInk(loc-axis*0.037);
        let lick=thread*max(0.,upstream.y-s.y)*smoothstep(0.004,0.06,s.x)*(1.+0.51*contact);
        let energy=(s.y*0.94+0.31*flow.w+lick*breakup*0.74)*heatLife*heatScale*profile;
        let pocketHeat=clamp(1.+(warp.y*1.63+fold.y*0.40)*d*breakup,0.24,1.72);
        let heat=energy*pocketHeat*max(0.04,0.57+0.22*contact+variation+0.15*blast+0.78*warp.x*breakup*d);
        let outer=smoothstep(0.06,0.42,column)*(1.-smoothstep(0.42,0.94,s.x));
        let fire=smoothstep(0.24,0.88,heat);
        let charred=1.-smoothstep(0.1,0.72,energy);
        let moisture=u.relief.w*smoothstep(0.015,0.39,s.w/(s.x+0.045));
        let smoke=density*mix(1.,0.44,moisture)*u.ash.w*(1.-0.95*fire)*(0.83+0.20*charred+outer*(1.86-1.32*blast));
        let burning=density*fire;
        let ext=smoke*21.+burning*24.;
        if ext<0.0001{continue;}
        // Integrate incident illumination over a broader spatial scale than
        // the eroded material surface. Tiny folds cast local shade separately.
        let lightingPoint=mix(loc,p+warp*0.055*d,0.51);
        var lit=vec3f(0.);
        var bounceArc=0.;
        if advanced {
            let cache=textureSampleLevel(indirect,filt,lightingPoint*0.5+0.5,0.);
            let near=sampleInk(lightingPoint+sun*0.024);
            let penumbra=exp(-u.ash.w*u.pyro.z*near.x*0.41);
            let direct=cache.x*(0.78+0.22*penumbra);
            // Forward scattering is strongest for a backlit column.
            let cosine=clamp(dot(-eye,sun),-1.,1.);
            let anisotropy=u.optical.y;
            let hg=(1.-anisotropy*anisotropy)/pow(max(0.001,1.+anisotropy*anisotropy-2.*anisotropy*cosine),1.5);
            let phase=1.+0.24*u.relief.x*max(0.,cosine);
            let scatter=phase*mix(1.,clamp(hg,0.14,3.65),0.47*min(1.,u.relief.x));
            lit=vec3f(direct*scatter,cache.y,cache.z*u.axis.w);
            if arcing {
                bounceArc=max(0.,textureSampleLevel(indirect,filt,p*0.5+0.5,0.).w);
            }
        } else {
            lit=shade(lightingPoint,sun,mix(s.x,m.x,0.45));
        }
        let lobe=grains(f+sun*0.034).w;
        let grainside=grains(g+sun*0.032).w;
        let faces=clamp((b.w-lobe)*2.4+(c.w-grainside)*1.15,-0.6,0.6);
        let grainLight=micro.w-0.5-(grains(microUV+sun*0.043).w-0.5)*response.x;
        let fineLight=lace.w-0.5-(grains(laceUV+sun*0.055).w-0.5)*response.y;
        let silkLight=silk.w-0.5-(grains(silkUV+sun*0.041).w-0.5)*response.z;
        let selfShade=(grainLight*0.91+fineLight*0.48+silkLight*0.28)*shoulder(u.breeze.w,1.5,1.3);
        let side=clamp(0.94+billow*0.81+(faces*0.47+selfShade*0.57)*curls*d+turbulence*d*0.56,0.23,1.59);
        let depth=shoulder(u.detail.z,1.,1.5);
        let shelter=pow(max(lit.y,0.001),1.07*depth);
        // A finite-thickness directional derivative separates overlapping
        // rolls. Evaluate in object space with the world-space key light.
        let lightFront=sampleInk(lightingPoint+sun*0.046);
        let lightBack=sampleInk(lightingPoint-sun*0.046);
        let relief=(lightBack.x-lightFront.x)/(0.16+lightBack.x+lightFront.x);
        let sunlit=lit.x*(0.65+0.35*shelter)*(1.+0.67*relief);
        let sky=0.19+0.395*shelter+0.105*relief;
        let edgeLight=smoothstep(0.30,0.98,lit.x)*(1.-lit.y);
        let contrast=0.59+0.23*depth;
        let smokeLight=max(0.17,1.+(side-1.)*contrast*(0.62+0.38*lit.y));
        let occlusion=exp(-depth*u.pyro.z*max(0.,column-s.x*0.65)*0.28);
        let ambient=(sky+0.70*sunlit+0.30*edgeLight)*u.look.x*smokeLight*occlusion;
        let hotSide=(lightBack.y+lightFront.y)*0.5;
        let inner=(0.43*s.y+0.77*lit.z+0.12*hotSide)*heatScale*heatLife;
        let emberGlow=pow(min(1.,inner),2.34)*0.191*shoulder(u.detail.y,1.6,2.)*(1.+0.22*u.relief.x);
        let lightTint=mix(u.ember.xyz,u.flame.xyz,smoothstep(0.06,0.81,inner));
        let mineral=u.ash.xyz*u.ash.xyz*ambient*ambient+lightTint*lightTint*emberGlow;
        let diffuseSteam=vec3f(0.67,0.82,0.89)*(0.24+0.78*ambient)+lightTint*lightTint*emberGlow;
        var soot=mix(mineral,diffuseSteam,moisture);
        if advanced && u.optical.w>0. {
            let ashClumps=smoothstep(0.37,0.72,micro.w*0.56+lace.w*0.28+silk.w*0.16);
            let solids=charred*(1.-moisture)*saturate(s.x*1.6)*u.optical.w;
            soot*=clamp(1.+(ashClumps-0.57)*solids*0.48,0.47,1.43);
        }
        if u.groundColor.w>0.{
            let horizon=smoothstep(-0.56,0.43,p.y+relief*0.18);
            let ambientTint=mix(u.groundColor.xyz,u.skyColor.xyz,0.42+0.52*horizon)*u.skyColor.w*2.1;
            let diffuseTint=mix(ambientTint,u.sunColor.xyz,saturate(0.78*sunlit))*u.sunColor.w;
            soot*=diffuseTint*diffuseTint;
        }
        let hot=ramp(heat)*(0.10+shoulder(heat*heat*0.70,1.25,1.12));
        let seam=clamp(0.72+0.76*foldHeat+0.44*ridge+thread*0.86,0.76,1.55);
        let glowEdge=mix(1.,seam,clamp(u.pyro.x*d,0.,1.));
        // Compress only the common white radiance. Saturated cores retain
        // their hue, with headroom for the brightest ignition points.
        let radiance=hot*glowEdge;
        let white=min(min(radiance.x,radiance.y),radiance.z);
        let luminous=radiance+(shoulder(white,0.74,1.12)-white);
        let color=(soot*smoke*21.+luminous*burning*24.)/ext;
        let a=(1.-alpha)*(1.-exp(-ext*stepSize));
        rgb+=a*color;alpha+=a;
        if record {bins[u32(clamp(8.-4.5*(dist+stepSize),0.,15.))]=alpha;}
        if arcing{
            // Integrate only the path in front of each filament. Both share
            // the volume ray's world origin, basis and jittered step length.
            transmission=select(transmission,vec2f(1.-alpha),vec2f(dist+stepSize)>=strand.yw);
            if u.arcTint.w>0. && smoke>0.{
                let light=textureSampleLevel(arcField,filt,p*0.5+0.5,0.).r;
                let tint=u.arcTint.rgb*u.arcTint.rgb;
                let cool=tint+vec3f(0.18*light*light);
                rgb+=a*(smoke*21./ext)*cool*(light*light*4.2*u.arcTint.w);
                if bounceArc>0. {
                    rgb+=a*(smoke*21./ext)*tint*(bounceArc*1.86*u.arcTint.w);
                }
            }
        }
    }
    // Fade the integrated, premultiplied volume as well as local density.
    // Correct visibility for any bolts behind it before composing the ground.
    if fading {
        let keep=1.-smoothstep(0.,1.,clock.y);
        rgb=mix(freeWave.rgb,rgb,keep);
        alpha=mix(freeWave.a,alpha,keep);
        transmission=mix(waveTransmission,transmission,keep);
    }
    if record {
        var value=0.;
        var packedOptics=vec4u(0);
        for(var j=0u;j<4u;j++){
            var block=vec4f(0.);
            for(var k=0u;k<4u;k++){
                value=max(value,bins[j*4u+k]);
                block[k]=min(alpha,value);
            }
            packedOptics[j]=pack4x8unorm(block);
        }
        profileOut[pixel]=packedOptics;
    }
    if arcing{
        let energy=strand.xz*pow(max(vec2f(0.00001),transmission),vec2f(u.arcOptions.y));
        image[pixel+n*n]=bitcast<u32>(max(energy.x,energy.y));
    }
    // Ground plane projected through the same camera. The opaque volume occludes
    // the rear arc. Vary the dust front in world space so it follows the camera.
    if !vapor && u.wave.x>0. && u.wave.y>0. && u.wave.z>0. && endFade>0. {
        let dy=select(max(0.045,eye.y),min(-0.045,eye.y),eye.y<0.);
        let groundZ=(-0.385-start.y)/dy;
        let ground=start+eye*groundZ;
        let disk=ground.xz;
        let plane=vec3f(ground.x,0.,ground.z);
        let dust=grains(plane*0.88+seed);
        let fleck=grains(plane*3.55+dust.xyz*0.08+seed);
        let r=length(disk);
        for(var j=0;j<3*STAGE_WORDS;j+=STAGE_WORDS){
            let evt=u.stages[j];
            let f=evt.x/u.wave.w;
            if groundZ<sceneZ || f<=0. || f>=1. || evt.y<=0.{continue;}
            let radius=u.wave.y*evt.z*(1.-pow(1.-f,2.25));
            let width=(0.015+f*0.039)*u.wave.z*evt.z;
            let d=(r-radius)/max(width,1./(u.time.y*u.camera.z));
            if d>2.2 || d< -5. {continue;}
            let haze=grains(plane*1.85+seed+vec3f(0.,evt.x*0.018,0.));
            let grit=select(1.,0.34,u.look.w>=4.);
            let x=d+grit*(1.38*(dust.x-0.5)+0.67*(fleck.y-0.5)+0.75*(haze.w-0.5));
            let crest=exp(-6.*x*x);
            let echo=exp(-7.*(x+1.38)*(x+1.38));
            let skirt=exp(-0.51*(x+1.)*(x+1.))*smoothstep(0.18,0.88,dust.w*0.69+fleck.w*0.69);
            let bank=smoothstep(0.28,0.85,haze.w*0.7+dust.x*0.45+fleck.z*0.36);
            let power=(crest*(1.-0.45*grit)+echo*0.15+skirt*bank*grit*1.52)*(0.24+dust.z*0.81+fleck.y*0.41);
            let weight=clamp(power*evt.y*u.wave.x*endFade*smoothstep(0.,0.11,f)*(1.-smoothstep(0.14,1.,f)),0.,0.97);
            let col=mix(u.ash.xyz,mix(u.flame.xyz,u.core.xyz,0.6),0.39+crest*0.61);
            let a=weight*(1.-alpha);
            rgb+=col*col*a;alpha+=a;
        }
    }
    lighting[id.x+id.y*n]=vec4f(rgb,alpha);
}
fn index(p:vec2i)->u32{
    let n=i32(u.time.y);
    let c=clamp(p,vec2i(0),vec2i(n-1));
    return u32(c.x+c.y*n);
}
@compute @workgroup_size(8,8)
fn blur_x(@builtin(global_invocation_id) id:vec3u){
    let p=vec2i(id.xy);var sum=vec3f(0);var weight=0.;
    for(var j= -15;j<=15;j++){
        let s=lighting[index(p+vec2i(i32(round(f32(j)*u.time.y/512.)),0))].xyz;
        let w=exp(-f32(j*j)*0.015);
        sum+=s*smoothstep(0.1,0.65,max(max(s.r,s.g),s.b))*w;weight+=w;
    }
    blurred[index(p)]=vec4f(sum/weight,0.);
}
@compute @workgroup_size(8,8)
fn composite(@builtin(global_invocation_id) id:vec3u){
    let p=vec2i(id.xy);let raw=lighting[index(p)];var sum=vec3f(0);var weight=0.;
    for(var j= -15;j<=15;j++){
        let w=exp(-f32(j*j)*0.015);
        sum+=blurred[index(p+vec2i(0,i32(round(f32(j)*u.time.y/512.))))].xyz*w;weight+=w;
    }
    let glow=sum/weight*0.29*u.core.w*min(u.flame.w,1.);
    let a=raw.w+(1.-raw.w)*min(0.8,max(max(glow.r,glow.g),glow.b));
    let rgb=(raw.xyz+glow)/max(a,0.00001);
    let mapped=rgb*(1.+0.24*rgb)/(1.+0.56*rgb);
    image[index(p)]=select(0u,pack4x8unorm(vec4f(sqrt(mapped),a)),a>=0.5/255.);
}
