//! Reproducible truncations and corruptions of recognized containers.
use quanta_io::decode;

#[test]
fn mutated_images_return_a_result_without_panicking() {
    let png = include_bytes!("../../../tests/fixtures/pngsuite/basi2c08.png");
    let jpeg = include_bytes!("../../../tests/fixtures/orientation/landscape-6.jpg");
    // The seed and mutation schedule form part of this regression corpus.
    let mut state = 0x2652_6f77_u32;
    for original in [png.as_slice(), jpeg.as_slice()] {
        for _ in 0..128 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let index = 8 + state as usize % (original.len() - 8);
            let mut bytes = original.to_vec();
            bytes[index] ^= 1 << (state >> 29);
            let _ = decode(&bytes, None, None);
            let _ = decode(&original[..index], None, None);
        }
    }
}
