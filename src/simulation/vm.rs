// SPDX-License-Identifier: GPL-3.0-only
//! This small forward-only vector bytecode is evaluated by both the scalar
//! reference implementation and dynamics.wgsl. Only the compiler creates
//! instructions; project data can never contain bytecode or injected WGSL.
use super::*;
pub(super) const BASE: usize = 11;
pub(super) const STACK: usize = 16;
pub(super) const MAX_REGS: usize = 112;
pub(super) const MAX_INSTRUCTIONS: usize = 512;
pub(super) const MAX_VALUE: f32 = 10_000_000.;
pub(super) type Inst = [u32; 4];
macro_rules! codes {
    ($($c:ident),+) => {
        #[derive(Copy,Clone,Debug,PartialEq,Eq)]
        #[repr(u32)]
        pub(super) enum Code { $($c),+ }
        impl Code {
            fn from_opcode(op:u32)->Self {
                match op {
                    $(n if n == Self::$c as u32=> Self::$c,)+
                    _=>unreachable!("compiler generated unknown opcode")
                }
            }
            pub fn wgsl()->String {
                let mut s=String::new();
                $(s.push_str(&format!("const OP_{}: u32 = {}u;\n",stringify!($c),Self::$c as u32));)+
                s
            }
        }
    }
}
codes!(
    Const, Load, Store, SkipUnless, Signal, Kill, Pack, Neg, Not, Abs, Sqrt, Floor, Ceil, Round,
    Fract, Exp, Log, Sign, Sin, Cos, Sat, Length, Norm, Rand, Noise, Add, Sub, Mul, Div, Mod, Pow,
    Min, Max, Eq, Ne, Lt, Le, Gt, Ge, And, Or, Step, Atan2, Dot, Cross, Clamp, Mix, Smooth, Select
);

#[inline]
pub(super) fn hash(mut x: u32) -> u32 {
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}
#[inline]
pub(super) fn unit(x: u32) -> f32 {
    (hash(x) >> 8) as f32 * (1. / 16_777_216.)
}
#[inline]
fn noise(a: Vec4, seed: u32) -> f32 {
    let n = a.truncate().floor();
    let d = a.truncate() - n;
    let w = d * d * (Vec3::splat(3.) - 2. * d);
    let key = seed
        ^ (n.x as i32 as u32).wrapping_mul(0x9e37_79b9)
        ^ (n.y as i32 as u32).wrapping_mul(0x7f4a_7c15)
        ^ (n.z as i32 as u32).wrapping_mul(0x85eb_ca6b);
    // Derive the eight lattice values from integer XYZ coordinates. Adding the
    // corner before the multiply is essential for continuity across cells.
    let row = |y: u32, z: u32| {
        let origin = (n.y as i32 as u32)
            .wrapping_add(y)
            .wrapping_mul(0x7f4a_7c15)
            ^ (n.z as i32 as u32)
                .wrapping_add(z)
                .wrapping_mul(0x85eb_ca6b)
            ^ seed;
        let lo = if y == 0 && z == 0 {
            unit(key)
        } else {
            unit(origin ^ (n.x as i32 as u32).wrapping_mul(0x9e37_79b9))
        };
        let hi = unit(
            origin
                ^ (n.x as i32 as u32)
                    .wrapping_add(1)
                    .wrapping_mul(0x9e37_79b9),
        );
        lo + (hi - lo) * w.x
    };
    let layer = |z| {
        let lo = row(0, z);
        lo + (row(1, z) - lo) * w.y
    };
    let lo = layer(0);
    lo + (layer(1) - lo) * w.z
}
#[inline]
fn clip(v: Vec4) -> Vec4 {
    v.clamp(Vec4::splat(-MAX_VALUE), Vec4::splat(MAX_VALUE))
}
#[inline]
fn lanes(mut v: Vec4, width: u32) -> Vec4 {
    for k in width as usize..4 {
        v[k] = 0.
    }
    v
}
#[inline]
fn safe_div(a: Vec4, b: Vec4) -> Vec4 {
    let nz = b.abs().cmpge(Vec4::splat(1e-8));
    Vec4::select(nz, a / Vec4::select(nz, b, Vec4::ONE), Vec4::ZERO)
}
#[inline]
fn cmp(b: bool) -> Vec4 {
    Vec4::splat(b as u8 as f32)
}
#[inline]
fn pair(a: Vec4, b: Vec4, f: fn(f32, f32) -> f32) -> Vec4 {
    Vec4::from_array(std::array::from_fn(|i| f(a[i], b[i])))
}

