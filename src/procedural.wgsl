// SPDX-License-Identifier: GPL-3.0-only
// Only the bounded baked vectors reach this shader. Source expressions never
// become shader source. The local domain is [-1,1]^3; samples are x-major.
@group(0) @binding(31) var<storage,read> lattice:array<vec4f>;
@group(0) @binding(32) var<storage,read> inputs:array<f32>;
fn fieldLattice(offset:i32,n:i32, q:vec3f) -> vec4f {
    let at = clamp(0.5 * f32(n-1) * (q + 1.0), vec3f(0.0), vec3f(f32(n-1)));
    let lo = min(vec3i(at), vec3i(n-2));
    let w = at - vec3f(lo);
    let i = offset + lo.x + n * (lo.y + n*lo.z);
    let j = i+n*n;
    let back = mix(
        mix(lattice[i], lattice[i+1], w.x),
        mix(lattice[i+n], lattice[i+n+1], w.x), w.y);
    let front = mix(
        mix(lattice[j], lattice[j+1], w.x),
        mix(lattice[j+n], lattice[j+n+1], w.x), w.y);
    return mix(back,front,w.z);
}
fn procedural(p:vec3f,t:f32,eddy:vec3f,velocity:ptr<function,vec3f>,
              inkValue:ptr<function,vec4f>,reactionValue:ptr<function,f32>) {
    for(var i=0; i<PROC_WORDS; i+=6) {
        let source = u.procedural[i];
        if source.w <= 0.0 {break;}
        let rel = (p-source.xyz) / source.w;
        if dot(rel,rel) >= 3.0 {continue;}
        let bx=u.procedural[i+1];
        let by=u.procedural[i+2];
        let bz=u.procedural[i+3];
        let basis=mat3x3f(bx.xyz,by.xyz,bz.xyz);
        let q=transpose(basis) * rel;
        let outer=max(max(abs(q.x),abs(q.y)),abs(q.z));
        if outer>=1.0 {continue;}
        let gain=u.procedural[i+4];
        let spin=u.procedural[i+5];
        let strength=gain.w * (1.0 - smoothstep(0.82,1.0,outer));
        let sampleValue=fieldLattice(i32(spin.w),i32(spin.z),q);
        let amount=sampleValue.w * strength;
        let color=amount * vec4f(gain.x,gain.y*u.fuel.y,gain.z*u.fuel.x,0.41*gain.x);
        *inkValue=max(*inkValue,color);
        *reactionValue=max(*reactionValue,saturate(color.y*0.49));

        // A density of zero is useful for acceleration-only vortices. Keep
        // the explicit vector field independent of the source's density.
        let drift=vec3f(bx.w,by.w,bz.w);
        let torque=cross(vec3f(0.,1.,0.),q)*spin.x*0.012;
        *velocity += strength*(basis*(sampleValue.xyz+drift+torque)+eddy*spin.y*0.012);
    }
}

// Spatially filtered, frame-interpolated bank. Scalar channels are stored
// once per cell; velocity has xyz components in world units per frame.
fn injectChannels(uv:vec3f,velocity:ptr<function,vec3f>,dye:ptr<function,vec4f>,
                 heat:ptr<function,f32>,deficit:ptr<function,f32>){
    let count=u32(inputs[0]);
    for(var c=1u;c<=count;c++){
        // A coarse water field can straddle thin solids. Gate the source
        // at the gas voxel centre with the nearest saved water footprint.
        let maskStart=u32(inputs[23u+c]);
        if maskStart>0u {
            let side=u32(inputs[1]);
            let q=min(vec3u(uv*f32(side)),vec3u(side-1u));
            let index=q.x+side*(q.y+side*q.z);
            let halfWord=u32(inputs[maskStart+(index>>4u)]);
            if (halfWord & (1u<<(index&15u)))!=0u { continue; }
        }
        let kind=u32(inputs[c*4u]);
        let offset=u32(inputs[c*4u+1u]);
        let n=u32(inputs[c*4u+2u]);
        let gain=inputs[c*4u+3u];
        let pos=clamp(uv*f32(n)-0.5,vec3f(0.),vec3f(f32(n)-1.));
        let base=min(vec3u(pos),vec3u(n-2u));
        let alpha=pos-vec3f(base);
        var value=vec3f(0.);
        for(var i=0u;i<8u;i++){
            let b=vec3u(i&1u,(i>>1u)&1u,(i>>2u)&1u);
            let cell=base+b;
            let w=mix(1.-alpha,alpha,vec3f(b));
            let weight=w.x*w.y*w.z;
            let k=cell.x+n*(cell.y+n*cell.z);
            if kind==4u{
                let j=offset+3u*k;
                value+=vec3f(inputs[j],inputs[j+1u],inputs[j+2u])*weight;
            }else{
                value.x+=inputs[offset+k]*weight;
            }
        }
        let input=clamp(value.x*gain,-8.,8.);
        switch kind {
            case 1u:{ (*dye).x=max(0.,(*dye).x+input); }
            case 2u:{
                (*dye).y=max(0.,(*dye).y+input);
                *heat=saturate(*heat+input*0.36);
            }
            case 3u:{ (*dye).z=max(0.,(*dye).z+input); }
            case 4u:{ *velocity+=clamp(value*gain,vec3f(-0.2),vec3f(0.2)); }
            case 5u:{ *deficit=saturate(*deficit-input); }
            default:{}
        }
    }
}
