//! Fetch what changed, not the piece it is in (audit 3.6, U6).
//!
//! `CARD_COMPARE` (`crates/victory-gpu/src/host.rs`) hashes a 64 KiB piece with 64 threads:
//! thread `t` loads the 16 bytes at `t*16 + k*1024` for `k` in `0..64`, folding them into one
//! running hash, and thread 0 folds the 64 results. Loads `k = 4s..4s+4` of every thread are
//! exactly the 4 KiB sub-page `s`. So a hash per sub-page needs no extra load: each thread
//! starts a fresh hash at every fourth step and hands the finished one over, and 16 threads, not one, fold the 16
//! columns. The fold that was 64 serial steps on one thread becomes 64 steps on 16 threads at
//! once, so the pass should not get slower; the hashes kept per piece grow from 16 bytes to
//! 256 (174 MB of copy: 0.7 MB of hashes).
//!
//! [`sub_hashes`] is the CPU reference of that shader ([`SUB_COMPARE_CORE`]); the Windows
//! side must check the shader against it on WARP before using it (as
//! `crates/victory-gpu/src/host/torn.rs` checks `CARD_COMPARE` against `torn::hash`).
//! [`FetchPlan`] turns changed sub-pages into copy regions, joining runs whose gap costs
//! less than a region does.

use crate::{PIECE, SUB, SUBS};

/// One 128-bit hash, as the shader's `uint4`.
pub type Hash = [u32; 4];

const MUL: Hash = [0x0100_0193, 0x9E37_79B1, 0x85EB_CA77, 0xC2B2_AE3D];
const SEED: Hash = [0x9E37_79B9, 0x85EB_CA6B, 0xC2B2_AE35, 0x27D4_EB2F];

/// `h = (h ^ v) * MUL; h = h.yzwx ^ (h >> 15)`, as the compare shader steps.
fn step(h: Hash, v: Hash) -> Hash {
    let m: Hash = std::array::from_fn(|i| (h[i] ^ v[i]).wrapping_mul(MUL[i]));
    [m[1] ^ (m[0] >> 15), m[2] ^ (m[1] >> 15), m[3] ^ (m[2] >> 15), m[0] ^ (m[3] >> 15)]
}

fn load4(bytes: &[u8], at: usize) -> Hash {
    std::array::from_fn(|i| {
        let o = at + i * 4;
        u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
    })
}

/// The 16 sub-page hashes of one piece as [`SUB_COMPARE_CORE`] makes them. `bytes` is the
/// piece from its first byte as hashed: a multiple of 16 bytes, at most 64 KiB and 16 bytes
/// (the shader widens the piece to 16 bytes at both ends, so a copy that does not start at a
/// multiple of 16 has pieces of 64 KiB and 16 bytes); loads past its end are not made, as the
/// shader's `hi` stops them. The last sub-page holds the tail past 64 KiB too.
pub fn sub_hashes(bytes: &[u8]) -> [Hash; SUBS as usize] {
    assert!(bytes.len() as u64 <= PIECE + 16 && bytes.len().is_multiple_of(16));
    let mut parts = [[[0u32; 4]; 64]; SUBS as usize];
    for t in 0..64usize {
        for s in 0..SUBS as usize {
            // Started again for every sub-page, so that one sub-page's bytes reach no other's hash.
            let mut h: Hash = std::array::from_fn(|i| SEED[i].wrapping_add(t as u32 + 64 * s as u32));
            // The last sub-page one step more: the tail (only thread 0's load lies there).
            let steps = if s == SUBS as usize - 1 { 5 } else { 4 };
            for k in 4 * s..4 * s + steps {
                let at = t * 16 + k * 1024;
                if at < bytes.len() {
                    h = step(h, load4(bytes, at));
                }
            }
            parts[s][t] = h;
        }
    }
    std::array::from_fn(|s| parts[s][1..].iter().fold(parts[s][0], |h, &p| step(h, p)))
}

