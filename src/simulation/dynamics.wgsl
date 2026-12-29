// SPDX-License-Identifier: GPL-3.0-only
// The opcode constants above are generated from Code, not from project text.
struct Params {
    control: vec4<u32>,        // live, row stride, bytecode count, frame
    gravity_drag: vec4<f32>,
    phase_turbulence: vec4<f32>,
    frequency_rest: vec4<f32>,
}
@group(0) @binding(0) var<uniform> cfg: Params;
@group(0) @binding(1) var<storage,read> code: array<vec4<u32>>;
@group(0) @binding(2) var<storage,read_write> rows: array<vec4<f32>>;

fn hash_u32(x:u32) -> u32 {
    var v=x;
    v=(v^(v>>16u))*0x7feb352du;
    v=(v^(v>>15u))*0x846ca68bu;
    return v^(v>>16u);
}
fn unit(seed:u32)->f32 {
    return f32(hash_u32(seed)>>8u)*(1.0/16777216.0);
}
fn lattice(p:vec3<u32>, seed:u32) -> f32 {
    return unit(seed^(p.x*0x9e3779b9u)^(p.y*0x7f4a7c15u)^(p.z*0x85ebca6bu));
}
fn row_noise(p:vec3<u32>,seed:u32,t:f32)->f32 {
    let a=lattice(p,seed);
    let b=lattice(p+vec3<u32>(1u,0u,0u),seed);
    return a+(b-a)*t;
}
fn slice_noise(p:vec3<u32>, seed:u32,w:vec2<f32>)->f32 {
    let a=row_noise(p,seed,w.x);
    let b=row_noise(p+vec3<u32>(0u,1u,0u),seed,w.x);
    return a+(b-a)*w.y;
}
fn value_noise(v:vec3<f32>,seed:u32)->f32 {
    let p=bitcast<vec3<u32>>(vec3<i32>(floor(v)));
    let d=fract(v);
    let w=d*d*(vec3<f32>(3.0)-2.0*d);
    let a=slice_noise(p,seed,w.xy);
    let b=slice_noise(p+vec3<u32>(0u,0u,1u),seed,w.xy);
    return a+(b-a)*w.z;
}
fn lanes(v:vec4<f32>, n:u32)->vec4<f32> {
    return select(vec4<f32>(0.0),v,vec4<u32>(0u,1u,2u,3u)<vec4<u32>(n));
}
fn cmp(ok:bool)->vec4<f32> { return vec4<f32>(select(0.0,1.0,ok)); }
fn divide(a:vec4<f32>,b:vec4<f32>)->vec4<f32> {
    let nz=abs(b)>=vec4<f32>(1e-8);
    return select(vec4<f32>(0.0),a/select(vec4<f32>(1.0),b,nz),nz);
}
fn pow_scalar(a:f32,b:f32)->f32 {
    if a==0.0 {return select(0.0,1.0,b==0.0);}
    if a<0.0 && fract(b)!=0.0 {return 0.0;}
    let v=exp(clamp(log(abs(a))*b,-80.0,16.2));
    return select(v,-v,a<0.0 && i32(b)%2!=0);
}
fn arith(inst:vec4<u32>,x:vec4<f32>,y:vec4<f32>,z:vec4<f32>,seed:u32)->vec4<f32> {
    let n=inst.y;
    switch inst.x {
        case OP_Neg: { return -x; }
        case OP_Not: { return cmp(x.x==0.0); }
        case OP_Abs: { return abs(x); }
        case OP_Sqrt: { return sqrt(max(x,vec4<f32>(0.0))); }
        case OP_Floor: { return floor(x); }
        case OP_Ceil: { return ceil(x); }
        case OP_Round: { return round(x); }
        case OP_Fract: { return fract(x); }
        case OP_Exp: { return exp(min(x,vec4<f32>(16.0))); }
        case OP_Log: { return log(max(x,vec4<f32>(1e-8))); }
        case OP_Sign: { return sign(x); }
        case OP_Sin: { return sin(x); }
        case OP_Cos: { return cos(x); }
        case OP_Sat: { return saturate(x); }
        case OP_Length: { return vec4<f32>(length(lanes(x,n))); }
        case OP_Norm: {
            let v=lanes(x,n);
            let unit_v=v/max(length(v),1e-12);
            return select(unit_v,vec4<f32>(unit_v.x),n==1u);
        }
        case OP_Rand: { return vec4<f32>(unit(seed^n^(bitcast<u32>(i32(x.x))*0x9e3779b9u))); }
        case OP_Noise: { return vec4<f32>(value_noise(lanes(x,n).xyz,inst.z)); }
        case OP_Add: { return x+y; }
        case OP_Sub: { return x-y; }
        case OP_Mul: { return x*y; }
        case OP_Div: { return divide(x,y); }
        case OP_Mod: { return x-trunc(divide(x,y))*y; }
        case OP_Pow: { return vec4<f32>(pow_scalar(x.x,y.x),pow_scalar(x.y,y.y),pow_scalar(x.z,y.z),pow_scalar(x.w,y.w)); }
        case OP_Min: { return min(x,y); }
        case OP_Max: { return max(x,y); }
        case OP_Eq: { return cmp(x.x==y.x); }
        case OP_Ne: { return cmp(x.x!=y.x); }
        case OP_Lt: { return cmp(x.x<y.x); }
        case OP_Le: { return cmp(x.x<=y.x); }
        case OP_Gt: { return cmp(x.x>y.x); }
        case OP_Ge: { return cmp(x.x>=y.x); }
        case OP_And: { return cmp(x.x!=0.0 && y.x!=0.0); }
        case OP_Or: { return cmp(x.x!=0.0 || y.x!=0.0); }
        case OP_Step: { return step(x,y); }
        case OP_Atan2: { return atan2(x,select(y,vec4<f32>(1.0), (abs(x)+abs(y))==vec4<f32>(0.0))); }
        case OP_Dot: { return vec4<f32>(dot(lanes(x,n),lanes(y,n))); }
        case OP_Cross: { return vec4<f32>(cross(x.xyz,y.xyz),0.0); }
        case OP_Clamp: { return min(z,max(y,x)); }
        case OP_Mix: { return x+(y-x)*z; }
        case OP_Smooth: {
            let t=saturate(divide(z-x,y-x));
            return t*t*(vec4<f32>(3.0)-2.0*t);
        }
        case OP_Select: { return select(z,y,x.x!=0.0); }
        default: {return vec4<f32>(0.0);}
    }
}
fn run_program(base:u32) {
    var stack:array<vec4<f32>,16>;
    var n=0u;
    var pc=0u;
    let seed=u32(rows[base+9u].y);
    // All branches jump forward. The host compiler has already checked stack
    // depth and the instruction count, this fixed limit also bounds GPU work.
    for (var guard=0u; guard<512u && pc<cfg.control.z; guard++) {
        let inst=code[pc];
        pc++;
        let op=inst.x;
        let b=inst.y;
        let c=inst.z;
        let d=inst.w;
        switch op {
            case OP_Const: { stack[n]=vec4<f32>(bitcast<f32>(b)); n++; }
            case OP_Load: {
                let v=rows[base+b];
                if d==1u {stack[n]=vec4<f32>(v[c]);}
                else {
                    stack[n]=lanes(vec4<f32>(v[c&3u],v[(c>>2u)&3u],v[(c>>4u)&3u],v[(c>>6u)&3u]),d);
                }
                n++;
            }
            case OP_Store: {
                n--;
                var v=rows[base+b];
                for(var k=0u;k<d;k++) {v[c+k]=stack[n][k];}
                rows[base+b]=v;
            }
            case OP_SkipUnless: {
                n--;
                if stack[n].x==0.0 {pc=b;}
            }
            case OP_Signal: { rows[base+9u].z=f32(u32(rows[base+9u].z)|(1u<<b)); }
            case OP_Kill: { rows[base+9u].w=1.0; }
            case OP_Pack: {
                n-=b;
                var v=vec4<f32>(0.0);
                for(var k=0u;k<b;k++) {v[k]=stack[n+k].x;}
                stack[n]=v;
                n++;
            }
            default: {
                let arity=select(select(3u,2u,op<OP_Clamp),1u,op<OP_Add);
                n-=arity;
                let result=arith(inst,stack[n],stack[min(15u,n+1u)],stack[min(15u,n+2u)],seed);
                stack[n]=clamp(result,vec4<f32>(-1e7),vec4<f32>(1e7));
                n++;
            }
        }
    }
}