/// General-purpose programmable registers. Scalars on the evaluation stack
/// are splatted. Storage is packed (e.g. row 0 is XYZ and age).
#[inline]
pub(super) fn exec(code: &[Inst], r: &mut [Vec4]) {
    use Code::*;
    let mut stack = [Vec4::ZERO; STACK];
    let mut n = 0usize;
    let mut ip = 0;
    while ip < code.len() {
        let [kind, b, c, d] = code[ip];
        ip += 1;
        let op = Code::from_opcode(kind);
        match op {
            Const => {
                stack[n] = Vec4::splat(f32::from_bits(b));
                n += 1;
            }
            Load => {
                let v = r[b as usize];
                stack[n] = if d == 1 {
                    Vec4::splat(v[c as usize])
                } else if c == 0xe4 {
                    lanes(v, d)
                } else {
                    Vec4::from_array(std::array::from_fn(|i| {
                        if i < d as usize {
                            v[(c >> (2 * i)) as usize & 3]
                        } else {
                            0.
                        }
                    }))
                };
                n += 1;
            }
            Store => {
                n -= 1;
                let value = stack[n];
                for i in 0..d as usize {
                    r[b as usize][c as usize + i] = value[i];
                }
            }
            SkipUnless => {
                n -= 1;
                if stack[n].x == 0. {
                    ip = b as usize;
                }
            }
            Signal => {
                r[9].z = ((r[9].z as u32) | (1u32 << b)) as f32;
            }
            Kill => r[9].w = 1.,
            Pack => {
                n -= b as usize;
                let mut value = Vec4::ZERO;
                for i in 0..b as usize {
                    value[i] = stack[n + i].x;
                }
                stack[n] = value;
                n += 1;
            }
            _ => {
                let arity = if kind < Add as u32 {
                    1
                } else if kind < Clamp as u32 {
                    2
                } else {
                    3
                };
                n -= arity;
                let x = stack[n];
                let y = if arity >= 2 { stack[n + 1] } else { Vec4::ZERO };
                let z = if arity >= 3 { stack[n + 2] } else { Vec4::ZERO };
                stack[n] = clip(match op {
                    Neg => -x,
                    Not => cmp(x.x == 0.),
                    Abs => x.abs(),
                    Sqrt => x.max(Vec4::ZERO).map(f32::sqrt),
                    Floor => x.floor(),
                    Ceil => x.ceil(),
                    Round => x.map(f32::round_ties_even),
                    Fract => x - x.floor(),
                    Exp => x.min(Vec4::splat(16.)).map(f32::exp),
                    Log => x.max(Vec4::splat(1e-8)).map(f32::ln),
                    Sign => x.map(|s| if s == 0. { 0. } else { s.signum() }),
                    Sin => x.map(f32::sin),
                    Cos => x.map(f32::cos),
                    Sat => x.clamp(Vec4::ZERO, Vec4::ONE),
                    Length => Vec4::splat(lanes(x, b).length()),
                    Norm => {
                        let v = lanes(x, b);
                        let unit = v / v.length().max(1e-12);
                        // Stack scalars always broadcast, including the
                        // result of a one-dimensional normalization.
                        if b == 1 { Vec4::splat(unit.x) } else { unit }
                    }
                    Rand => Vec4::splat(unit(
                        (r[9].y as u32) ^ b ^ (x.x as i32 as u32).wrapping_mul(0x9e37_79b9),
                    )),
                    Noise => Vec4::splat(noise(lanes(x, b), c)),
                    Add => x + y,
                    Sub => x - y,
                    Mul => x * y,
                    Div => safe_div(x, y),
                    Mod => x - safe_div(x, y).map(f32::trunc) * y,
                    Pow => pair(x, y, |x, y| {
                        if x == 0. {
                            return if y == 0. { 1. } else { 0. };
                        }
                        if x < 0. && y.fract() != 0. {
                            return 0.;
                        }
                        let mag = (x.abs().ln() * y).clamp(-80., 16.2).exp();
                        if x < 0. && y as i32 % 2 != 0 {
                            -mag
                        } else {
                            mag
                        }
                    }),
                    Min => x.min(y),
                    Max => x.max(y),
                    Eq => cmp(x.x == y.x),
                    Ne => cmp(x.x != y.x),
                    Lt => cmp(x.x < y.x),
                    Le => cmp(x.x <= y.x),
                    Gt => cmp(x.x > y.x),
                    Ge => cmp(x.x >= y.x),
                    And => cmp(x.x != 0. && y.x != 0.),
                    Or => cmp(x.x != 0. || y.x != 0.),
                    Step => Vec4::select(y.cmpge(x), Vec4::ONE, Vec4::ZERO),
                    Atan2 => pair(
                        x,
                        y,
                        |a, b| if a == 0. && b == 0. { 0. } else { a.atan2(b) },
                    ),
                    Dot => Vec4::splat(lanes(x, b).dot(lanes(y, b))),
                    Cross => x.truncate().cross(y.truncate()).extend(0.),
                    Clamp => z.min(y.max(x)),
                    Mix => x + (y - x) * z,
                    Smooth => {
                        let t = safe_div(z - x, y - x).clamp(Vec4::ZERO, Vec4::ONE);
                        t * t * (Vec4::splat(3.) - 2. * t)
                    }
                    Select => {
                        if x.x != 0. {
                            y
                        } else {
                            z
                        }
                    }
                    _ => unreachable!(),
                });
                n += 1;
            }
        }
    }
    debug_assert_eq!(n, 0);
}

