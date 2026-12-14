struct Settings {
    time: vec4f, motion: vec4f, camera: vec4f, flame: vec4f, ash: vec4f, look: vec4f,
    ember:vec4f, core:vec4f, pyro:vec4f, accents:vec4f,
    wave:vec4f, stages:array<vec4f,171>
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
const N=GRID_SIZE;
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
    let foot=uv-mid*0.5;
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
@compute @workgroup_size(4,4,4)
fn advect(@builtin(global_invocation_id) gid:vec3u){
    let ij=vec3i(gid);
    let t=u.time.x;
    let uv=(vec3f(gid)+0.5)/f32(N);
    let p=uv*2.-1.;
    var vel=vec3f(0);var dye=vec4f(0);
    if t>0.{
        let v0=textureLoad(field,ij,0).xyz;
        let mid=textureSampleLevel(field,filt,uv-v0*0.25,0.).xyz;
        let foot=uv-mid*0.5;
        vel=textureLoad(transported,ij,0).xyz;
        dye=textureLoad(predicted,ij,0);
        if dye.x>0.001 {
            let lo=vec3i(floor(foot*f32(N)-0.5));
            var mn=vec4f(10.);var mx=vec4f(0);
            var vmin=vel;var vmax=vel;
            for(var j=0;j<8;j++){
                let a=lo+vec3i(j&1,(j>>1u)&1,(j>>2u)&1);
                let val=textureLoad(ink,clamp(a,vec3i(0),vec3i(N-1)),0);
                mn=min(mn,val);mx=max(mx,val);
                let flow=v(a);
                vmin=min(vmin,flow);vmax=max(vmax,flow);
            }
            let forth=textureSampleLevel(field,filt,uv+v0*0.25,0.).xyz;
            let returned=textureSampleLevel(predicted,filt,uv+forth*0.5,0.);
            let original=textureLoad(ink,ij,0);
            let error=original-returned;
            let limiter=1.-0.58*smoothstep(0.04,0.13,length(v0));
            dye=clamp(dye+0.46*limiter*error,mn,mx);
            // Limit the corrected velocity to its departure stencil. This preserves
            // circulation under the rising caps without overshooting at thin edges.
            let back=textureSampleLevel(transported,filt,uv+forth*0.5,0.).xyz;
            vel=clamp(vel+0.39*limiter*(v0-back),vmin,vmax);
            let spin=confinement(ij);
            vel+=clamp(spin,vec3f(-0.012),vec3f(0.012))*u.motion.y*0.255*u.accents.y;
            let marker=dye.w/(dye.x+0.1);
            let domain=foot*2.-1.+vel*0.28;
            let vort=roll(domain*0.46+vec3f(marker*0.04,-0.004*t,0.)+(u.time.z%97.)*0.093);
            let mixZone=smoothstep(0.005,0.18,dye.x)*(1.-smoothstep(0.32,1.4,dye.x));
            vel+=vort*(0.0022+0.0048*mixZone)*u.motion.y*u.accents.y;
            // Dye holds soot, heat, remaining luminous material and a flow marker.
            // Thin folds brighten first. Dense pockets continue glowing as they open.
            let burningZone=smoothstep(0.07,0.46,dye.y);
            let consume=min(dye.z,dye.z*burningZone*(0.067+0.092*mixZone+0.052*marker));
            dye.z-=consume;
            dye.y+=consume*(0.53+0.63*mixZone);
            dye.x+=consume*0.16;

        }
        vel*=0.948;
        let cool=0.900+0.018*smoothstep(0.09,0.85,dye.x);
        dye*=vec4f(1.-0.016*u.motion.w,cool,0.985,0.984);
    }
    let seed=(u.time.z%109.)*0.213;
    let q=p*0.69+vec3f(0,-t*0.009,t*0.002)+seed;
    let eddy=(grains(q).xyz-0.5)+0.5*(grains(q.yzx*2.73).yzx-0.5);
    vel+=u.motion.y*eddy*0.0055*(0.045+min(1.,dye.x*1.7+dye.y));
    vel+=vec3f(u.motion.z*0.0015,u.motion.x*min(1.,dye.x*0.42+dye.y*1.54)*0.00265,0.);
    for(var j=0;j<171;j+=57){
        let event=u.stages[j];
        let age=event.x;
        if age<0. || age>=14. || event.y<=0. || length(p-vec3f(0.,-0.36,0.))>u.look.z*1.28*event.z {continue;}
        let fade=(1.-smoothstep(5.,14.,age))*event.y*u.accents.x;
        if fade<=0.{continue;}
        var src=0.;var impulse=vec3f(0);var amount=0.;
        let origin=vec3f(0.,-0.36,0.);
        for(var i=0;i<56;i+=2){
            let a=u.stages[j+1+i];let b=u.stages[j+2+i];
            let axis=a.xyz-origin;
            let h=clamp(dot(p-a.xyz,axis)/max(dot(axis,axis),0.00001),-0.98,0.);
            let trail=select(select(0.1,0.55+0.45*u.look.y,i>=26),0.97,u.look.w==1.);
            // Taper the plume, with animated filament breakup carried into the flow.
            let radius=a.w*mix(1.,0.59-h*0.71,trail);
            let rel=(p-a.xyz-axis*h*trail)/radius;
            let tip=smoothstep(-0.42,0.,h)*trail;
            let w=max(0.,1.-dot(rel,rel)*(0.58-0.18*tip));
            let s=w*w*b.w*(1.+h*trail*select(0.29,0.47,u.look.w==1.));
            src=max(src,s);
            impulse+=s*(b.xyz+rel*(0.008-0.006*trail));
            amount+=s;
        }
        if u.look.w==1. && age<6.{
            let offset=p-origin;
            let core=(1.-smoothstep(2.,6.,age))*max(0.,1.-dot(offset,offset)/pow(0.05+age*0.021,2.));
            src=max(src,core);
            amount+=core;
        }
        if amount>0.{
            let grain=grains(p*2.1+seed);
            let threads=grains(p*3.85-impulse/amount*0.66+grain.xyz*0.11+seed);
            let m=fade*src*(0.33+grain.w*1.03+0.22*grain.x+0.25*threads.w);
            let hot=select(1.-smoothstep(5.,12.,age),0.,u.look.w==3.);
            let spark=0.71+smoothstep(0.20,0.81,0.48*threads.z+0.52*grain.y)*0.52;
            dye=max(dye,vec4f(m,m*1.36*hot*spark,m*hot*(0.13+0.96*grain.z),m*grain.y));
            vel=mix(vel,impulse/amount,min(1.,amount*2.5*fade)*min(fade,1.)*0.9);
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
fn pr(p:vec3i)->f32{return pressure[idx(p)];}
@compute @workgroup_size(4,4,4)
fn divergence(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let div=0.5*((v(p+X)-v(p-X)).x+(v(p+Y)-v(p-Y)).y+(v(p+Z)-v(p-Z)).z);
    next[idx(p)]=0.;divergenceField[idx(p)]=div;
}
@compute @workgroup_size(4,4,4)
fn jacobi(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);let b=divergenceField[idx(p)];
    let sum=pr(p+X)+pr(p-X)+pr(p+Y)+pr(p-Y)+pr(p+Z)+pr(p-Z);
    next[idx(p)]=(sum-b)/6.;
}
@compute @workgroup_size(4,4,4)
fn project(@builtin(global_invocation_id) id:vec3u){
    let p=vec3i(id);
    let grad=0.5*vec3f(pr(p+X)-pr(p-X),pr(p+Y)-pr(p-Y),pr(p+Z)-pr(p-Z));
    textureStore(flowOut,p,vec4f(v(p)-grad,0.));
}
fn sampleInk(p:vec3f)->vec4f{
    let f=textureSampleLevel(ink,filt,p*0.5+0.5,0.);
    return f*f*vec4f(2.,3.0303,2.,2.);
}
fn shade(p:vec3f,sun:vec3f)->vec2f{
    var optical=0.;var bounce=0.;
    for(var j=1;j<=7;j++){
        let d=f32(j*j)*0.012;
        let s=sampleInk(p+sun*d);
        optical+=s.x*(0.14+0.32*f32(j));
        bounce+=s.y/(1.+d*12.);
    }
    return vec2f(exp(-optical*1.75*u.ash.w*u.pyro.z),bounce);
}
// Three editable ramp knots, evaluated in scene-linear radiance.
fn ramp(h:f32)->vec3f{
    let base=mix(u.ember.xyz,u.flame.xyz,smoothstep(0.24,0.82,h));
    let hdr=mix(base,u.core.xyz,smoothstep(1.36,2.60,h));
    return hdr*hdr;
}
@compute @workgroup_size(8,8)
fn render(@builtin(global_invocation_id) id:vec3u){
    let n=u32(u.time.y);let t=u.time.x;
    let uv=(vec2f(id.xy)+0.5)/u.time.y*2.-1.;
    let az=u.camera.x;let el=u.camera.y;
    let right=vec3f(cos(az),0.,-sin(az));
    let eye=vec3f(sin(az)*cos(el),sin(el),cos(az)*cos(el));
    let up=cross(eye,right);
    let sun=vec3f(sin(u.pyro.w)*0.72,0.694,cos(u.pyro.w)*0.72);
    let start=(right*uv.x-up*(uv.y-u.camera.w))/u.camera.z;
    var alpha=0.;var rgb=vec3f(0);
    let stepSize=select(0.0068,0.0043,n>=512u)*min(1.15,210./f32(N));
    let seed=(u.time.z%127.)*0.223;
    let finish=u.accents.z;
    let endFade=1.-smoothstep(max(finish*0.42,finish-42.),finish,t);
    let drift=vec3f(t*u.motion.z*0.006,t*0.009*u.motion.x,t*0.0005);
    let age=pow(0.94,min(t,25.)*(1./u.ember.w-1.));
    let blast=1.-smoothstep(2.,10.,t);
    let d=u.time.w;
    let heatScale=u.flame.w*age;
    let stepOffset=fract(52.982*(fract(dot(vec2f(id.xy),vec2f(0.06711,0.00584)))));
    var dist=1.72-stepSize*stepOffset;
    loop{
        if dist< -1.72 || alpha>0.998 {break;}
        let p=start+eye*dist;
        dist-=stepSize;
        if any(abs(p)>vec3f(1.)){continue;}
        let m=sampleInk(p);
        if m.x<0.00025 {dist-=0.008;continue;}
        let trail=vec2f(m.z-0.32*m.y,m.w-0.48*m.x)*d;
        let carried=trail/(0.16+m.x);
        let q=(p-drift)*(0.64+0.27*exp(-t*0.08))+seed+vec3f(carried.y,-carried.x,carried.x+carried.y)*0.082;
        let coarse=grains(q);
        let warp=coarse.xyz-0.5;
        let f=q*2.65+warp*0.036;
        let b=grains(f);
        let fold=b.xyz-0.5;
        let g=f*2.16+fold*0.074;
        let c=grains(g);
        let fine=c.xyz-0.5;
        let micro=grains(g*2.32+fine*0.13);
        let lace=grains(g*4.84+micro.xyz*0.15);
        let loc=p+(warp*0.091+fold*0.045+fine*0.025+(micro.xyz-0.5)*0.010)*d;
        let s=sampleInk(loc);
        let puffs=dot(vec4f(coarse.w,b.w,c.w,micro.w)-0.495,vec4f(0.25,0.46,0.20,0.09));
        let turbulence=dot(vec4f(fold.x,fine.x,micro.z-0.5,lace.y-0.5),vec4f(0.33,0.28,0.23,0.16));
        let billow=puffs*u.pyro.y*d;
        let rim=max(0.,1.+4.66*billow+1.38*turbulence*d);
        let column=mix(s.x,m.x,0.28)*rim;
        let fissure=abs(fold.z+fine.x*0.46+(micro.y-0.5)*0.24);
        let ridge=1.-smoothstep(0.012,0.128,fissure);
        let detailed=max(0.,column-0.055+0.03*(lace.w-0.5)*d);
        let fringe=smoothstep(0.006,0.185,m.x);
        let density=detailed*endFade*smoothstep(0.,0.033,m.x)*(0.54+0.46*fringe);
        if density<0.00001{continue;}
        let foldHeat=1.-smoothstep(0.03,0.18,abs(carried.y-carried.x+fine.z*0.36+0.18*(lace.w-0.5)));
        let fresh=s.z/(s.x+0.18);
        let contact=smoothstep(0.03,0.16,fresh)*(1.-smoothstep(0.32,0.76,fresh));
        let pockets=1.-smoothstep(0.08,0.22,abs(warp.z+0.55*fold.z+carried.y*1.44));
        let variation=((foldHeat-0.40)*0.65+(ridge-0.36)*0.65+turbulence*3.25+1.08*(c.w-0.51)+0.61*(micro.w-0.5)+1.24*carried.y+0.81*warp.z+0.54*(pockets-0.56))*u.pyro.x*d;
        let radial=length(p-vec3f(0.,-0.36,0.));
        let profile=select(1.,mix(0.62,1.09,smoothstep(0.09,0.61,radial)),u.look.w==1.);
        let heat=s.y*heatScale*profile*max(0.03,0.64+0.27*contact+variation+0.14*blast);
        let outer=smoothstep(0.06,0.42,column)*(1.-smoothstep(0.42,0.94,s.x));
        let fire=smoothstep(0.33,0.87,heat);
        let smoke=density*u.ash.w*(1.-0.94*fire)*(1.+outer*(1.97-1.24*blast));
        let burning=density*fire;
        let ext=smoke*21.+burning*24.;
        if ext<0.0001{continue;}
        let lit=shade(loc,sun);
        let lobe=grains(f+sun*0.034).w;
        let grainside=grains(g+sun*0.032).w;
        let faces=clamp((b.w-lobe)*2.4+(c.w-grainside)*1.15,-0.6,0.6);
        let side=clamp(0.88+billow*0.64+faces*u.pyro.y*d*0.62+turbulence*0.79,0.32,1.45);
        let smokeLight=mix(side,1.,0.43*smoothstep(0.08,0.68,column));
        let ambient=(0.55+lit.x*0.73)*u.look.x*smokeLight;
        let scattered=pow(min(1.,(lit.y*0.39+s.y*0.64)*heatScale),3.1)*0.113;
        let soot=u.ash.xyz*u.ash.xyz*ambient*ambient+u.flame.xyz*u.flame.xyz*scattered;
        let hot=ramp(heat)*(0.09+min(2.65,heat*heat*0.69));
        let seam=clamp(0.83+0.9*foldHeat+0.5*ridge,0.76,1.7);
        let glowEdge=mix(1.,seam,clamp(u.pyro.x*d,0.,1.));
        let color=(soot*smoke*21.+hot*glowEdge*burning*24.)/ext;
        let a=(1.-alpha)*(1.-exp(-ext*stepSize));
        rgb+=a*color;alpha+=a;
    }
    // Ground plane projected through the same camera. The opaque volume occludes
    // the rear arc. Vary the dust front in world space so it follows the camera.
    if u.wave.x>0. && u.wave.y>0. && u.wave.z>0. && endFade>0. {
        let flat=max(0.045,sin(el));
        let local=vec2f(uv.x,(uv.y-u.camera.w)-0.385*cos(el)*u.camera.z)/u.camera.z;
        let disk=vec2f(local.x,local.y/flat);
        let plane=right*disk.x+vec3f(sin(az),0.,cos(az))*disk.y;
        let dust=grains(plane*0.88+seed);
        let fleck=grains(plane*3.55+dust.xyz*0.08+seed);
        let r=length(disk);
        for(var j=0;j<171;j+=57){
            let evt=u.stages[j];
            let f=evt.x/u.wave.w;
            if f<=0. || f>=1. || evt.y<=0.{continue;}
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
