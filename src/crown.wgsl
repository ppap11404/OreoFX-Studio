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
// A finite-duration column entrains surrounding gas and rolls it out along
// the underside of the rising cap. This adds material and momentum to the
// grid before the same pressure projection, combustion and transport used by
// ordinary jets. No light/view parameters enter the source.
fn crownSource(pos:vec3f,t:f32,eddy:vec3f,vel:ptr<function,vec3f>,dye:ptr<function,vec4f>,reaction:ptr<function,f32>){
    let phase=crownClock(t).x;
    let strength=(1.-smoothstep(13.,30.,phase))*clamp(u.accents.x,0.,1.85);
    if strength<0.0001 || pos.y < -0.46 || dot(pos.xz,pos.xz)>0.48 {return;}
    let up=vec3f(0.,1.,0.);
    let liftScale=0.79+0.21*min(1.5,u.motion.x);
    let rise=0.078+(0.775*(1.-exp(-0.048*phase))+0.0035*phase)*liftScale;
    let growth=1.-exp(-0.061*phase);
    let radius=0.187+0.123*growth;
    let p=pos+up*0.385;
    let r=length(p.xz);
    let radial=vec3f(p.x,0.,p.z)/max(0.01,r);
    let h=p.y-rise;
    let body=max(0.,min(1.,p.y/max(rise,0.06)));
    let neck=(1.-smoothstep(0.054,0.18+0.058*body,r+eddy.x*0.046))*
        smoothstep(-0.09,0.04,p.y)*(1.-smoothstep(-0.06,0.08,h));
    let distance=length(vec2f(r-radius,h*1.17));
    let cap=1.-smoothstep(0.065,0.165+0.072*growth,distance+0.037*eddy.z);
    let fluid=max(neck,cap)*strength;
    if fluid<0.0001{return;}
    let velocityScale=clamp(60./max(1.,u.accents.z-u.arcOptions.w),0.25,2.);
    let updraft=up*(0.028+0.026*(1.-body))+radial*(body*0.028-0.012);
    let circulation=radial*h-up*(r-radius);
    let movingTop=up*(0.0035+0.0372*exp(-0.048*phase))*liftScale+
                  circulation*(0.094+0.031*min(u.motion.y,2.4))+radial*0.005;
    let impulse=velocityScale*mix(updraft,movingTop,cap)+eddy*0.014;
    *vel=mix(*vel,impulse,min(0.54,0.43*fluid));
    let hot=1.-smoothstep(7.,22.,phase+4.8*eddy.z);
    let source=fluid*clamp(0.61+0.51*eddy.y,0.13,1.1);
    *dye=max(*dye,vec4f(source,source*hot*1.22*u.fuel.y,source*hot*0.72*u.fuel.x,source*(0.52+0.37*eddy.x)));
    *reaction=max(*reaction,saturate(source*hot*0.36*u.fuel.y));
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
    let capEdge=capDist+join.x-min(groundDist,min(stemDist,skirtDist));
    let floorEdge=groundDist+join.y-min(stemDist,skirtDist);
    let stemEdge=stemDist+join.z-skirtDist;
    let cap=capEdge<0.;
    let floorRing=floorEdge<0.;
    let vertical=stemEdge<0.;
    let rollAngle=t*(0.033+0.026*min(2.5,u.motion.y));
    let rot=vec2f(cos(rollAngle),sin(rollAngle));
    let m=vec2f(dot(tube,rot),dot(tube,vec2f(-rot.y,rot.x)));
    let y=vec3f(0.,1.,0.);
    var q=rad*(r-0.006*t)+y*(p.y-0.005*t);
    if vertical {q=rad*(r-apron*0.72)+y*(p.y-0.024*t)*0.48;}
    if floorRing {q=rad*(r-ring+0.74)+y*(p.y-t*0.007);}
    if cap {
        // The meridional transform has no unique angle at the axis. Blend
        // into a continuous upward flow there, avoiding a radial pinwheel.
        let centre=vec3f(p.x,z-t*0.002,p.z);
        q=mix(centre,rad*(major+m.x*0.66)+y*m.y,smoothstep(0.012,0.145,r));
    }
    // The fast analytical mode never reads an unrelated solver snapshot.
    // High-order crowns have their own simulated flow and lighting.
    let swirl=grains(q*0.96+warp*0.13+seed-vec3f(0.,0.009*t,0.)).xyz-0.5;
    let carried=(swirl.yzx*0.038+edgeNoise.zxy*0.016)*(0.45+0.55*min(2.,u.motion.y));
    q=q+seed-carried+warp*0.108;
    var gas=vec4f(0.);
    var trail=vec3f(0.);
    var coverage=0.;
    if HIGH_ORDER {
        let historySample=textureSampleLevel(history,filt,pos*0.5+0.5,0.);
        trail=(historySample.xyz-ZERO_PATH)/1.5;
        gas=sampleInk(pos);
        if u.reactive.x>0. && gas.x>0.0002 {
            gas=sampleRefined(pos,gas,2./max(1.,u.time.y*u.camera.z));
        }
        if u.optical.z>0. {
            let blur=trail*min(0.09,0.017/max(length(trail),0.00001))*u.optical.z;
            gas=mix(gas,0.5*(sampleInk(pos-blur)+sampleInk(pos+blur)),min(0.54,u.optical.z*0.48));
        }
        coverage=1.-exp(-2.3*gas.x);
        q-=trail*min(0.63,0.058/max(0.001,length(trail)))*coverage;
    }
    let detail=shoulder(u.time.w,1.4,1.0);
    let scale=detail*shoulder(u.pyro.y,1.35,1.1);
    let a=grains(q*0.77);
    let b=grains(q*1.63+(a.xyz-0.5)*0.138);
    let c=grains(q*3.6+(b.xyz-0.5)*0.111);
    let f=grains(q*7.2+(c.xyz-0.5)*0.103);
    let footprintWorld=2./(u.time.y*u.camera.z);
    let microFilter=1.-0.82*smoothstep(0.26,0.98,footprintWorld*121.);
    let micro=vec4f(0.5)+(grains(q*15.1+(f.xyz-0.5)*0.095)-0.5)*microFilter;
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
    let thickness=bound-coverage*(0.017+0.038*(gas.w-0.38*gas.x))-clamp((puff*select(1.05,0.84,cap)+dents*distort)*(0.43+0.57*smoothstep(0.,15.,t)),-0.091,0.091)+erode*(1.-0.48*tail);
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
    // Blend the heat fronts where the stem, skirt and cap overlap. The
    // moving joins no longer switch the whole material at a threshold.
    let skirtHeat=0.76-0.104*(t-14.)+(0.78*tongues+spots)*4.41+base*0.37;
    let stemHeat=1.29-0.146*(t-16.)+tongues*3.58+spots*1.18+warp.y*1.15;
    let ringHeat=1.22-0.129*(t-16.)+((a.z-0.5)*0.72+folds+spots*1.24+0.44*stripes)*4.7*feature;
    let capHeat=1.21-0.064*(t-20.)-dark*(1.19+1.75*base)-0.39*smoothstep(0.115,0.24,-z)-0.34*smoothstep(0.112,0.268,z)
        +(spots+stripes*0.78+folds*0.35)*2.09*feature;
    var heat=mix(stemHeat,skirtHeat,smoothstep(-0.032,0.032,stemEdge));
    heat=mix(ringHeat,heat,smoothstep(-0.034,0.034,floorEdge));
    heat=mix(capHeat,heat,smoothstep(-0.04,0.04,capEdge));
    // Narrow sheets follow the rising stem and curl out over the cap.
    // Use the same moving coordinates as the soot to keep their edges joined.
    let stream=select(y,rad*(0.75+0.25*rot.x)+y*(rot.y*0.39),cap||floorRing);
    let veinUV=q*2.42+(b.xyz-0.5)*0.104;
    let vein=grains(veinUV)*0.5+(grains(veinUV+stream*0.072)+grains(veinUV-stream*0.072))*0.25;
    let ridge=1.-smoothstep(0.02,0.164,abs(vein.x-0.5+(b.z-0.5)*0.34));
    let seam=clamp(0.81*(ridge-0.42)+0.58*(vein.w-0.5)+0.46*(c.z-0.5),-0.72,0.68);
    heat+=seam*feature*(0.30+0.29*smoothstep(0.23,1.25,heat));
    let early=1.-smoothstep(1.,15.,t);
    let skin=smoothstep(-0.081,0.014,thickness);
    let smoked=skin*(0.44+0.83*early+0.62*folds+0.65*(micro.y-0.5));
    if HIGH_ORDER {
        // Longer residence creates cooling, soot-rich seams. Keep tangential
        // detail at the boundary of the advected front until it cools.
        let residual=clamp(gas.y-0.46*gas.x,-0.5,0.69);
        let fresh=1.-smoothstep(24.,37.,t);
        heat+=fresh*(residual*0.84+coverage*seam*u.adaptive.z*0.6);
        heat-=0.22*coverage*u.reactive.w*saturate(0.5-gas.y);
    }
    let h=max(0.,heat+early*0.16-smoked)*u.flame.w*0.76*pow(u.ember.w,0.48);
    let burning=smoothstep(0.17,0.54,h);
    let ash=u.ash.w*(1.-burning);
    let ext=ash*20.+burning*39.;
    if ext<0.0001 {return vec4f(0.);}
    let warm=mix(u.ember.rgb,u.flame.rgb,smoothstep(0.29,0.94,h));
    let fire=mix(warm,u.core.rgb,smoothstep(0.69,1.64,h));
    let hdr=fire*fire*(0.045+1.29*smoothstep(0.1,0.92,h)+0.10*smoothstep(0.98,1.71,h))
        *clamp(1.+seam*feature*0.32,0.67,1.30);
    let baseNormal=select(rad*0.65+y*0.35,
        (rad*(r-ring)+y*p.y)/max(0.05,foot+groundDist),floorRing);
    let face=select(baseNormal,(rad*tube.x+y*tube.y)/max(length(tube),0.05),cap);
    let rim=(b.w-grains(q*1.63+(a.xyz-0.5)*0.126+sun*0.045).w)*0.74
            +(c.w-grains(q*3.6+(b.xyz-0.5)*0.111+sun*0.042).w)*0.42;
    let sunlit=saturate(0.51+dot(sun,face)*0.49+rim*0.72);
    let shelter=select(smoothstep(0.19,0.77,r),1.-dark*0.72,cap);
    let selfShade=(a.w-grains(q*0.77+sun*0.057).w)*0.52+
        (f.w-grains(q*7.2+(c.xyz-0.5)*0.103+sun*0.049).w)*0.09*microFilter;
    let lit=(0.24+0.52*sunlit+0.22*shelter+1.21*lumps+0.97*folds+selfShade*scale*0.68)*u.look.x;
    var light=max(0.12,lit*exp(-u.pyro.z*(0.09+0.18*(1.-shelter)+0.11*(1.-skin))));
    var bounced=0.;
    if HIGH_ORDER {
        let incident=textureSampleLevel(indirect,filt,pos*0.5+0.5,0.);
        let angle=clamp(dot(-u.eye.xyz,sun),-1.,1.);
        let g=u.optical.y;
        let hg=(1.-g*g)/pow(max(0.001,1.+g*g-2.*g*angle),1.5);
        let direct=clamp(incident.x,0.,1.)*(1.+0.32*clamp(hg-1.,-0.85,2.2));
        let ambient=clamp(incident.y,0.,1.);
        let grist=clamp(1.-u.optical.w*coverage*((micro.x-0.43)*0.16+0.039),0.6,1.3);
        light*=mix(1.,0.68+direct*0.26+ambient*0.21,min(1.,u.relief.x))*grist;
        bounced=min(0.24,incident.z*0.24)*u.relief.x*(1.-smoothstep(29.,44.,t));
    }
    let ember=select(0.,smoothstep(19.,27.,t)*(1.-smoothstep(28.,37.,t)),cap);
    let pockets=ember*smoothstep(0.22,0.71,0.35+spots+folds+stripes-dark*0.52+seam*0.22);
    let bounce=shoulder(u.axis.w,1.6,1.8)*u.detail.y*min(u.flame.w,1.);
    let scattering=(smoothstep(0.,0.5,h)*0.051+pockets*0.34+bounced)*bounce;
    let tint=mix(u.ember.rgb,u.flame.rgb,smoothstep(0.03,0.4,scattering));
    let soot=u.ash.rgb*u.ash.rgb*light*light+tint*tint*scattering;
    return vec4f((soot*ash*20.+hdr*burning*39.)/ext,density*ext);
}