pub(super) fn pack(q: &Particle, frame: usize, r: &mut [Vec4]) {
    r[0] = q.pos.extend(q.age);
    r[1] = q.vel.extend(q.life);
    r[2] = q.color;
    r[3] = q.angle.extend(q.size);
    r[4] = q.spin.extend(q.distance);
    r[5] = q.normal.extend(q.hits as f32);
    r[6] = q.event_velocity.extend(q.energy);
    r[7] = Vec4::new(
        q.id as f32,
        q.index as f32,
        q.parent as f32,
        (q.age / (q.life - 1.).max(1.)).clamp(0., 1.),
    );
    r[8] = Vec4::new(
        q.hit_speed,
        q.material as f32,
        q.water as u8 as f32,
        q.depth as f32,
    );
    r[9] = Vec4::new(
        frame as f32,
        q.seed as f32,
        q.flags as f32,
        q.dead as u8 as f32,
    );
    r[BASE..BASE + q.attrs.len()].copy_from_slice(&q.attrs);
}
pub(super) fn unpack(q: &mut Particle, r: &[Vec4]) {
    q.pos = r[0].truncate();
    q.vel = r[1].truncate();
    q.life = r[1].w.clamp(1., 20480.);
    q.color = r[2].clamp(Vec4::ZERO, Vec4::new(64., 64., 64., 1.));
    q.angle = r[3].truncate();
    q.size = r[3].w.clamp(0., 32.);
    q.spin = r[4].truncate();
    q.distance = r[4].w;
    q.energy = r[6].w;
    q.flags = r[9].z as u32;
    q.dead = r[9].w != 0.;
    let n = q.attrs.len();
    q.attrs.copy_from_slice(&r[BASE..BASE + n]);
}

/// Same semi-implicit integrator as the WGSL path. The solenoidal force
/// depends on the other two coordinates, so neighboring particles cohere.
#[inline]
pub(super) fn integrate(r: &mut [Vec4], e: &Emitter, frame: usize, phase: Vec3) {
    if r[9].w != 0. {
        return;
    }
    let p = r[0].truncate();
    let v = velocity(p, r[1].truncate(), e, frame, phase);
    r[1] = v.extend(r[1].w);
    r[0] = (p + v).extend(r[0].w);
    r[3] = (r[3].truncate() + r[4].truncate()).extend(r[3].w);
}
#[inline]
pub(super) fn velocity(p: Vec3, initial: Vec3, e: &Emitter, frame: usize, phase: Vec3) -> Vec3 {
    let mut a = Vec3::from(e.gravity);
    if e.turbulence != 0. {
        let w = p * e.frequency + phase + Vec3::new(0.071, -0.088, 0.065) * frame as f32;
        let (sx, cx) = w.x.sin_cos();
        let (sy, cy) = w.y.sin_cos();
        let (sz, cz) = w.z.sin_cos();
        a += Vec3::new(sy + cz, sz + cx, sx + cy) * e.turbulence;
    }
    (initial + a) * (1. - e.drag)
}
