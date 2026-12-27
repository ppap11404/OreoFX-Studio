// SPDX-License-Identifier: GPL-3.0-only
// Revolved volumes in world space. Sample noise in a moving meridional
// coordinate system so the cap rolls outwards while its centre rises.
// x = original phase of the moving volume, y = fade progress. Match the
// original velocity at the join, then ease towards slow residual rolling.
fn crownClock(frame:f32)->vec2f {
    let end=u.accents.z;
    let base=max(1.,end-u.arcOptions.w);
    let phase=60.*frame/base;
    if u.arcOptions.w<=0. || phase<=36. {return vec2f(phase,0.);}
    let duration=end-0.6*base;
    let x=saturate((frame-0.6*base)/duration);
    let speed=60.*duration/(base*18.);
    return vec2f(36.+18.*speed*x/(1.+(speed-1.)*x),x);
}
fn crownVolume(pos:vec3f,sun:vec3f,clock:vec2f,seed:f32)->vec4f {
    if u.flame.w<=0. && u.ash.w<=0. {return vec4f(0.,0.,0.,-0.1);}
    let t=clock.x;
    let tail=clock.y;
    if t>=58. {return vec4f(0.,0.,0.,-0.1);}
    let drift=clamp(u.motion.z,-2.,2.)*t*0.006;
    let p=pos-vec3f(drift*smoothstep(-0.36,0.55,pos.y),-0.385,0.);
    let r=length(p.xz);
    let dir=p.xz/max(0.001,r);
    let rad=vec3f(dir.x,0.,dir.y);
    let rise=0.078+(0.775*(1.-exp(-0.048*t))+0.0035*t)*(0.79+0.21*min(1.5,u.motion.x));
    let growth=1.-exp(-0.061*t);
    let major=0.187+0.123*growth;
    let minor=0.139+0.079*growth;
    let ring=0.265+(0.373*(1.-exp(-0.91*t))+0.106*(1.-exp(-0.087*t)))*(0.63+0.37*min(1.12,u.look.z));
    let foot=0.078+0.060*(1.-exp(-0.16*t));
    let z=p.y-rise;
    let rel=clamp(p.y/rise,0.,1.);
    let tube=vec2f(r-major,z*0.92);
    let capDist=min(length(tube)-minor,length(vec2f(r*0.46,(z+0.062)*1.2))-minor*0.86);
    let groundDist=length(vec2f(r-ring,(p.y-0.014)*1.18))-foot;
    let apron=0.218*exp(-max(p.y,0.)*7.);
    let stemWidth=0.20+0.148*(1.-smoothstep(5.,32.,t))+apron+0.102*rel*rel;
    let footprint=ring-0.012+smoothstep(0.,4.,t)*0.045;
    let stemDist=max(max(-0.063-p.y,z),r-min(footprint,stemWidth));
    let skirtDist=max(r-footprint,length(vec2f((r-0.49)*0.31,p.y+0.006))-0.111);
    let bound=min(min(capDist,groundDist),min(stemDist,skirtDist));
    if bound>0.104 {return vec4f(0.,0.,0.,-(bound-0.09)*0.44);}
    // Break up the intersections independently of the rolling coordinates.
    let warp=grains(p*0.84-vec3f(0.,0.014*t,0.)+seed).xyz-0.5;
    let edgeNoise=grains(p*2.11+warp*0.16+seed-vec3f(0.,0.027*t,0.)).xyz-0.5;
    let join=(warp+edgeNoise*0.56)*0.145;
    let cap=capDist+join.x<min(groundDist,min(stemDist,skirtDist));
    let floorRing=groundDist+join.y<min(stemDist,skirtDist);
    let vertical=stemDist+join.z<skirtDist;
    let rollAngle=t*(0.033+0.026*min(2.5,u.motion.y));
    let rot=vec2f(cos(rollAngle),sin(rollAngle));
    let m=vec2f(dot(tube,rot),dot(tube,vec2f(-rot.y,rot.x)));
    let y=vec3f(0.,1.,0.);
    var q=rad*(r-0.006*t)+y*(p.y-0.005*t);
    if vertical {q=rad*(r-apron*0.72)+y*(p.y-0.024*t)*0.48;}
    if floorRing {q=rad*(r-ring+0.74)+y*(p.y-t*0.007);}
    if cap {q=rad*(major+m.x*0.66)+y*m.y;}
    // This analytic volume has no solver snapshots. Warp each material
    // coordinate with a continuous, seeded eddy field in the rolling frame.
    // Reading a bound solver texture here would sample the previous scene.
    let swirl=grains(q*0.96+warp*0.13+seed-vec3f(0.,0.009*t,0.)).xyz-0.5;
    let carried=(swirl.yzx*0.038+edgeNoise.zxy*0.016)*(0.45+0.55*min(2.,u.motion.y));
    q=q+seed-carried+warp*0.108;
    let detail=shoulder(u.time.w,1.4,1.0);
    let scale=detail*shoulder(u.pyro.y,1.35,1.1);
    let a=grains(q*0.77);
    let b=grains(q*1.63+(a.xyz-0.5)*0.138);
    let c=grains(q*3.6+(b.xyz-0.5)*0.111);
    let f=grains(q*7.2+(c.xyz-0.5)*0.103);
    let micro=grains(q*15.1+(f.xyz-0.5)*0.095);
    let lumps=dot(vec4f(a.w,b.w,c.w,f.w)-0.51,vec4f(0.40,0.32,0.18,0.10));
    let folds=(a.x-0.5)*0.46+(b.z-0.5)*0.31+(c.y-0.5)*0.16+(f.z-0.5)*0.07;
    let puff=clamp((lumps*0.20+folds*0.18+(micro.w-0.5)*0.024)*scale,-0.09,0.088);
    // Keep large wisps while the optical depth falls. The old erosion
    // alone hollowed out the cloud before a translucent phase was visible.
    let age=select(t,36.+14.*tail,tail>0.);
    let breakTime=smoothstep(31.,54.,age);
    let erode=smoothstep(33.,54.,age)*(0.103+0.32*(0.5-a.y)+0.31*(0.5-b.x)+0.29*(0.5-c.z)) + breakTime*(0.062+select(0.115,0.005,floorRing || (!vertical && !cap)));
    let stretch=grains(rad*(0.57+r*0.24)+y*(p.y-t*0.019)*0.27+seed+(a.xyz-0.5)*0.103);
    let dents=(stretch.y-0.5)*0.135+(b.x-0.5)*0.064;
    let distort=select(select(0.36,1.,vertical && !floorRing),0.12,cap);
    let thickness=bound-clamp((puff*select(1.05,0.84,cap)+dents*distort)*(0.43+0.57*smoothstep(0.,15.,t)),-0.091,0.091)+erode*(1.-0.48*tail);
    let fade=select(1.-smoothstep(36.,58.,t),exp(-3.55*tail*tail),tail>0.);
    let soften=tail*0.048;
    let density=(1.-smoothstep(-0.045-soften,0.012+soften,thickness))*fade*edge(pos);
    if density<0.0001 {return vec4f(0.);}
    // Vertical ribbons at the skirt, fine radial streaks over the cap.
    let ribbon=grains(rad*(0.82+0.39*r)+y*(p.y-t*0.020)*0.79+(b.xyz-0.5)*0.145+warp*0.14+seed);
    let licks=grains(rad*(1.91+0.58*r)+y*(p.y-t*0.018)*1.52+(c.xyz-0.5)*0.13+seed);
    let spots=0.33*(b.y-0.5)+0.27*(c.w-0.5)+0.2*(f.z-0.5)+0.20*(micro.w-0.5);
    let stripes=0.54*(ribbon.x-0.5)+0.36*(licks.y-0.5)+0.1*(f.w-0.5);
    let dark=1.-smoothstep(0.055,major*1.01,r+folds*0.14);
    let feature=shoulder(u.pyro.x,1.4,1.3)*detail;
    let tongues=((stretch.y-0.5)*0.78+stripes+(c.z-0.5)*0.24+spots*0.38)*feature;
    let base=1.-smoothstep(4.,17.,t);
    var heat=0.76-0.104*(t-14.)+(0.78*tongues+spots)*4.41+base*0.37;
    if vertical {
        heat=1.29-0.146*(t-16.)+tongues*3.58+spots*1.18+warp.y*1.15;
    }
    if floorRing {
        heat=1.22-0.129*(t-16.)+((a.z-0.5)*0.72+folds+spots*1.24+0.44*stripes)*4.7*feature;
    }
    if cap {
        heat=1.21-0.064*(t-20.)-dark*(1.19+1.75*base)-0.39*smoothstep(0.115,0.24,-z)-0.34*smoothstep(0.112,0.268,z)
             +(spots+stripes*0.78+folds*0.35)*2.09*feature;
    }
    let early=1.-smoothstep(1.,15.,t);
    let skin=smoothstep(-0.081,0.014,thickness);
    let smoked=skin*(0.44+0.83*early+0.62*folds+0.65*(micro.y-0.5));
    let h=max(0.,heat+early*0.16-smoked)*u.flame.w*0.76*pow(u.ember.w,0.48);
    let burning=smoothstep(0.17,0.54,h);
    let ash=u.ash.w*(1.-burning);
    let ext=ash*20.+burning*39.;
    if ext<0.0001 {return vec4f(0.);}
    let warm=mix(u.ember.rgb,u.flame.rgb,smoothstep(0.29,0.94,h));
    let fire=mix(warm,u.core.rgb,smoothstep(0.69,1.64,h));
    let hdr=fire*fire*(0.045+1.31*smoothstep(0.1,0.87,h)+0.11*smoothstep(0.98,1.71,h));
    let baseNormal=select(rad*0.65+y*0.35,
        (rad*(r-ring)+y*p.y)/max(0.05,foot+groundDist),floorRing);
    let face=select(baseNormal,(rad*tube.x+y*tube.y)/max(length(tube),0.05),cap);
    let rim=(b.w-grains(q*1.63+(a.xyz-0.5)*0.126+sun*0.045).w)*0.74
            +(c.w-grains(q*3.6+(b.xyz-0.5)*0.111+sun*0.042).w)*0.42;
    let sunlit=saturate(0.51+dot(sun,face)*0.49+rim*0.72);
    let shelter=select(smoothstep(0.19,0.77,r),1.-dark*0.72,cap);
    let lit=(0.26+0.47*sunlit+0.24*shelter+1.34*lumps+1.08*folds)*u.look.x;
    let light=max(0.12,lit*exp(-u.pyro.z*(0.09+0.18*(1.-shelter))));
    let ember=select(0.,smoothstep(19.,27.,t)*(1.-smoothstep(28.,37.,t)),cap);
    let pockets=ember*smoothstep(0.18,0.64,0.37+spots+folds+stripes-dark*0.52);
    let soot=u.ash.rgb*u.ash.rgb*light*light+u.ember.rgb*u.ember.rgb
        *(smoothstep(0.,0.51,h)*0.065+pockets*min(u.flame.w,1.)*u.detail.y*0.48);
    return vec4f((soot*ash*20.+hdr*burning*39.)/ext,density*ext);
}