/// The sub-pages whose hash changed, bit `s` for sub-page `s`.
pub fn changed(before: &[Hash; SUBS as usize], now: &[Hash; SUBS as usize]) -> u16 {
    (0..SUBS as usize).filter(|&s| before[s] != now[s]).fold(0, |m, s| m | 1 << s)
}

/// The HLSL that replaces the hashing loop and the fold of `CARD_COMPARE` (same bindings),
/// writing 16 hashes per piece at `hashes[piece * 256 + s * 16]` and the changed-sub-page
/// mask into the high 16 bits of the piece's `differs` dword (bit 0 stays "differs"; the
/// 15-bit fold `torn` reads moves to bits 1-15). Not yet compiled here: the Windows side
/// compiles it with the existing `hlsl` path and checks it against [`sub_hashes`] on WARP.
pub const SUB_COMPARE_CORE: &str = r#"
groupshared uint4 cols[16][64];
// (replaces the two hashing loops and the fold of CARD_COMPARE)
    // Loads in real branches, clamped below `hi`: `now` is a root view, unbounded on the card.
    uint last = hi >= 16u ? hi - 16u : 0u;
    [loop]
    for (uint s = 0u; s < 16u; ++s) {
        // Started again for every sub-page: one sub-page's bytes reach no other's hash.
        uint4 h = uint4(0x9E3779B9u, 0x85EBCA6Bu, 0xC2B2AE35u, 0x27D4EB2Fu) + (thread + s * 64u);
        uint steps = s == 15u ? 5u : 4u;
        [loop]
        for (uint k = 0u; k < steps; ++k) {
            uint a = lo + thread * 16u + (s * 4u + k) * 1024u;
            [branch]
            if (a < hi) {
                h = (h ^ now.Load4(min(a, last))) * uint4(0x01000193u, 0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du);
                h = h.yzwx ^ (h >> 15);
            }
        }
        cols[s][thread] = h;
    }
    GroupMemoryBarrierWithGroupSync();
    if (thread < 16u) {
        uint4 c = cols[thread][0];
        [loop]
        for (uint i = 1u; i < 64u; ++i) {
            c = (c ^ cols[thread][i]) * uint4(0x01000193u, 0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du);
            c = c.yzwx ^ (c >> 15);
        }
        uint at = piece * 256u + thread * 16u;
        bool d = any(c != hashes.Load4(at));
        cols[thread][0] = uint4(d ? 1u : 0u, c.x ^ (c.y * 3u) ^ (c.z * 5u) ^ (c.w * 7u), 0u, 0u);
        if (compare == 0u || (compare & 2u) != 0u) hashes.Store4(at, c);
    }
    GroupMemoryBarrierWithGroupSync();
    if (thread == 0u && compare != 0u) {
        uint mask = 0u, folded = 0u;
        [unroll]
        for (uint s = 0u; s < 16u; ++s) { mask |= cols[s][0].x << s; folded ^= cols[s][0].y * (s + 1u); }
        differs.Store(out_at + id.x * 4u, (mask << 16u) | ((folded & 0x7FFFu) << 1u) | (mask != 0u ? 1u : 0u));
    }
"#;

/// The offsets of a piece to fetch for its changed sub-pages `mask`, joined where adjacent.
/// `hashed_from` is where the compare started hashing the piece (`Shadow::card_hashed`'s
/// first offset: sub-page `s` is `[hashed_from + 4096 s, hashed_from + 4096 (s + 1))`), and
/// `[lo, hi)` the piece's part that is fetched at all (`Shadow::card_piece`). A mask of 0
/// (a piece flagged by something other than this compare) is the whole piece.
pub fn sub_runs(hashed_from: usize, lo: usize, hi: usize, mask: u16) -> Vec<(usize, usize)> {
    let mask = if mask == 0 { u16::MAX } else { mask };
    let sub = SUB as usize;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for s in (0..SUBS as usize).filter(|s| mask & (1 << s) != 0) {
        let (a, b) = ((hashed_from + s * sub).max(lo), (hashed_from + (s + 1) * sub).min(hi));
        if a >= b {
            continue;
        }
        match runs.last_mut() {
            Some(last) if last.1 >= a => last.1 = last.1.max(b),
            _ => runs.push((a, b)),
        }
    }
    // The last sub-page of a piece whose hashed range was rounded up: its tail.
    if mask & (1 << (SUBS - 1)) != 0
        && let Some(last) = runs.last_mut()
    {
        last.1 = last.1.max(hi);
    }
    runs
}

