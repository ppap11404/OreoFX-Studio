// SPDX-License-Identifier: GPL-3.0-only
// A rolling condensation front with a thin hemispherical canopy. The
// horizontal pressure skirt travels ahead of the rising rim.
struct Front {
    phase:f32, radius:f32, base:f32, height:f32, width:f32,
    skirt:f32, seed:f32, gain:f32, turn:vec2f,
}
fn makeFront(t:f32,scale:f32,gain:f32,seed:f32)->Front {
    let reach=u.wave.y*scale;
    let radius=reach*(0.13+0.87*(1.-pow(1.-t,3.35)));
    let lift=u.vapor.y*scale;
    let h=lift*(t*0.83+0.17*smoothstep(0.,0.65,t));
    let depth=radius*(0.17+0.45*smoothstep(0.,0.65,lift))*(1.-smoothstep(0.41,1.18,t));
    let width=scale*(0.04+0.093*smoothstep(0.,0.48,t))*sqrt(u.wave.z);
    let skirt=reach*1.075*(1.-pow(1.-t,5.7));
    let a=t*4.3;
    return Front(t,radius,h,max(0.018,depth),width,skirt,seed,
        gain*u.wave.x*smoothstep(0.,0.12,t)*(1.-smoothstep(0.47,1.,t)),vec2f(cos(a),sin(a)));
}
fn vaporSample(p:vec3f,sun:vec3f,w:Front)->vec4f {
    let t=w.phase;
    let h=p.y+0.385;
    let r=length(p.xz);
    let reach=vec2f(r-w.radius,h-w.base);
    let rimWidth=w.width;
    let gap=min(max(reach.x,abs(reach.y)-w.height),length(vec2f(r-w.skirt,h-0.033)))-rimWidth*2.55;
    if gap>0.04 || h< -0.142 {
        return vec4f(0.,0.,0.,-max(gap, -0.14-h)*0.57);
    }
    let radial=vec3f(p.x,0.,p.z)/max(0.0001,r);
    let vertical=vec3f(0.,1.,0.);
    let lobed=grains(radial*0.4+w.seed+vertical*(t*0.23));
    let eddies=grains(radial*0.91+w.seed+vertical*(t*0.39)+lobed.xyz*0.13);
    let bend=lobed.xyz-0.5+(eddies.xyz-0.5)*0.61;
    let strength=smoothstep(0.08,0.57,t)*smoothstep(0.04,0.25,r);
    let q=reach-rimWidth*strength*bend.xy*0.95;
    let d=length(q);
    let s=vec2f(r-w.skirt,h-0.043)-rimWidth*0.48*bend.yz;
    let skirtD=length(s*vec2f(1.,1.13));
    let ground=skirtD<d && t<0.68 && h<w.base-0.025;
    let turn=vec2f(dot(q,w.turn),dot(q,vec2f(-w.turn.y,w.turn.x)));
    let pos=select(radial*(0.6+turn.x*0.61)+vertical*turn.y,
                   radial*(0.74+s.x)+vertical*(h-0.17*t),ground);
    let uv=mix(p-vertical*w.base,pos,smoothstep(0.02,0.53,r/max(0.01,w.radius)))+w.seed+bend*0.061*strength;
    let big=grains(uv*0.65);
    let a=grains(uv*1.34+0.14*(big.xyz-0.5));
    let b=grains(uv*2.96+0.122*(a.xyz-0.5));
    let c=grains(uv*6.12+0.134*(b.xyz-0.5));
    let fine=grains(uv*13.3+0.15*(c.xyz-0.5));
    let puffs=dot(vec4f(a.w,b.w,c.w,fine.w)-0.50,vec4f(0.45,0.31,0.17,0.07));
    let eddy=0.36*(big.x-0.5)+0.30*(a.y-0.5)+0.22*(b.z-0.5)+0.14*(c.x-0.5);
    let grit=shoulder(u.time.w,1.25,0.7);
    let noise=grit*(1.33*puffs+1.29*eddy+0.15*(fine.y-0.5));
    let split=smoothstep(0.26,0.93,t);
    let breakup=split*(0.82+1.39*(big.z-0.5)+1.43*(a.x-0.5)+0.76*(b.w-0.5)+1.31*bend.z);
    let ridge=d/rimWidth-noise+breakup-0.57*bend.y;
    let billow=1.-smoothstep(0.16,1.44,ridge);
    let skirt=(1.-smoothstep(0.03,1.46,skirtD/rimWidth-noise*1.23-0.64*bend.x))
             *(1.-smoothstep(0.19,0.66,t))*smoothstep(0.02,0.15,w.base);
    // The roof evaporates from the inside, leaving a ragged white arc.
    let er=max(0.,r-rimWidth*strength*bend.x*0.95)/max(w.radius,0.001);
    let capP=(p-vertical*(w.base+0.6*w.height))*1.05+w.seed;
    let capNoise=grains(capP);
    let capEdge=grains(capP*2.81+capNoise.xyz*0.18);
    let cloudlet=0.65*(capNoise.w-0.5)+0.72*(capNoise.z-0.5)+0.46*(capEdge.w-0.5);
    let canopy=length(vec2f(er,q.y/w.height));
    let hole=smoothstep(0.235,0.692,t)*1.35;
    let shellDist=abs(canopy-0.93)*mix(w.height,w.radius,smoothstep(0.58,1.,er));
    let sheet=(1.-smoothstep(0.05,0.92,shellDist/rimWidth-cloudlet*0.77-noise*0.18))
             *(1.-smoothstep(0.44,0.70,t))*mix(0.24,1.,smoothstep(0.,0.3,w.base))
             *smoothstep(-rimWidth*0.55,rimWidth*0.63,q.y)
             *smoothstep(hole-0.31,hole+0.13,er+noise*0.20);
    let plume=exp(-2.7*abs(q.x)/rimWidth)*smoothstep(-3.2,-0.22,q.y/rimWidth)
             *(1.-smoothstep(-0.8,0.05,q.y/rimWidth))*max(0.,0.52+noise*1.36-breakup);
    let fog=(billow+0.82*sheet+0.46*skirt+0.46*plume)*smoothstep(-0.098,0.02,h);
    if fog<0.0001 {return vec4f(0.);}
    let tube=select(q,s,ground);
    let surface=(radial*tube.x+vertical*tube.y)/max(0.012,length(tube));
    let normal=mix(surface,radial*er+vertical*(q.y/w.height),saturate(sheet));
    let lobes=a.w-grains(uv*1.34+0.14*(big.xyz-0.5)+sun*0.045).w;
    let facets=b.w-grains(uv*2.96+0.122*(a.xyz-0.5)+sun*0.043).w;
    let direct=saturate(0.43+0.48*dot(sun,normal)+0.78*lobes+0.42*facets);
    let flash=1.-smoothstep(0.22,0.64,t);
    let light=0.605+direct*0.48+0.092*noise+0.225*flash+cloudlet*sheet*0.22;
    let tint=mix(vec3f(0.91,0.945,1.),vec3f(1.,0.997,0.956),direct);
    let col=tint*light+flash*vec3f(0.039,0.016,0.);
    return vec4f(col*col,fog*w.gain*14.*smoothstep(0.,0.064,1.-max(abs(p.x),max(abs(p.z),abs(p.y)))));
}
