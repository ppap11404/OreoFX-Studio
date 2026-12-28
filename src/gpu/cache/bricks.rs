// SPDX-License-Identifier: GPL-3.0-only
//! Streaming lossless sparse pages for all three RGBA16F state volumes.
//! Encode 8 Z slices at a time, preserving negative zero, subnormal values
//! and every mantissa bit. Discard empty bricks and transpose channels to
//! improve locality for velocities and continuous temperature fields.
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use std::io::{self, Read, Write};
const B: usize = 8;
const BRICK: usize = B * B * B * 8;
type Res<T> = Result<T, String>;
pub(super) struct Encoder {
    n: usize,
    page: Vec<u8>,
    payload: Vec<u8>,
    pages: usize,
}
impl Encoder {
    pub fn new(n: u32) -> Self {
        Self {
            n: n as usize,
            page: Vec::new(),
            payload: Vec::new(),
            pages: 0,
        }
    }
    pub fn push(&mut self, mut input: &[u8], sink: &mut dyn FnMut(&[u8]) -> Res<()>) -> Res<()> {
        let cap = self.n * self.n * B * 8;
        while !input.is_empty() {
            let take = input.len().min(cap - self.page.len());
            self.page.extend_from_slice(&input[..take]);
            input = &input[take..];
            if self.page.len() == cap {
                self.flush(sink)?;
                self.page.clear();
                self.pages += 1;
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Res<()> {
        if !self.page.is_empty() || self.pages != 3 * self.n / B {
            Err("三维缓存数据不完整".into())
        } else {
            Ok(())
        }
    }
    fn flush(&mut self, sink: &mut dyn FnMut(&[u8]) -> Res<()>) -> Res<()> {
        let n = self.n;
        let flags = n * n / (B * B);
        self.payload.clear();
        self.payload.resize(flags, 0);
        let mut tmp = [0u8; BRICK];
        for k in 0..flags {
            let pos = (k / (n / B) * n + k % (n / B)) * B;
            let mut mask = 0u64;
            for row in 0..B * B {
                let src = 8 * (pos + (row / B * n + row % B) * n);
                let line = &self.page[src..src + B * 8];
                tmp[row * 64..row * 64 + 64].copy_from_slice(line);
                for c in line.chunks_exact(8) {
                    mask |= u64::from_le_bytes(c.try_into().unwrap())
                }
            }
            if mask == 0 {
                continue;
            }
            if mask & 0x7fff7fff7fff7fff == 0 {
                self.payload[k] = 1;
                for bits in tmp.chunks_exact(16) {
                    let mut byte = 0;
                    for i in 0..8 {
                        byte |= (bits[2 * i + 1] >> 7) << i
                    }
                    self.payload.push(byte)
                }
            } else {
                self.payload[k] = 2;
                for ch in 0..8 {
                    let base = self.payload.len();
                    self.payload.resize(base + BRICK / 8, 0);
                    for (out, v) in self.payload[base..].iter_mut().zip(tmp.chunks_exact(8)) {
                        *out = v[ch]
                    }
                }
            }
        }
        let mut coding = DeflateEncoder::new(Vec::new(), Compression::fast());
        coding.write_all(&self.payload).map_err(|e| e.to_string())?;
        let small = coding.finish().map_err(|e| e.to_string())?;
        if small.len() < self.page.len() {
            sink(&(small.len() as u32).to_le_bytes())?;
            sink(&small)
        } else {
            sink(&0u32.to_le_bytes())?;
            sink(&self.page)
        }
    }
}
pub(super) struct Decoder<R> {
    n: usize,
    remaining: usize,
    source: R,
    page: Vec<u8>,
    offset: usize,
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "三维缓存页损坏")
}
impl<R: Read> Decoder<R> {
    pub fn new(n: u32, source: R) -> Self {
        Self {
            n: n as usize,
            remaining: 3 * n as usize / B,
            source,
            page: vec![],
            offset: 0,
        }
    }
    fn load(&mut self) -> io::Result<()> {
        let n = self.n;
        let flags = n * n / (B * B);
        let limit = n * n * 8 * B;
        let mut header = [0u8; 4];
        self.source.read_exact(&mut header)?;
        let bytes = u32::from_le_bytes(header) as usize;
        self.page.resize(limit, 0);
        if bytes == 0 {
            return self.source.read_exact(&mut self.page);
        }
        if bytes >= limit {
            return Err(bad());
        }
        let mut buffer = vec![0u8; bytes];
        self.source.read_exact(&mut buffer)?;
        let mut coded = DeflateDecoder::new(buffer.as_slice());
        let mut data = Vec::new();
        (&mut coded)
            .take((limit + flags + 1) as u64)
            .read_to_end(&mut data)?;
        if data.len() < flags || data.len() > limit + flags || coded.total_in() != bytes as u64 {
            return Err(bad());
        }
        self.page.fill(0);
        let mut src = flags;
        let mut tmp = [0u8; BRICK];
        for k in 0..flags {
            match data[k] {
                0 => continue,
                1 => {
                    let bits = data.get(src..src + BRICK / 16).ok_or_else(bad)?;
                    for (&bit, target) in bits.iter().zip(tmp.chunks_exact_mut(16)) {
                        for i in 0..8 {
                            target[2 * i] = 0;
                            target[2 * i + 1] = ((bit >> i) & 1) << 7
                        }
                    }
                    src += BRICK / 16
                }
                2 => {
                    let values = data.get(src..src + BRICK).ok_or_else(bad)?;
                    for (ch, line) in values.chunks_exact(BRICK / 8).enumerate() {
                        for (out, &byte) in tmp.chunks_exact_mut(8).zip(line) {
                            out[ch] = byte
                        }
                    }
                    src += BRICK
                }
                _ => return Err(bad()),
            }
            let pos = (k / (n / B) * n + k % (n / B)) * B;
            for row in 0..B * B {
                let dst = 8 * (pos + (row / B * n + row % B) * n);
                self.page[dst..dst + 64].copy_from_slice(&tmp[row * 64..row * 64 + 64]);
            }
        }
        if src != data.len() {
            return Err(bad());
        }
        Ok(())
    }
}
impl<R: Read> Read for Decoder<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.offset == self.page.len() {
            if self.remaining == 0 {
                return Ok(0);
            }
            self.load()?;
            self.remaining -= 1;
            self.offset = 0;
        }
        let count = out.len().min(self.page.len() - self.offset);
        out[..count].copy_from_slice(&self.page[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lossless_partial_slices_and_hostile_input() {
        for key in 0..3 {
            let n = 32u32;
            let mut bytes = vec![0u8; 24 * n.pow(3) as usize];
            let mut rng = 1u32;
            for (i, v) in bytes.iter_mut().enumerate() {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = if key == 0 {
                    0
                } else if key == 1 && i % 8113 > 200 {
                    (i % 8 == 1) as u8 * 128
                } else {
                    (rng >> 24) as u8
                }
            }
            let mut packed = vec![];
            let mut enc = Encoder::new(n);
            for block in bytes.chunks(6571) {
                enc.push(block, &mut |v| {
                    packed.extend_from_slice(v);
                    Ok(())
                })
                .unwrap()
            }
            enc.finish().unwrap();
            if key == 0 {
                assert!(packed.len() < 1000)
            }
            if key == 1 {
                assert!(packed.len() < bytes.len() / 5)
            }
            let mut decoded = vec![];
            Decoder::new(n, &packed[..])
                .read_to_end(&mut decoded)
                .unwrap();
            assert_eq!(decoded.len(), bytes.len());
            assert!(decoded == bytes);
            packed[0..4].fill(255);
            assert!(
                Decoder::new(n, &packed[..])
                    .read_to_end(&mut decoded)
                    .is_err()
            );
        }
    }
}