/// Copy regions for a copy's changed sub-pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchPlan {
    /// `(offset, len)` from the copy's piece 0, sorted and disjoint.
    pub regions: Vec<(u64, u64)>,
    /// What the same pieces cost fetched whole.
    pub whole_bytes: u64,
}

impl FetchPlan {
    pub fn bytes(&self) -> u64 {
        self.regions.iter().map(|r| r.1).sum()
    }

    /// `pieces`: `(piece index, changed sub-pages)`. `region_cost`: what one more region
    /// costs, in bytes of transfer it is worth (a `CopyBufferRegion` and a merge job; about
    /// 8 KiB on the bus at 30 GB/s is a quarter of a microsecond, so 8-16 KiB is a sane
    /// start; measure it with `host::bus`). Two runs closer than that are fetched as one.
    pub fn new(pieces: &[(u64, u16)], region_cost: u64) -> FetchPlan {
        let mut subs: Vec<u64> = pieces
            .iter()
            .flat_map(|&(p, m)| (0..SUBS as u64).filter(move |s| m & (1 << s) != 0).map(move |s| p * u64::from(SUBS) + s))
            .collect();
        subs.sort_unstable();
        subs.dedup();
        let mut whole: Vec<u64> = pieces.iter().filter(|p| p.1 != 0).map(|p| p.0).collect();
        whole.sort_unstable();
        whole.dedup();
        let mut regions: Vec<(u64, u64)> = Vec::new();
        for s in subs {
            let (start, end) = (s * SUB, s * SUB + SUB);
            match regions.last_mut() {
                Some((a, len)) if start <= *a + *len + region_cost => *len = end - *a,
                _ => regions.push((start, SUB)),
            }
        }
        FetchPlan { regions, whole_bytes: whole.len() as u64 * PIECE }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(seed: u32) -> Vec<u8> {
        (0..PIECE as u32).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 13) as u8).collect()
    }

    #[test]
    fn a_change_flags_only_its_sub_page() {
        let a = piece(1);
        let before = sub_hashes(&a);
        for at in [0usize, 15, 4095, 4096, 30_000, 65_535] {
            let mut b = a.clone();
            b[at] ^= 0x40;
            let m = changed(&before, &sub_hashes(&b));
            assert_eq!(m, 1 << (at / SUB as usize), "byte {at}");
        }
        assert_eq!(changed(&before, &sub_hashes(&a)), 0);
    }

    #[test]
    fn every_thread_and_step_reaches_its_sub_page() {
        // Each 16-byte load of the piece lands in the sub-page of its offset: the walk
        // `t*16 + k*1024` with k in 4s..4s+4 covers [4096 s, 4096 s + 4096) exactly.
        for s in 0..SUBS as usize {
            let mut seen = vec![false; PIECE as usize / 16];
            for t in 0..64 {
                for k in 4 * s..4 * s + 4 {
                    seen[(t * 16 + k * 1024) / 16] = true;
                }
            }
            let lo = s * SUB as usize / 16;
            assert!(seen[lo..lo + SUB as usize / 16].iter().all(|&b| b));
            assert_eq!(seen.iter().filter(|&&b| b).count(), SUB as usize / 16);
        }
    }

    /// A copy that does not start at a multiple of 16 bytes has pieces of 64 KiB and 16 bytes
    /// as hashed. A change in those last 16 bytes is the last sub-page's; the first version
    /// hashed no sub-page there, so a card write in them never came back. Every byte of the
    /// piece reaches exactly one sub-page's hash, and the fetch of that sub-page takes it.
    #[test]
    fn the_tail_past_64_kib_is_the_last_sub_pages() {
        let mut a = piece(3);
        a.extend((0..16u8).map(|i| i.wrapping_mul(37)));
        assert_eq!(a.len() as u64, PIECE + 16);
        let before = sub_hashes(&a);
        for at in [PIECE as usize, PIECE as usize + 15] {
            let mut b = a.clone();
            b[at] ^= 0x20;
            assert_eq!(changed(&before, &sub_hashes(&b)), 1 << 15, "byte {at}");
        }
        // Up to 64 KiB, as before.
        assert_eq!(sub_hashes(&a[..PIECE as usize]), sub_hashes(&piece(3)));
        // The fetch of sub-page 15 reaches the end of the piece.
        let hi = PIECE as usize + 16;
        assert_eq!(sub_runs(0, 0, hi, 1 << 15), vec![(15 * SUB as usize, hi)]);
    }

    #[test]
    fn short_pieces_hash_what_is_there() {
        let a = piece(7);
        let short = &a[..20 * 1024];
        let h = sub_hashes(short);
        let mut b = short.to_vec();
        b[19 * 1024] ^= 1;
        assert_eq!(changed(&h, &sub_hashes(&b)), 1 << 4);
    }

    #[test]
    fn sub_runs_cover_exactly_the_changed_sub_pages() {
        let p = PIECE as usize;
        let sub = SUB as usize;
        // A whole piece at 0: sub-pages 0, 1 and 5.
        assert_eq!(sub_runs(0, 0, p, 0b10_0011), vec![(0, 2 * sub), (5 * sub, 6 * sub)]);
        // 0 means the whole piece.
        assert_eq!(sub_runs(0, 0, p, 0), vec![(0, p)]);
        // A copy that starts 0x100 into its first piece: hashed from 0, fetched from 0;
        // a piece further on is hashed from its own start.
        assert_eq!(sub_runs(3 * p - 0x100, 3 * p - 0x100, 4 * p - 0x100, 1 << 15), vec![(4 * p - 0x100 - sub, 4 * p - 0x100)]);
        // Clipped to the part fetched (a span that ends inside the piece).
        assert_eq!(sub_runs(0, 0, 5000, 0b11), vec![(0, 5000)]);
        assert_eq!(sub_runs(0, 6000, p, 0b1), Vec::<(usize, usize)>::new());
        // Every changed byte of a random piece is inside a run.
        let mut seed = 77u64;
        for _ in 0..500 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let mask = (seed >> 33) as u16;
            let lo = ((seed >> 7) % 3000) as usize;
            let runs = sub_runs(0, lo, p, mask);
            for s in (0..SUBS as usize).filter(|s| mask == 0 || mask & (1 << s) != 0) {
                let (a, b) = ((s * sub).max(lo), (s + 1) * sub);
                if a < b {
                    assert!(runs.iter().any(|r| r.0 <= a && b <= r.1), "{mask:#x} {lo} {s}");
                }
            }
            assert!(runs.windows(2).all(|w| w[0].1 < w[1].0));
        }
    }

    #[test]
    fn plans_join_near_runs_and_count_whole_pieces() {
        // Piece 0: sub-pages 0 and 2; piece 1: sub-page 15; piece 3: sub-page 0.
        let p = [(0, 0b101), (1, 1 << 15), (3, 1)];
        let tight = FetchPlan::new(&p, 0);
        assert_eq!(tight.regions, vec![(0, SUB), (2 * SUB, SUB), (31 * SUB, SUB), (48 * SUB, SUB)]);
        assert_eq!(tight.whole_bytes, 3 * PIECE);
        assert_eq!(tight.bytes(), 4 * SUB);
        let joined = FetchPlan::new(&p, SUB);
        assert_eq!(joined.regions, vec![(0, 3 * SUB), (31 * SUB, SUB), (48 * SUB, SUB)]);
    }
}
