//! DEFLATE compression (RFC 1951) in a zlib wrapper (RFC 1950).
//!
//! The input is cut into chunks that are compressed on separate threads. Each chunk may
//! refer back into the 32 KB before it, so splitting costs almost nothing in size.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::gfx::bitmap::share;

const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const NONE: u32 = u32::MAX;
/// How many earlier candidates to try, and the match length that ends the search.
const MAX_CHAIN: usize = 48;
const GOOD_ENOUGH: usize = 96;
const BLOCK_TOKENS: usize = 1 << 16;
const CHUNK: usize = 1 << 20;

pub const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let chunks = data.len().div_ceil(CHUNK).max(1);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(chunks);
    let next = AtomicUsize::new(0);
    let parts = Mutex::new(Vec::new());
    share(threads, || {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= chunks {
            return false;
        }
        let start = i * CHUNK;
        let end = (start + CHUNK).min(data.len());
        let out = compress_chunk(data, start, end, i + 1 == chunks);
        let part = (i, out, adler32(&data[start..end]), end - start);
        parts.lock().unwrap_or_else(|e| e.into_inner()).push(part);
        true
    });
    let mut parts = parts.into_inner().unwrap_or_else(|e| e.into_inner());
    parts.sort_by_key(|p| p.0);

    let mut out = vec![0x78, 0x9C];
    let mut sum = 1u32;
    for (_, bytes, part_sum, len) in &parts {
        out.extend_from_slice(bytes);
        sum = adler32_join(sum, *part_sum, *len);
    }
    out.extend_from_slice(&sum.to_be_bytes());
    out
}

pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the longest run that cannot overflow a u32 before the modulo.
    for part in data.chunks(5552) {
        for &x in part {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

/// Checksum of two buffers joined end to end, from their separate checksums.
fn adler32_join(first: u32, second: u32, second_len: usize) -> u32 {
    const M: u64 = 65521;
    let (a1, b1) = ((first & 0xFFFF) as u64, (first >> 16) as u64);
    let (a2, b2) = ((second & 0xFFFF) as u64, (second >> 16) as u64);
    let n = second_len as u64 % M;
    let a = (a1 + a2 + M - 1) % M;
    let b = (b1 + b2 + n * a1 + M - n) % M;
    (b << 16 | a) as u32
}

struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    fn put(&mut self, v: u32, bits: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn align(&mut self) {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
    }
}

/// A literal byte, or a back-reference packed as `1 << 31 | (len - 3) << 16 | (dist - 1)`.
type Token = u32;

fn compress_chunk(data: &[u8], start: usize, end: usize, last: bool) -> Vec<u8> {
    let dict = start.min(WINDOW);
    let buf = &data[start - dict..end];
    let mut w = BitWriter { out: Vec::with_capacity((end - start) / 4 + 64), acc: 0, n: 0 };
    let mut head = vec![NONE; 1 << HASH_BITS];
    let mut prev = vec![NONE; buf.len()];
    let hash = |i: usize| {
        let v = buf[i] as u32 | (buf[i + 1] as u32) << 8 | (buf[i + 2] as u32) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let hashable = buf.len().saturating_sub(MIN_MATCH - 1);
    let insert = |i: usize, head: &mut [u32], prev: &mut [u32]| {
        if i < hashable {
            let h = hash(i);
            prev[i] = head[h];
            head[h] = i as u32;
        }
    };
    let find = |i: usize, at_least: usize, head: &[u32], prev: &[u32]| -> (usize, usize) {
        let max = MAX_MATCH.min(buf.len() - i);
        let mut best = (at_least.max(MIN_MATCH - 1), 0);
        if i >= hashable || max <= best.0 {
            return (0, 0);
        }
        let mut c = head[hash(i)];
        for _ in 0..MAX_CHAIN {
            if c == NONE || i - c as usize > WINDOW {
                break;
            }
            let at = c as usize;
            if buf[at + best.0] == buf[i + best.0] {
                let len = match_len(&buf[at..], &buf[i..], max);
                if len > best.0 {
                    best = (len, i - at);
                    if len >= GOOD_ENOUGH || len == max {
                        break;
                    }
                }
            }
            c = prev[at];
        }
        if best.1 == 0 { (0, 0) } else { best }
    };
    for i in 0..dict {
        insert(i, &mut head, &mut prev);
    }

    let mut tokens: Vec<Token> = Vec::with_capacity(BLOCK_TOKENS + 1);
    let mut block_start = dict;
    let mut i = dict;
    let mut found: Option<(usize, usize)> = None; // match already looked up for `i`
    while i < buf.len() {
        let (len, dist) = found.take().unwrap_or_else(|| find(i, 0, &head, &prev));
        insert(i, &mut head, &mut prev);
        if len < MIN_MATCH {
            tokens.push(buf[i] as u32);
            i += 1;
        } else {
            // Lazy matching: give up this match if starting one byte later is better.
            if len < 32 && i + 1 < buf.len() {
                let better = find(i + 1, len, &head, &prev);
                if better.0 > len {
                    tokens.push(buf[i] as u32);
                    i += 1;
                    found = Some(better);
                    continue;
                }
            }
            tokens.push(1 << 31 | ((len - MIN_MATCH) as u32) << 16 | (dist - 1) as u32);
            for k in i + 1..i + len {
                insert(k, &mut head, &mut prev);
            }
            i += len;
        }
        if tokens.len() >= BLOCK_TOKENS {
            write_block(&mut w, &tokens, &buf[block_start..i], last && i == buf.len());
            tokens.clear();
            block_start = i;
        }
    }
    if !tokens.is_empty() || (last && block_start == dict) {
        write_block(&mut w, &tokens, &buf[block_start..], last);
    }
    if last {
        w.align();
    } else {
        // An empty stored block ends on a byte boundary, so chunks can be concatenated.
        w.put(0, 3);
        w.align();
        w.out.extend_from_slice(&[0, 0, 0xFF, 0xFF]);
    }
    w.out
}

fn match_len(a: &[u8], b: &[u8], max: usize) -> usize {
    let mut n = 0;
    while n + 8 <= max {
        let x = u64::from_le_bytes(a[n..n + 8].try_into().unwrap());
        let y = u64::from_le_bytes(b[n..n + 8].try_into().unwrap());
        if x != y {
            return n + ((x ^ y).trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < max && a[n] == b[n] {
        n += 1;
    }
    n
}

/// Symbol, extra bit count and extra bits for a match length.
fn length_symbol(len: u32) -> (usize, u32, u32) {
    let l = len - 3;
    match len {
        258 => (285, 0, 0),
        _ if l < 8 => (257 + l as usize, 0, 0),
        _ => {
            let n = 31 - l.leading_zeros();
            let extra = n - 2;
            let sym = 257 + 4 * (n - 1) + (l >> extra & 3);
            (sym as usize, extra, l & ((1 << extra) - 1))
        }
    }
}

fn distance_symbol(dist: u32) -> (usize, u32, u32) {
    let d = dist - 1;
    if d < 4 {
        return (d as usize, 0, 0);
    }
    let n = 31 - d.leading_zeros();
    let extra = n - 1;
    ((2 * n + (d >> extra & 1)) as usize, extra, d & ((1 << extra) - 1))
}

fn unpack(t: Token) -> Result<(u32, u32), u8> {
    if t >> 31 == 0 { Err(t as u8) } else { Ok(((t >> 16 & 0xFF) + 3, (t & 0xFFFF) + 1)) }
}

fn write_block(w: &mut BitWriter, tokens: &[Token], raw: &[u8], last: bool) {
    let mut lit_freq = [0u32; 286];
    let mut dist_freq = [0u32; 30];
    let mut extra_bits = 0u64;
    lit_freq[256] = 1;
    for &t in tokens {
        match unpack(t) {
            Err(b) => lit_freq[b as usize] += 1,
            Ok((len, dist)) => {
                let (l, d) = (length_symbol(len), distance_symbol(dist));
                lit_freq[l.0] += 1;
                dist_freq[d.0] += 1;
                extra_bits += (l.1 + d.1) as u64;
            }
        }
    }
    let lit_len = code_lengths(&lit_freq, 15);
    let mut dist_len = code_lengths(&dist_freq, 15);
    if dist_len.iter().all(|&l| l == 0) {
        dist_len[0] = 1; // the format wants at least one distance code
    }
    let hlit = lit_len.iter().rposition(|&l| l != 0).map_or(257, |p| (p + 1).max(257));
    let hdist = dist_len.iter().rposition(|&l| l != 0).map_or(1, |p| p + 1);

    let all: Vec<u8> = lit_len[..hlit].iter().chain(&dist_len[..hdist]).copied().collect();
    let runs = run_lengths(&all);
    let mut cl_freq = [0u32; 19];
    runs.iter().for_each(|r| cl_freq[r.0 as usize] += 1);
    let cl_len = code_lengths(&cl_freq, 7);
    let hclen = CODE_LENGTH_ORDER.iter().rposition(|&i| cl_len[i] != 0).map_or(4, |p| (p + 1).max(4));

    let cost = |f: &[u32], l: &[u8]| -> u64 {
        f.iter().zip(l).map(|(&f, &l)| f as u64 * l as u64).sum()
    };
    let header = 17 + 3 * hclen as u64 + cost(&cl_freq, &cl_len) + runs.iter().map(|r| r.2 as u64).sum::<u64>();
    let coded = header + cost(&lit_freq, &lit_len) + cost(&dist_freq, &dist_len) + extra_bits;
    let stored = (raw.len() as u64 + 5 * (raw.len() as u64 / 65535 + 1)) * 8;
    if stored <= coded {
        return write_stored(w, raw, last);
    }

    w.put(last as u32 | 2 << 1, 3);
    w.put(hlit as u32 - 257, 5);
    w.put(hdist as u32 - 1, 5);
    w.put(hclen as u32 - 4, 4);
    for &i in &CODE_LENGTH_ORDER[..hclen] {
        w.put(cl_len[i] as u32, 3);
    }
    let cl_code = codes(&cl_len);
    for &(sym, extra, bits) in &runs {
        w.put(cl_code[sym as usize], cl_len[sym as usize] as u32);
        w.put(extra, bits);
    }
    let lit_code = codes(&lit_len);
    let dist_code = codes(&dist_len);
    for &t in tokens {
        match unpack(t) {
            Err(b) => w.put(lit_code[b as usize], lit_len[b as usize] as u32),
            Ok((len, dist)) => {
                let (l, d) = (length_symbol(len), distance_symbol(dist));
                w.put(lit_code[l.0], lit_len[l.0] as u32);
                w.put(l.2, l.1);
                w.put(dist_code[d.0], dist_len[d.0] as u32);
                w.put(d.2, d.1);
            }
        }
    }
    w.put(lit_code[256], lit_len[256] as u32);
}

fn write_stored(w: &mut BitWriter, raw: &[u8], last: bool) {
    let parts = raw.len().div_ceil(65535).max(1);
    for i in 0..parts {
        let part = &raw[i * 65535..((i + 1) * 65535).min(raw.len())];
        w.put((last && i + 1 == parts) as u32, 3);
        w.align();
        let n = part.len() as u16;
        w.out.extend_from_slice(&n.to_le_bytes());
        w.out.extend_from_slice(&(!n).to_le_bytes());
        w.out.extend_from_slice(part);
    }
}

/// Run-length encodes code lengths as (symbol, extra value, extra bit count).
fn run_lengths(all: &[u8]) -> Vec<(u8, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let v = all[i];
        let mut n = all[i..].iter().take_while(|&&x| x == v).count();
        i += n;
        if v == 0 {
            while n >= 11 {
                let k = n.min(138);
                out.push((18, k as u32 - 11, 7));
                n -= k;
            }
            if n >= 3 {
                out.push((17, n as u32 - 3, 3));
                n = 0;
            }
        } else {
            out.push((v, 0, 0));
            n -= 1;
            while n >= 3 {
                let k = n.min(6);
                out.push((16, k as u32 - 3, 2));
                n -= k;
            }
        }
        out.extend(std::iter::repeat_n((v, 0, 0), n));
    }
    out
}

/// Huffman code lengths for `freq`, none longer than `limit`.
pub fn code_lengths(freq: &[u32], limit: usize) -> Vec<u8> {
    let mut lens = vec![0u8; freq.len()];
    let mut syms: Vec<usize> = (0..freq.len()).filter(|&i| freq[i] > 0).collect();
    match syms[..] {
        [] => return lens,
        [only] => {
            lens[only] = 1;
            return lens;
        }
        _ => {}
    }
    syms.sort_by_key(|&i| (freq[i], i));
    // Two-queue construction: leaves are sorted, and merged nodes come out sorted too.
    let n = syms.len();
    let mut weight: Vec<u64> = syms.iter().map(|&i| freq[i] as u64).collect();
    let mut parent = vec![0usize; 2 * n - 1];
    let (mut leaf, mut node) = (0, n);
    for next in n..2 * n - 1 {
        let mut total = 0;
        for _ in 0..2 {
            let pick = if leaf < n && (node >= next || weight[leaf] <= weight[node]) {
                leaf += 1;
                leaf - 1
            } else {
                node += 1;
                node - 1
            };
            parent[pick] = next;
            total += weight[pick];
        }
        weight.push(total);
    }
    let mut depth = vec![0usize; 2 * n - 1];
    let mut count = vec![0u32; limit + 1];
    for i in (0..2 * n - 2).rev() {
        depth[i] = depth[parent[i]] + 1;
        if i < n {
            count[depth[i].min(limit)] += 1;
        }
    }
    // Clamping may oversubscribe the code. Trade short codes for longer ones until it fits.
    let mut total: u64 = (1..=limit).map(|l| (count[l] as u64) << (limit - l)).sum();
    while total > 1 << limit {
        count[limit] -= 1;
        let l = (1..limit).rev().find(|&l| count[l] > 0).expect("a shorter code exists");
        count[l] -= 1;
        count[l + 1] += 2;
        total -= 1;
    }
    let mut order = syms.iter();
    for l in (1..=limit).rev() {
        for &s in order.by_ref().take(count[l] as usize) {
            lens[s] = l as u8;
        }
    }
    lens
}

/// Canonical codes for `lens`, bit-reversed because DEFLATE sends them that way round.
fn codes(lens: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    lens.iter().filter(|&&l| l > 0).for_each(|&l| count[l as usize] += 1);
    let mut next = [0u32; 16];
    for l in 1..16 {
        next[l] = (next[l - 1] + count[l - 1]) << 1;
    }
    lens.iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            c.reverse_bits() >> (32 - l as u32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::inflate::zlib_decompress;
    use super::super::testing::Rng;
    use super::*;

    fn round_trip(data: &[u8]) -> usize {
        let z = zlib_compress(data);
        assert!(zlib_decompress(&z, data.len()).unwrap() == data, "round trip of {}", data.len());
        z.len()
    }

    #[test]
    fn round_trips_every_kind_of_input() {
        let mut r = Rng(7);
        round_trip(b"");
        round_trip(b"a");
        round_trip(b"abcabcabcabc");
        for n in [2, 3, 257, 258, 259, 65535, 65536, CHUNK - 1, CHUNK, CHUNK + 1] {
            round_trip(&vec![9; n]);
            let noise: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
            assert!(round_trip(&noise) <= n + n / 1000 + 64);
        }
        let mixed: Vec<u8> = (0..3 * CHUNK + 77)
            .map(|i| if i / 5000 % 3 == 0 { r.next() as u8 } else { (i / 9 % 23) as u8 })
            .collect();
        assert!(round_trip(&mixed) < mixed.len() / 2);
    }

    #[test]
    fn skewed_frequencies_respect_the_length_limit() {
        let mut f = [0u32; 40];
        let (mut a, mut b) = (1u32, 1u32);
        for v in &mut f {
            *v = a;
            (a, b) = (b, a.saturating_add(b));
        }
        for limit in [7, 15] {
            let l = code_lengths(&f, limit);
            assert!(l.iter().all(|&l| l > 0 && l as usize <= limit));
            let kraft: u64 = l.iter().map(|&l| 1u64 << (limit - l as usize)).sum();
            assert_eq!(kraft, 1 << limit);
        }
    }

    #[test]
    fn checksums_join() {
        let data: Vec<u8> = (0..200_000u32).map(|i| ((i * 31) >> 3) as u8).collect();
        let (a, b) = data.split_at(70_001);
        assert_eq!(adler32_join(adler32(a), adler32(b), b.len()), adler32(&data));
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }
}
