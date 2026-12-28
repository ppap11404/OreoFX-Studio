// SPDX-License-Identifier: GPL-3.0-only
// Only the bounded baked vectors reach this shader. Source expressions never
// become shader source. The local domain is [-1,1]^3; samples are x-major.
fn fieldLattice(offset:i32, q:vec3f) -> vec4f {
    let at = clamp(3.0 * (q + 1.0), vec3f(0.0), vec3f(6.0));
    let lo = min(vec3i(at), vec3i(5));
    let w = at - vec3f(lo);
    let i = offset + lo.x + 7 * lo.y + 49 * lo.z;
    let back = mix(
        mix(u.procedural[i], u.procedural[i+1], w.x),
        mix(u.procedural[i+7], u.procedural[i+8], w.x), w.y);
    let front = mix(
        mix(u.procedural[i+49], u.procedural[i+50], w.x),
        mix(u.procedural[i+56], u.procedural[i+57], w.x), w.y);
    return mix(back,front,w.z);
}
fn procedural(p:vec3f,t:f32,eddy:vec3f,velocity:ptr<function,vec3f>,
              inkValue:ptr<function,vec4f>,reactionValue:ptr<function,f32>) {
    for(var i=0; i<698; i+=349) {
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
        let sampleValue=fieldLattice(i+6,q);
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
