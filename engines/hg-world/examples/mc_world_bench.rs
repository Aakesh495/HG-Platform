//! Phase 15 benchmark: Minecraft Java Edition 26.3 NBT/region/chunk decoding into `hg_world`.

use std::collections::BTreeMap;
use std::io::Write;
use std::time::Instant;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use hg_world::mc_world::{
    write_nbt, BlockStateRegistry, McChunk, McRegionFile, NbtLimits, NbtTag,
    MINECRAFT_26_3_DATA_VERSION, REGION_SECTOR_BYTES,
};
use hg_world::CHUNK_VOLUME;

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

fn pack_non_spanning(indices: &[u16], bits: usize) -> Vec<i64> {
    let per_long = 64 / bits;
    let mut out = vec![0u64; indices.len().div_ceil(per_long)];
    let mask = (1u64 << bits) - 1;
    for (i, &val) in indices.iter().enumerate() {
        out[i / per_long] |= (u64::from(val) & mask) << ((i % per_long) * bits);
    }
    out.into_iter().map(|w| w as i64).collect()
}

fn main() {
    let mut palette = vec![NbtTag::String("minecraft:air".into())];
    for i in 1..16 {
        palette.push(NbtTag::String(format!("minecraft:stone_{i}")));
    }
    let mut indices = vec![0u16; CHUNK_VOLUME];
    for (i, slot) in indices.iter_mut().enumerate() {
        *slot = (i % 16) as u16;
    }
    let packed = pack_non_spanning(&indices, 4);

    let chunk_nbt = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("xPos", NbtTag::Int(0)),
        ("yPos", NbtTag::Int(-4)),
        ("zPos", NbtTag::Int(0)),
        ("Status", NbtTag::String("minecraft:full".into())),
        (
            "sections",
            NbtTag::List(vec![compound(vec![
                ("Y", NbtTag::Byte(0)),
                (
                    "block_states",
                    compound(vec![
                        ("palette", NbtTag::List(palette)),
                        ("data", NbtTag::LongArray(packed)),
                    ]),
                ),
                (
                    "biomes",
                    compound(vec![(
                        "palette",
                        NbtTag::List(vec![NbtTag::String("minecraft:dappled_forest".into())]),
                    )]),
                ),
            ])]),
        ),
    ]);

    let raw = write_nbt("", &chunk_nbt).unwrap();
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(&raw).unwrap();
    let zpayload = zenc.finish().unwrap();

    // Build a single-region buffer with 16 identical chunk slots (0..16, 0).
    let mut header = vec![0u8; REGION_SECTOR_BYTES * 2];
    let mut body = Vec::new();
    let mut next_sector: u32 = 2;
    let raw_len = 4 + 1 + zpayload.len();
    let sectors = raw_len.div_ceil(REGION_SECTOR_BYTES) as u8;
    for lx in 0..16usize {
        let loc = lx * 4;
        let off = next_sector.to_be_bytes();
        header[loc..loc + 4].copy_from_slice(&[off[1], off[2], off[3], sectors]);
        let mut sbuf = vec![0u8; usize::from(sectors) * REGION_SECTOR_BYTES];
        sbuf[0..4].copy_from_slice(&((zpayload.len() + 1) as u32).to_be_bytes());
        sbuf[4] = 2; // Zlib
        sbuf[5..5 + zpayload.len()].copy_from_slice(&zpayload);
        body.extend_from_slice(&sbuf);
        next_sector += u32::from(sectors);
    }
    header.extend_from_slice(&body);

    let limits = NbtLimits::default();
    let mut decode_us = Vec::with_capacity(200);
    let mut convert_us = Vec::with_capacity(200);

    let t_open = Instant::now();
    let region = McRegionFile::from_bytes(0, 0, header).unwrap();
    let open_us = t_open.elapsed().as_micros();

    let mut reg = BlockStateRegistry::new();
    for iter in 0..200u8 {
        let lx = iter % 16;
        let t0 = Instant::now();
        let nbt = region.read_chunk_nbt(lx, 0, &limits).unwrap().unwrap();
        let chunk = McChunk::from_nbt(&nbt).unwrap();
        decode_us.push(t0.elapsed().as_micros());

        let t1 = Instant::now();
        let _wc = chunk.section_to_world_chunk(0, &mut reg).unwrap().unwrap();
        convert_us.push(t1.elapsed().as_micros());
    }
    decode_us.sort_unstable();
    convert_us.sort_unstable();

    println!("=== HG World MC 26.3 Compatibility Benchmark ===");
    println!("compressed_chunk_bytes={}", zpayload.len());
    println!("region_open_validate_us={open_us}");
    println!(
        "chunk_decompress_and_decode_us: p50={} p95={} p99={} max={}",
        decode_us[100], decode_us[190], decode_us[198], decode_us[199]
    );
    println!(
        "section_to_world_chunk_us: p50={} p95={} p99={} max={}",
        convert_us[100], convert_us[190], convert_us[198], convert_us[199]
    );
}