fn velocity(p:vec3<f32>, v:vec3<f32>, gravity:vec4<f32>, phase:vec4<f32>, frequency:f32) -> vec3<f32> {
    var acc=gravity.xyz;
    if phase.w!=0.0 {
        let q=p*frequency+phase.xyz+vec3<f32>(0.071,-0.088,0.065)*f32(cfg.control.w);
        acc+=(sin(q.yzx)+cos(q.zxy))*phase.w;
    }
    return (v+acc)*(1.0-gravity.w);
}

@compute @workgroup_size(128,1,1)
fn advance(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x>=cfg.control.x {return;}
    let base=id.x*cfg.control.y;
    if cfg.control.z==0u {
        // Six words per plain particle: pos/frequency, velocity, angle, spin,
        // gravity/drag and phase/turbulence. Different emitters can share a grid.
        let p=rows[base];
        let v=velocity(p.xyz,rows[base+1u].xyz,rows[base+4u],rows[base+5u],p.w);
        rows[base]=vec4<f32>(p.xyz+v,p.w);
        rows[base+1u]=vec4<f32>(v,0.0);
        rows[base+2u]+=rows[base+3u];
        return;
    }
    run_program(base);
    if rows[base+9u].w!=0.0 {return;}
    let pos=rows[base].xyz;
    let vel=velocity(pos,rows[base+1u].xyz,cfg.gravity_drag,cfg.phase_turbulence,cfg.frequency_rest.x);
    rows[base+1u]=vec4<f32>(vel,rows[base+1u].w);
    rows[base]=vec4<f32>(pos+vel,rows[base].w);
    rows[base+3u]=vec4<f32>(rows[base+3u].xyz+rows[base+4u].xyz,rows[base+3u].w);
}
